//! Streaming: keeping the world around the camera loaded without ever
//! stalling a frame.
//!
//! The world is a grid of cells. A [`Streamer`] is told where the camera
//! is each frame and keeps every cell within its radius loaded:
//!
//! 1. A cell that is wanted and not known is handed to the job system:
//!    its *loader* (any function from grid position to a
//!    [`PreparedModel`]) runs on a worker thread, where it may read files
//!    and parse meshes for as long as it needs. Nearer cells get a higher
//!    priority.
//! 2. Finished cells wait until the frame has room for them: each frame
//!    uploads prepared cells, nearest first, until the frame's byte budget
//!    is used (always at least one, so a cell larger than the budget still
//!    arrives).
//! 3. A cell further than the radius plus a margin is no longer drawn,
//!    and a load still running for it is cancelled. The margin keeps a
//!    camera that hovers on a cell border from loading and dropping the
//!    same cells over and over.
//! 4. Loaded cells that are no longer drawn stay in memory as a cache,
//!    so turning back costs nothing, as long as all loaded cells fit the
//!    memory budget ([`Streamer::set_memory_budget`]); beyond it the
//!    farthest are freed first. Without a budget they are freed at once.
//!    Cells within the radius are never freed.
//!
//! The frame never waits for a load: until a cell arrives it is simply
//! not drawn (later, a lower level of detail stands in for it). The
//! loaded cells are drawn together with
//! [`fnv_render::Renderer::draw_scene`].
//!
//! [`Streamer::settle`] is the exception, for tools and tests that want a
//! complete picture: it blocks until everything wanted is loaded.

#![forbid(unsafe_code)]

pub mod exterior;

use fnv_jobs::{Handle, JobSystem, Priority};
use fnv_render::{Model, PreparedModel, Renderer};
use std::collections::HashMap;
use std::sync::Arc;

/// Size of a cell along X and Y, in world units.
pub const CELL_SIZE: f32 = 4096.0;

/// A grid position: cell (x, y) covers world X from `x * CELL_SIZE`.
pub type Grid = (i32, i32);

/// Loads one cell. `Ok(None)` means there is nothing at that position;
/// an error is kept and reported, and the cell is not retried.
pub type Loader = dyn Fn(Grid) -> Result<Option<PreparedModel>, String> + Send + Sync;

/// How far a cell is kept beyond the radius before it is dropped.
const KEEP_MARGIN: i32 = 1;

enum Slot {
    Loading(Handle<Result<Option<PreparedModel>, String>>),
    /// Loaded, waiting for a frame with room to upload it.
    Prepared(PreparedModel),
    /// On the GPU, with the size it was uploaded as.
    Ready(Model, u64),
    /// Nothing there, or loading failed.
    Empty,
}

impl Slot {
    /// Bytes this cell holds on the GPU.
    fn bytes(&self) -> u64 {
        match self {
            Slot::Ready(_, bytes) => *bytes,
            _ => 0,
        }
    }
}

/// What one [`Streamer::update`] did, and what is still to come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Update {
    /// Loads handed to the job system this frame.
    pub requested: usize,
    /// Cells sent to the GPU this frame, and their size.
    pub uploaded: usize,
    pub uploaded_bytes: u64,
    /// Cells dropped this frame.
    pub dropped: usize,
    /// Cells still loading or waiting to be uploaded.
    pub pending: usize,
    /// Cells loaded and drawn.
    pub ready: usize,
    /// Loaded cells kept beyond the drawn area, as a cache.
    pub cached: usize,
    /// Size of all loaded cells, drawn or cached, as uploaded. A texture
    /// shared between cells counts for the first one that brought it.
    pub loaded_bytes: u64,
}

/// Keeps the cells around a point loaded.
pub struct Streamer {
    jobs: JobSystem,
    loader: Arc<Loader>,
    radius: i32,
    cells: HashMap<Grid, Slot>,
    /// Loads that failed, with their cell.
    errors: Vec<(Grid, String)>,
    /// Reused each frame: prepared cells by distance.
    order: Vec<(i32, Grid)>,
    /// Bytes of loaded cells allowed before cached ones are freed.
    memory_budget: u64,
    /// Where the last update was centred.
    centre: Grid,
}

/// The cell a world position is in.
pub fn grid_of(x: f32, y: f32) -> Grid {
    (
        (x / CELL_SIZE).floor() as i32,
        (y / CELL_SIZE).floor() as i32,
    )
}

/// Distance between cells in whole cells (the larger of the two axes).
fn rings(a: Grid, b: Grid) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

impl Streamer {
    /// A streamer that loads cells within `radius` cells of the centre
    /// with `loader`, on `jobs`.
    pub fn new(jobs: JobSystem, radius: i32, loader: Arc<Loader>) -> Self {
        Streamer {
            jobs,
            loader,
            radius: radius.max(0),
            cells: HashMap::new(),
            errors: Vec::new(),
            order: Vec::new(),
            memory_budget: 0,
            centre: (0, 0),
        }
    }

    /// Let loaded cells that are no longer drawn stay in memory while
    /// all loaded cells together are within `bytes` (0, the default,
    /// frees them at once).
    pub fn set_memory_budget(&mut self, bytes: u64) {
        self.memory_budget = bytes;
    }

