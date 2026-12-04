//! One traveller's loaded world, and going through doors without a
//! loading screen.
//!
//! [`Travel`] knows which space the traveller is in (a worldspace or an
//! interior) and keeps loaded:
//!
//! * in a worldspace, the cells around them ([`crate::Streamer`]);
//! * the interiors behind the doors within reach
//!   ([`crate::portals::Portals`]), and the interior they are in;
//! * for a door within reach that leads into *another* worldspace, the
//!   cells around its arrival point.
//!
//! So when the traveller reaches a door, the other side is already on
//! the GPU, and [`Travel::cross`] is only a change of the space that is
//! drawn. The spaces themselves stay what they are in the game: separate
//! cells joined by doors, so scripts and quests see the same world.
//!
//! A door to another place in the *same* worldspace (a gate between two
//! districts) is not loaded ahead yet: its cells stream in on arrival.

use crate::portals::{InteriorLoader, Portals};
use crate::{grid_of, Grid, Loader, Streamer, Update};
use fnv_esm::GlobalFormId;
use fnv_jobs::JobSystem;
use fnv_render::{Model, Renderer};
use fnv_world::{CellIndex, Space};
use std::sync::Arc;

/// Where cells come from: the game's data ([`crate::world::GameWorld`]),
/// or anything else for tests and tools.
pub trait WorldSource {
    fn index(&self) -> &CellIndex;
    /// The loader for one worldspace's exterior cells.
    fn cell_loader(&self, world: GlobalFormId) -> Arc<Loader>;
    fn interior_loader(&self) -> Arc<InteriorLoader>;
}

/// How much to keep loaded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Cells kept around the traveller in a worldspace.
    pub radius: i32,
    /// Cells kept around the arrival point of a door that leads into
    /// another worldspace.
    pub arrival_radius: i32,
    /// A door this near (world units) has its other side loaded.
    pub reach: f32,
    /// Bytes of cells, and of interiors, kept before cached ones are
    /// freed (see [`Streamer::set_memory_budget`]).
    pub memory: u64,
}

/// A door the traveller can go through now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    /// The door on this side.
    pub door: GlobalFormId,
    pub to: Space,
    /// Where and facing which way (radians around X, Y, Z) the traveller
    /// arrives.
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    /// The other side is loaded: crossing shows it at once.
    pub ready: bool,
}

/// What one [`Travel::update`] did, by kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TravelUpdate {
    /// The cells of the worldspace the traveller is in (all zero inside
    /// an interior).
    pub cells: Update,
    pub interiors: Update,
    /// Cells around the arrival point of a door into another worldspace.
    pub ahead: Update,
}

impl TravelUpdate {
    /// Loads still on their way, of every kind.
    pub fn pending(&self) -> usize {
        self.cells.pending + self.interiors.pending + self.ahead.pending
    }
}

/// A worldspace's cells and where they were last centred.
struct Area {
    world: GlobalFormId,
    streamer: Streamer,
    last: Update,
}

/// One traveller's loaded world.
pub struct Travel {
    source: Box<dyn WorldSource>,
    jobs: Arc<JobSystem>,
    limits: Limits,
    space: Space,
    /// The worldspace the traveller is in, or was last in.
    here: Option<Area>,
    /// The worldspace behind a door within reach.
    ahead: Option<Area>,
    portals: Portals,
}

fn distance_squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

impl Travel {
    /// A traveller starting in `space`, with nothing loaded yet.
    pub fn new(
        source: Box<dyn WorldSource>,
        jobs: Arc<JobSystem>,
        space: Space,
        limits: Limits,
    ) -> Self {
        let mut portals = Portals::new(jobs.clone(), limits.reach, source.interior_loader());
        portals.set_memory_budget(limits.memory);
        Travel {
            source,
            jobs,
            limits,
            space,
            here: None,
            ahead: None,
            portals,
        }
    }

    /// The space the traveller is in.
    pub fn space(&self) -> Space {
        self.space
    }

    fn area(&self, world: GlobalFormId, radius: i32) -> Area {
        let mut streamer = Streamer::new(self.jobs.clone(), radius, self.source.cell_loader(world));
        streamer.set_memory_budget(self.limits.memory);
        Area {
            world,
            streamer,
            last: Update::default(),
        }
    }

