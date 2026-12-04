//! Doors that swing: which placements of a loaded cell are a door's moving
//! leaf, and playing their `Open` and `Close` clips.
//!
//! A cell's loader attaches [`CellDoors`] to the cell's model (see
//! `fnv_world::scene::assemble_cell`). [`DoorMotion`] keeps which doors
//! are playing a clip and, each frame, moves those doors' leaves in
//! whichever loaded model holds them. A door that is not loaded at the
//! moment simply is not drawn moving; its clip keeps time.

use fnv_esm::GlobalFormId;
use fnv_render::camera::Mat4;
use fnv_render::Model;
use fnv_world::animated::AnimatedMesh;
use fnv_world::transform::Placement;
use std::collections::HashMap;
use std::sync::Arc;

/// One door of a cell's model.
#[derive(Debug, Clone)]
pub struct DoorSlot {
    pub reference: GlobalFormId,
    pub mesh: Arc<AnimatedMesh>,
    pub placement: Placement,
    /// For each moving part: (mesh index in the model, placement index).
    pub parts: Vec<(usize, usize)>,
}

/// The swinging doors of one cell's model.
#[derive(Debug, Clone, Default)]
pub struct CellDoors(pub Vec<DoorSlot>);

/// A clip a door is playing.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Playing {
    open: bool,
    /// Seconds since the clip started.
    seconds: f32,
    /// The clip's length.
    length: f32,
}

/// Where each door is in its swing.
#[derive(Debug, Default)]
pub struct DoorMotion {
    doors: HashMap<GlobalFormId, Playing>,
    /// Doors whose pose changed since the last [`DoorMotion::apply`].
    dirty: Vec<GlobalFormId>,
}

fn find<'a>(models: &[&'a Model], door: GlobalFormId) -> Option<(&'a Model, &'a DoorSlot)> {
    models.iter().find_map(|m| {
        let doors = m.payload::<CellDoors>()?;
        doors
            .0
            .iter()
            .find(|d| d.reference == door)
            .map(|d| (*m, d))
    })
}

impl DoorMotion {
    /// Start opening `door` (from closed, or from where a closing swing
    /// has got to). Returns how long until it is fully open, or `None` if
    /// no loaded model has that door swinging (it then opens at once).
    pub fn open(&mut self, models: &[&Model], door: GlobalFormId) -> Option<f32> {
        self.play(models, door, true)
    }

    /// Start closing `door`. As [`DoorMotion::open`].
    pub fn close(&mut self, models: &[&Model], door: GlobalFormId) -> Option<f32> {
        self.play(models, door, false)
    }

    fn play(&mut self, models: &[&Model], door: GlobalFormId, open: bool) -> Option<f32> {
        let (_, slot) = find(models, door)?;
        let clip = if open { "Open" } else { "Close" };
        let length = slot.mesh.clip_length(clip).unwrap_or(0.0);
        // Turning round part way: start the other clip as far in as the
        // swing still has to go.
        let seconds = match self.doors.get(&door) {
            Some(p) if p.open != open && p.length > 0.0 => {
                let done = (p.seconds / p.length).clamp(0.0, 1.0);
                (1.0 - done) * length
            }
            Some(p) if p.open == open => p.seconds,
            _ => 0.0,
        };
        self.doors.insert(
            door,
            Playing {
                open,
                seconds,
                length,
            },
        );
        self.dirty.push(door);
        Some((length - seconds).max(0.0))
    }

    /// Whether `door` has finished opening.
    pub fn is_open(&self, door: GlobalFormId) -> bool {
        self.doors
            .get(&door)
            .is_some_and(|p| p.open && p.seconds >= p.length)
    }

    /// Advance every swing by `seconds`.
    pub fn advance(&mut self, seconds: f32) {
        for (door, p) in &mut self.doors {
            if p.seconds < p.length {
                p.seconds = (p.seconds + seconds).min(p.length);
                self.dirty.push(*door);
            }
        }
    }

    /// Put every door that moved (or was loaded since) where its swing is,
    /// in the models that hold it. Doors that finished closing are
    /// forgotten: they are at rest.
    pub fn apply(&mut self, models: &[&Model]) {
        self.dirty.sort_unstable();
        self.dirty.dedup();
        for door in self.dirty.drain(..) {
            let Some(p) = self.doors.get(&door).copied() else {
                continue;
            };
            if let Some((model, slot)) = find(models, door) {
                let clip = if p.open { "Open" } else { "Close" };
                let pose = slot.mesh.pose(Some(clip), p.seconds);
                for (&(mesh, at), xf) in slot.parts.iter().zip(&pose) {
                    let m = Mat4::from_cols_array(&slot.placement.then(xf).to_cols_array());
                    model.move_instance(mesh, at, m);
                }
            }
            if !p.open && p.seconds >= p.length {
                self.doors.remove(&door);
            }
        }
    }

    /// Mark every playing door as needing to be placed again (after cells
    /// were loaded: a new model starts with its doors closed).
    pub fn refresh(&mut self) {
        self.dirty.extend(self.doors.keys().copied());
    }
}
