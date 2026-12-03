//! Interiors behind nearby doors, loaded before the door is used.
//!
//! The game shows a loading screen at every door. Here, while the
//! traveller is within reach of a door that leads into an interior, that
//! interior is loaded in the background and kept on the GPU (not drawn),
//! so going through the door is only a change of place. Game logic is
//! not involved: the interior is still a separate cell behind a door,
//! and nothing in it runs until it is entered.
//!
//! Doors that lead *out* into a worldspace need no entry here: the cells
//! around the arrival point are grid cells, kept by a
//! [`crate::Streamer`] centred there.

use crate::set::{self, Set};
use crate::Update;
use fnv_esm::GlobalFormId;
use fnv_jobs::JobSystem;
use fnv_render::{Model, Renderer};
use fnv_world::{CellIndex, Space};
use std::sync::Arc;

/// Loads one interior cell.
pub type InteriorLoader = set::Loader<GlobalFormId>;

/// Keeps the interiors behind the doors near a point loaded.
pub struct Portals {
    set: Set<GlobalFormId>,
    reach: f32,
    /// Reused each frame: interiors wanted now, nearest door first.
    wanted: Vec<(f32, GlobalFormId)>,
}

impl Portals {
    /// Interiors whose door is within `reach` world units are loaded
    /// with `loader`, on `jobs`.
    pub fn new(jobs: Arc<JobSystem>, reach: f32, loader: Arc<InteriorLoader>) -> Self {
        Portals {
            set: Set::new(jobs, loader),
            reach,
            wanted: Vec::new(),
        }
    }

    /// Let interiors whose door is out of reach stay in memory while all
    /// loaded interiors together are within `bytes` (0, the default,
    /// frees them at once).
    pub fn set_memory_budget(&mut self, bytes: u64) {
        self.set.memory_budget = bytes;
    }

    /// One frame's work for a traveller at `position` in `space`. Never
    /// blocks. In the result, "ready" interiors are those within reach.
    /// The interior the traveller is in (when `space` is one) is always
    /// kept, first in line.
    pub fn update(
        &mut self,
        renderer: &Renderer,
        index: &CellIndex,
        space: Space,
        position: [f32; 3],
        byte_budget: u64,
    ) -> Update {
        self.wanted.clear();
        if let Space::Interior(cell) = space {
            self.wanted.push((-1.0, cell));
        }
        for destination in index.destinations_near(space, position, self.reach) {
            let Space::Interior(cell) = destination.space else {
                continue;
            };
            let door = destination.door.position;
            let distance: f32 = (0..3).map(|i| (door[i] - position[i]).powi(2)).sum();
            match self.wanted.iter_mut().find(|(_, c)| *c == cell) {
                Some(entry) => entry.0 = entry.0.min(distance),
                None => self.wanted.push((distance, cell)),
            }
        }
        self.wanted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let wanted = &self.wanted;
        // Rank 0 is the nearest door's interior; out of reach ranks last.
        let rank = |cell: &GlobalFormId| {
            wanted
                .iter()
                .position(|(_, c)| c == cell)
                .map_or(i32::MAX, |i| i.min(3) as i32)
        };
        self.set.update(
            renderer,
            wanted.iter().map(|(_, cell)| *cell),
            rank,
            3,
            byte_budget,
        )
    }

    /// Block until every interior within reach is loaded and uploaded.
    /// For tools and tests; a game frame uses [`Portals::update`].
    pub fn settle(
        &mut self,
        renderer: &Renderer,
        index: &CellIndex,
        space: Space,
        position: [f32; 3],
    ) -> Update {
        loop {
            let update = self.update(renderer, index, space, position, u64::MAX);
            if update.pending == 0 {
                return update;
            }
            std::thread::yield_now();
        }
    }

    /// An interior's model, if it is on the GPU.
    pub fn model(&self, cell: GlobalFormId) -> Option<&Model> {
        self.set.model(&cell)
    }

    /// Loads that failed since this was made.
    pub fn errors(&self) -> &[(GlobalFormId, String)] {
        self.set.errors()
    }
}