    /// One frame's work for a traveller at `position`. `byte_budget`
    /// bounds what each kind uploads this frame. Never blocks.
    pub fn update(
        &mut self,
        renderer: &Renderer,
        position: [f32; 3],
        byte_budget: u64,
    ) -> TravelUpdate {
        let mut update = TravelUpdate::default();
        if let Space::World(world) = self.space {
            if self.here.as_ref().is_none_or(|a| a.world != world) {
                self.here = Some(self.area(world, self.limits.radius));
            }
            if let Some(area) = &mut self.here {
                let centre = grid_of(position[0], position[1]);
                area.last = area.streamer.update(renderer, centre, byte_budget);
                update.cells = area.last;
            }
        }
        update.interiors = self.portals.update(
            renderer,
            self.source.index(),
            self.space,
            position,
            byte_budget,
        );
        // The nearest door within reach that leads into another
        // worldspace: keep its arrival point loaded.
        let other = self
            .source
            .index()
            .destinations_near(self.space, position, self.limits.reach)
            .filter_map(|d| match d.space {
                Space::World(world) if self.space != d.space => Some((
                    distance_squared(d.door.position, position),
                    world,
                    d.door.teleport.position,
                )),
                _ => None,
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match other {
            Some((_, world, arrival)) => {
                // Coming back out to where the traveller was: those
                // cells may still be cached.
                if self.ahead.as_ref().is_none_or(|a| a.world != world) {
                    self.ahead = match self.here.take_if(|a| a.world == world) {
                        Some(area) => Some(area),
                        None => Some(self.area(world, self.limits.arrival_radius)),
                    };
                }
                if let Some(area) = &mut self.ahead {
                    let centre = grid_of(arrival[0], arrival[1]);
                    area.last = area.streamer.update(renderer, centre, byte_budget);
                    update.ahead = area.last;
                }
            }
            None => self.ahead = None,
        }
        update
    }

    /// Block until everything wanted at `position` is loaded. For tools
    /// and tests; a game frame uses [`Travel::update`].
    pub fn settle(&mut self, renderer: &Renderer, position: [f32; 3]) -> TravelUpdate {
        loop {
            let update = self.update(renderer, position, u64::MAX);
            if update.pending() == 0 {
                return update;
            }
            std::thread::yield_now();
        }
    }

    /// The nearest door within `distance` of `position` that leads
    /// somewhere, if any.
    pub fn crossing(&self, position: [f32; 3], distance: f32) -> Option<Crossing> {
        let nearest = self
            .source
            .index()
            .destinations_near(self.space, position, distance)
            .min_by(|a, b| {
                distance_squared(a.door.position, position)
                    .total_cmp(&distance_squared(b.door.position, position))
            })?;
        let arrival = nearest.door.teleport.position;
        let ready = match nearest.space {
            Space::Interior(cell) => self.portals.model(cell).is_some(),
            Space::World(world) => [&self.ahead, &self.here]
                .into_iter()
                .flatten()
                .any(|a| a.world == world && a.last.pending == 0 && a.last.ready > 0),
        };
        Some(Crossing {
            door: nearest.door.reference,
            to: nearest.space,
            position: arrival,
            rotation: nearest.door.teleport.rotation,
            ready,
        })
    }

    /// Go through a door: the traveller is now in the space behind it,
    /// at the crossing's arrival position. Nothing is loaded here; the
    /// next [`Travel::update`] carries on from the new place.
    pub fn cross(&mut self, crossing: &Crossing) {
        if let Space::World(world) = crossing.to {
            // The cells loaded ahead become the cells around the
            // traveller, with the full radius from now on.
            if let Some(mut area) = self.ahead.take_if(|a| a.world == world) {
                area.streamer.set_radius(self.limits.radius);
                self.here = Some(area);
            }
        }
        self.space = crossing.to;
    }

    /// An interior behind a door within reach (or the one the traveller
    /// is in), if it is loaded.
    pub fn interior(&self, cell: GlobalFormId) -> Option<&Model> {
        self.portals.model(cell)
    }

    /// The loaded cells of a worldspace: around the traveller, or around
    /// the arrival point of a door within reach that leads there (what is
    /// seen through that door from inside).
    pub fn world_models(&self, world: GlobalFormId) -> Vec<&Model> {
        [&self.here, &self.ahead]
            .into_iter()
            .flatten()
            .find(|a| a.world == world)
            .map(|a| a.streamer.models())
            .unwrap_or_default()
    }

    /// The cells and doors of the load order.
    pub fn index(&self) -> &fnv_world::CellIndex {
        self.source.index()
    }

    /// What to draw: the cells around the traveller, or the interior
    /// they are in. Empty until it has loaded.
    pub fn models(&self) -> Vec<&Model> {
        match self.space {
            Space::World(world) => self
                .here
                .as_ref()
                .filter(|a| a.world == world)
                .map(|a| a.streamer.models())
                .unwrap_or_default(),
            Space::Interior(cell) => self.portals.model(cell).into_iter().collect(),
        }
    }

    /// The cells that are loaded and drawn: the grid cells around the
    /// traveller (by column, then row), or the interior they are in. The
    /// cells whose scripts should be running.
    pub fn loaded_cells(&self) -> Vec<GlobalFormId> {
        match self.space {
            Space::World(world) => self
                .here
                .as_ref()
                .filter(|a| a.world == world)
                .map(|a| {
                    a.streamer
                        .grids()
                        .into_iter()
                        .filter_map(|(x, y)| self.source.index().exterior(world, x, y))
                        .collect()
                })
                .unwrap_or_default(),
            Space::Interior(cell) => match self.portals.model(cell) {
                Some(_) => vec![cell],
                None => Vec::new(),
            },
        }
    }

    /// Loads that failed, as text, since this was made (cells of the
    /// current worldspace and interiors).
    pub fn errors(&self) -> Vec<String> {
        let cells = self.here.iter().flat_map(|a| {
            a.streamer
                .errors()
                .iter()
                .map(|((x, y), e): &(Grid, String)| format!("cell {x},{y}: {e}"))
        });
        let interiors = self
            .portals
            .errors()
            .iter()
            .map(|(cell, e)| format!("interior {cell}: {e}"));
        cells.chain(interiors).collect()
    }
}
