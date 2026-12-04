//! The world: which references live in which cell, where they are, and the
//! geometry they contribute.
//!
//! * [`CellIndex`] walks the load order once and records, for every cell,
//!   its placed references (last-loaded version wins, so a plugin can move a
//!   reference to another cell), the exterior grid of each worldspace, and
//!   each cell's terrain record. It also lists every door that leads
//!   somewhere else (`XTEL`), by the space it stands in, so the places a
//!   traveller can reach from here can be loaded before the door is used
//!   (the no-loading-screens goal, docs/rendering.md).
//! * [`transform`] turns a reference's stored position, rotation and scale
//!   into a matrix the way the game does.
//! * [`scene`] resolves references to meshes and produces render batches.

#![forbid(unsafe_code)]

pub mod actor;
pub mod animated;
pub mod portal;
pub mod scene;
pub mod sky;
pub mod terrain;
pub mod transform;

use fnv_esm::load_order::RecordLocation;
use fnv_esm::{GlobalFormId, GroupKind, LoadOrder, RecordType, Result};
use std::collections::HashMap;

/// Exterior cell key: worldspace and grid coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GridKey {
    pub world: GlobalFormId,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Default)]
pub struct CellIndex {
    /// Cell -> references placed in it (winning versions only).
    refs: HashMap<GlobalFormId, Vec<(GlobalFormId, RecordLocation)>>,
    /// Exterior grid -> cell.
    exterior: HashMap<GridKey, GlobalFormId>,
    /// Cell -> its LAND record.
    land: HashMap<GlobalFormId, RecordLocation>,
    /// Cells that are interiors, sorted.
    interiors: Vec<GlobalFormId>,
    /// Reference -> the cell it is placed in.
    cell_of: HashMap<GlobalFormId, GlobalFormId>,
    /// Exterior cell (grid cells and a worldspace's persistent cell) ->
    /// its worldspace.
    cell_world: HashMap<GlobalFormId, GlobalFormId>,
    /// Teleport doors by the space they stand in, sorted by reference.
    doors: HashMap<Space, Vec<Door>>,
}

/// A continuous space: one worldspace, or one interior cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Space {
    World(GlobalFormId),
    Interior(GlobalFormId),
}

/// A door that leads to another door.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Door {
    pub reference: GlobalFormId,
    /// The cell the door is placed in.
    pub cell: GlobalFormId,
    pub position: [f32; 3],
    pub teleport: fnv_records::Teleport,
}

/// Where a door leads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Destination<'a> {
    pub door: &'a Door,
    /// The cell of the door on the other side.
    pub cell: GlobalFormId,
    pub space: Space,
}

/// Record types that are placed references.
fn is_reference(t: RecordType) -> bool {
    matches!(
        t,
        RecordType::Refr | RecordType::Achr | RecordType::Acre | RecordType::Pgre
    )
}

