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
//! The same rules keep the interiors behind nearby doors loaded
//! ([`portals::Portals`]), so that walking through a door needs no
//! loading screen; [`world::GameWorld`] loads both kinds of cell from the
//! game's data.
//!
//! [`travel::Travel`] puts the two together for one traveller and lets
//! them walk through doors.
//!
//! [`Streamer::settle`] is the exception, for tools and tests that want a
//! complete picture: it blocks until everything wanted is loaded.

#![forbid(unsafe_code)]

pub mod actors;
pub mod doors;
pub mod portals;
mod set;
pub mod travel;
pub mod visibility;
pub mod world;

use fnv_jobs::JobSystem;
use fnv_render::{Model, Renderer};
use set::Set;
use std::sync::Arc;

/// Size of a cell along X and Y, in world units.
pub const CELL_SIZE: f32 = 4096.0;

/// A grid position: cell (x, y) covers world X from `x * CELL_SIZE`.
pub type Grid = (i32, i32);

/// Loads one cell. `Ok(None)` means there is nothing at that position;
/// an error is kept and reported, and the cell is not retried.
pub type Loader = set::Loader<Grid>;

/// How far a cell is kept beyond the radius before it is dropped.
const KEEP_MARGIN: i32 = 1;

/// What one update did, and what is still to come.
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
    set: Set<Grid>,
    radius: i32,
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
    pub fn new(jobs: Arc<JobSystem>, radius: i32, loader: Arc<Loader>) -> Self {
        Streamer {
            set: Set::new(jobs, loader),
            radius: radius.max(0),
        }
    }

    /// Change how many cells around the centre are kept, from the next
    /// update on.
    pub fn set_radius(&mut self, radius: i32) {
        self.radius = radius.max(0);
    }

    /// Let loaded cells that are no longer drawn stay in memory while
    /// all loaded cells together are within `bytes` (0, the default,
    /// frees them at once).
    pub fn set_memory_budget(&mut self, bytes: u64) {
        self.set.memory_budget = bytes;
    }

    /// One frame's work around `centre`: request what is missing, upload
    /// what is ready within `byte_budget`, drop what is far. Never blocks.
    pub fn update(&mut self, renderer: &Renderer, centre: Grid, byte_budget: u64) -> Update {
        let radius = self.radius;
        // Nearest ring first.
        let wanted = (0..=radius).flat_map(move |ring| {
            (centre.1 - ring..=centre.1 + ring)
                .flat_map(move |y| (centre.0 - ring..=centre.0 + ring).map(move |x| (x, y)))
                .filter(move |grid| rings(*grid, centre) == ring)
        });
        self.set.update(
            renderer,
            wanted,
            |grid| rings(*grid, centre),
            radius + KEEP_MARGIN,
            byte_budget,
        )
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
        self.set.models().into_iter().map(|(_, m)| m).collect()
    }

    /// The grid positions of the cells [`Streamer::models`] returns, in
    /// the same order.
    pub fn grids(&self) -> Vec<Grid> {
        self.set
            .models()
            .into_iter()
            .map(|(grid, _)| grid)
            .collect()
    }

    /// Loads that failed since the streamer was made.
    pub fn errors(&self) -> &[(Grid, String)] {
        self.set.errors()
    }
}

/// What a cell's loader attaches to the cell's model besides its
/// geometry: the doors that swing, the characters that move and where
/// each reference is drawn.
#[derive(Debug, Default)]
pub struct CellPayload {
    pub doors: doors::CellDoors,
    pub actors: actors::CellActors,
    /// Every drawn reference's placements, to show and hide.
    pub references: Vec<visibility::RefSlot>,
}

#[cfg(test)]
mod tests;