    /// One frame's work around `centre`: request what is missing, upload
    /// what is ready within `byte_budget`, drop what is far. Never blocks.
    pub fn update(&mut self, renderer: &Renderer, centre: Grid, byte_budget: u64) -> Update {
        let mut update = Update::default();
        self.centre = centre;
        // Far cells: cancel their loads and forget what is not on the GPU.
        let keep = self.radius + KEEP_MARGIN;
        self.cells.retain(|grid, slot| {
            if rings(*grid, centre) <= keep || matches!(slot, Slot::Ready(..)) {
                return true;
            }
            if let Slot::Loading(handle) = slot {
                handle.cancel();
            }
            update.dropped += !matches!(slot, Slot::Empty) as usize;
            false
        });
        // Request missing cells, nearest ring first.
        for ring in 0..=self.radius {
            for y in centre.1 - ring..=centre.1 + ring {
                for x in centre.0 - ring..=centre.0 + ring {
                    let grid = (x, y);
                    if rings(grid, centre) != ring || self.cells.contains_key(&grid) {
                        continue;
                    }
                    let loader = self.loader.clone();
                    let priority = match ring {
                        0 => Priority::Critical,
                        1 => Priority::High,
                        2 => Priority::Normal,
                        _ => Priority::Low,
                    };
                    let handle = self.jobs.submit(priority, move || loader(grid));
                    self.cells.insert(grid, Slot::Loading(handle));
                    update.requested += 1;
                }
            }
        }
        self.collect_finished();
        // Upload prepared cells, nearest first, while the budget lasts.
        self.order.clear();
        self.order.extend(
            self.cells
                .iter()
                .filter(|(_, slot)| matches!(slot, Slot::Prepared(_)))
                .map(|(grid, _)| (rings(*grid, centre), *grid)),
        );
        self.order.sort_unstable();
        for i in 0..self.order.len() {
            let grid = self.order[i].1;
            let size = match self.cells.get(&grid) {
                Some(Slot::Prepared(p)) => p.byte_size(),
                _ => continue,
            };
            if update.uploaded > 0 && update.uploaded_bytes + size > byte_budget {
                break;
            }
            if let Some(Slot::Prepared(prepared)) = self.cells.remove(&grid) {
                self.cells
                    .insert(grid, Slot::Ready(renderer.upload(prepared), size));
                update.uploaded += 1;
                update.uploaded_bytes += size;
            }
        }
        // Far cells on the GPU are a cache: free the farthest while the
        // loaded cells are over the memory budget.
        let mut loaded: u64 = self.cells.values().map(Slot::bytes).sum();
        self.order.clear();
        self.order.extend(
            self.cells
                .keys()
                .map(|grid| (rings(*grid, centre), *grid))
                .filter(|(ring, _)| *ring > keep),
        );
        self.order.sort_unstable_by(|a, b| b.cmp(a));
        for (_, grid) in &self.order {
            if self.memory_budget != 0 && loaded <= self.memory_budget {
                break;
            }
            if let Some(slot) = self.cells.remove(grid) {
                loaded -= slot.bytes();
                update.dropped += 1;
            }
        }
        for (grid, slot) in &self.cells {
            match slot {
                Slot::Loading(_) | Slot::Prepared(_) => update.pending += 1,
                Slot::Ready(..) if rings(*grid, centre) <= keep => update.ready += 1,
                Slot::Ready(..) => update.cached += 1,
                Slot::Empty => {}
            }
            update.loaded_bytes += slot.bytes();
        }
        update
    }

    /// Move loads that have finished out of the job system.
    fn collect_finished(&mut self) {
        for (grid, slot) in &mut self.cells {
            let Slot::Loading(handle) = slot else {
                continue;
            };
            let Some(result) = handle.try_take() else {
                continue;
            };
            *slot = match result {
                Ok(Ok(Some(prepared))) => Slot::Prepared(prepared),
                Ok(Ok(None)) => Slot::Empty,
                Ok(Err(e)) => {
                    self.errors.push((*grid, e));
                    Slot::Empty
                }
                // Cancelled, or the loader panicked.
                Err(e) => {
                    self.errors.push((*grid, e.to_string()));
                    Slot::Empty
                }
            };
        }
    }

    /// Block until every cell wanted around `centre` is loaded and
    /// uploaded. For tools and tests; a game frame uses [`Streamer::update`].
    pub fn settle(&mut self, renderer: &Renderer, centre: Grid) -> Update {
        loop {
            let update = self.update(renderer, centre, u64::MAX);
            if update.pending == 0 {
                return update;
            }
            std::thread::yield_now();
        }
    }

    /// The models of the loaded cells around the last update's centre
    /// (cached cells further away are left out), to draw as one scene.
    /// Order is by grid position, so it does not change from frame to
    /// frame.
    pub fn models(&self) -> Vec<&Model> {
        let keep = self.radius + KEEP_MARGIN;
        let mut ready: Vec<(Grid, &Model)> = self
            .cells
            .iter()
            .filter_map(|(grid, slot)| match slot {
                Slot::Ready(model, _) if rings(*grid, self.centre) <= keep => Some((*grid, model)),
                _ => None,
            })
            .collect();
        ready.sort_unstable_by_key(|(grid, _)| *grid);
        ready.into_iter().map(|(_, model)| model).collect()
    }

    /// Loads that failed since the streamer was made.
    pub fn errors(&self) -> &[(Grid, String)] {
        &self.errors
    }
}

#[cfg(test)]
mod tests;