impl CellIndex {
    pub fn build(lo: &LoadOrder) -> Result<Self> {
        // Reference -> (cell, location, door): later plugins overwrite
        // earlier ones.
        type Leads = Option<([f32; 3], fnv_records::Teleport)>;
        // The position is kept for references of a worldspace's persistent
        // cell, which are shown with the grid cell they stand in.
        type Entry = (GlobalFormId, RecordLocation, Leads, Option<[f32; 3]>);
        let mut placed: HashMap<GlobalFormId, Entry> = HashMap::new();
        let mut persistent_cells = std::collections::HashSet::new();
        let mut index = CellIndex::default();
        let mut interiors = std::collections::HashSet::new();
        for owner in lo.plugins() {
            let me = owner.global_index();
            owner.plugin.for_each_record(|stack, r| {
                let t = r.record_type();
                let loc = RecordLocation {
                    plugin: me,
                    offset: r.offset,
                };
                if t == RecordType::Cell {
                    let cell = owner.resolve(r.form_id);
                    let world = stack.iter().rev().find_map(|g| match g {
                        GroupKind::WorldChildren(w) => Some(owner.resolve(*w)),
                        _ => None,
                    });
                    match world {
                        Some(world) => {
                            index.cell_world.insert(cell, world);
                            let c = fnv_records::Cell::parse(r, owner)?;
                            // The worldspace's persistent cell is the one
                            // directly among its children, outside the
                            // blocks of grid cells. It stores a grid
                            // position (0, 0) that is not its place.
                            if matches!(stack.last(), Some(GroupKind::WorldChildren(_))) {
                                persistent_cells.insert(cell);
                            } else if let Some((x, y)) = c.grid {
                                index.exterior.insert(GridKey { world, x, y }, cell);
                            }
                        }
                        None => {
                            interiors.insert(cell);
                        }
                    }
                    return Ok(());
                }
                let cell = stack.iter().rev().find_map(|g| match g {
                    GroupKind::CellChildren(c) => Some(owner.resolve(*c)),
                    _ => None,
                });
                let Some(cell) = cell else { return Ok(()) };
                if is_reference(t) {
                    // Only objects can be doors.
                    let roams = persistent_cells.contains(&cell);
                    let (leads, position) = if t == RecordType::Refr || roams {
                        let p = fnv_records::Placed::parse(r, owner)?;
                        (
                            p.teleport
                                .filter(|_| t == RecordType::Refr && !p.deleted)
                                .map(|t| (p.position, t)),
                            roams.then_some(p.position),
                        )
                    } else {
                        (None, None)
                    };
                    placed.insert(owner.resolve(r.form_id), (cell, loc, leads, position));
                } else if t == RecordType::Land {
                    index.land.insert(cell, loc);
                }
                Ok(())
            })?;
        }
        index.interiors = interiors.into_iter().collect();
        index.interiors.sort_unstable();
        for (id, (cell, loc, leads, position)) in placed {
            // A reference of a worldspace's persistent cell is listed with
            // the grid cell under it (where there is one), so it is drawn
            // and run with that cell; it still belongs to the persistent
            // cell.
            let shown_in = position
                .zip(index.cell_world.get(&cell))
                .and_then(|(p, world)| {
                    let grid = |v: f32| (v / terrain::CELL_SIZE).floor() as i32;
                    index.exterior(*world, grid(p[0]), grid(p[1]))
                })
                .unwrap_or(cell);
            index.refs.entry(shown_in).or_default().push((id, loc));
            index.cell_of.insert(id, cell);
            if let (Some((position, teleport)), Some(space)) = (leads, index.space_of(cell)) {
                index.doors.entry(space).or_default().push(Door {
                    reference: id,
                    cell,
                    position,
                    teleport,
                });
            }
        }
        for doors in index.doors.values_mut() {
            doors.sort_unstable_by_key(|d| d.reference);
        }
        // Stable order (by form ID) so scenes assemble deterministically.
        for v in index.refs.values_mut() {
            v.sort_unstable_by_key(|(id, _)| *id);
        }
        Ok(index)
    }

    /// References in `cell`, with the location of their winning version.
    /// An exterior grid cell also lists the references of its worldspace's
    /// persistent cell that stand in it (doors that lead somewhere, for
    /// one); the persistent cell lists only those over no grid cell.
    pub fn refs(&self, cell: GlobalFormId) -> &[(GlobalFormId, RecordLocation)] {
        self.refs.get(&cell).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn exterior(&self, world: GlobalFormId, x: i32, y: i32) -> Option<GlobalFormId> {
        self.exterior.get(&GridKey { world, x, y }).copied()
    }

    pub fn land(&self, cell: GlobalFormId) -> Option<RecordLocation> {
        self.land.get(&cell).copied()
    }

    pub fn interiors(&self) -> &[GlobalFormId] {
        &self.interiors
    }

    /// The cell a reference is placed in.
    pub fn cell_of(&self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.cell_of.get(&reference).copied()
    }

    /// The space a cell belongs to: its worldspace, or itself if it is
    /// an interior.
    pub fn space_of(&self, cell: GlobalFormId) -> Option<Space> {
        match self.cell_world.get(&cell) {
            Some(world) => Some(Space::World(*world)),
            None => self
                .interiors
                .binary_search(&cell)
                .ok()
                .map(|_| Space::Interior(cell)),
        }
    }

    /// The teleport doors standing in `space`, by reference.
    pub fn doors(&self, space: Space) -> &[Door] {
        self.doors.get(&space).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Where a door leads, if the door on the other side exists.
    pub fn destination<'a>(&self, door: &'a Door) -> Option<Destination<'a>> {
        let cell = self.cell_of(door.teleport.door)?;
        Some(Destination {
            door,
            cell,
            space: self.space_of(cell)?,
        })
    }

    /// The places that can be entered through the doors of `space` within
    /// `radius` world units of `centre`: what to have loaded before the
    /// traveller gets to a door. One entry per door, by reference.
    pub fn destinations_near(
        &self,
        space: Space,
        centre: [f32; 3],
        radius: f32,
    ) -> impl Iterator<Item = Destination<'_>> {
        self.doors(space)
            .iter()
            .filter(move |door| {
                let d: f32 = (0..3).map(|i| (door.position[i] - centre[i]).powi(2)).sum();
                d <= radius * radius
            })
            .filter_map(|door| self.destination(door))
    }

    /// Number of teleport doors in the load order.
    pub fn door_count(&self) -> usize {
        self.doors.values().map(Vec::len).sum()
    }

    pub fn exterior_count(&self) -> usize {
        self.exterior.len()
    }

    pub fn reference_count(&self) -> usize {
        self.refs.values().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests;
