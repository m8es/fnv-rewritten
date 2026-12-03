//! The world: which references live in which cell, where they are, and the
//! geometry they contribute.
//!
//! * [`CellIndex`] walks the load order once and records, for every cell,
//!   its placed references (last-loaded version wins, so a plugin can move a
//!   reference to another cell), the exterior grid of each worldspace, and
//!   each cell's terrain record.
//! * [`transform`] turns a reference's stored position, rotation and scale
//!   into a matrix the way the game does.
//! * [`scene`] resolves references to meshes and produces render batches.

#![forbid(unsafe_code)]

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
    /// Cells that are interiors.
    interiors: Vec<GlobalFormId>,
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
        // Reference -> (cell, location): later plugins overwrite earlier ones.
        let mut placed: HashMap<GlobalFormId, (GlobalFormId, RecordLocation)> = HashMap::new();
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
                            let c = fnv_records::Cell::parse(r, owner)?;
                            if let Some((x, y)) = c.grid {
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
                    placed.insert(owner.resolve(r.form_id), (cell, loc));
                } else if t == RecordType::Land {
                    index.land.insert(cell, loc);
                }
                Ok(())
            })?;
        }
        for (id, (cell, loc)) in placed {
            index.refs.entry(cell).or_default().push((id, loc));
        }
        // Stable order (by form ID) so scenes assemble deterministically.
        for v in index.refs.values_mut() {
            v.sort_unstable_by_key(|(id, _)| *id);
        }
        index.interiors = interiors.into_iter().collect();
        index.interiors.sort_unstable();
        Ok(index)
    }

    /// References in `cell`, with the location of their winning version.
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

    pub fn exterior_count(&self) -> usize {
        self.exterior.len()
    }

    pub fn reference_count(&self) -> usize {
        self.refs.values().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests;
