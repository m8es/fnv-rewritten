//! Showing and hiding references as scripts enable and disable them.
//!
//! A cell's model draws every reference that is not deleted, including
//! those that start disabled (a quest may enable them later: in
//! Goodsprings' saloon, Trudy and Joe Cobb). [`apply`] asks, for each
//! reference of each loaded model, whether it is disabled now (the game
//! state, or without one the record's "initially disabled" flag) and
//! hides or shows its placements when that changed since it last looked.
//! It is called after cells arrive and before the frame is drawn, so a
//! disabled reference is never seen.

use fnv_esm::GlobalFormId;
use fnv_render::Model;
use fnv_world::scene::Placements;
use std::sync::atomic::{AtomicU8, Ordering};

/// What a reference was last shown as.
const UNKNOWN: u8 = 0;
const SHOWN: u8 = 1;
const HIDDEN: u8 = 2;

/// One reference of a cell's model.
#[derive(Debug)]
pub struct RefSlot {
    /// Its placements, group indices in the model's mesh numbering.
    pub placements: Placements,
    last: AtomicU8,
}

impl RefSlot {
    pub fn new(placements: Placements) -> Self {
        Self {
            placements,
            last: AtomicU8::new(UNKNOWN),
        }
    }

    /// Whether it is hidden at the moment (as last applied).
    pub fn is_hidden(&self) -> bool {
        self.last.load(Ordering::Relaxed) == HIDDEN
    }
}

/// Show or hide every reference of `models` by `disabled(reference,
/// starts_disabled)`, touching only those whose state changed.
pub fn apply(models: &[&Model], disabled: &mut dyn FnMut(GlobalFormId, bool) -> bool) {
    for model in models {
        let Some(payload) = model.payload::<crate::CellPayload>() else {
            continue;
        };
        for slot in &payload.references {
            let hide = disabled(slot.placements.reference, slot.placements.disabled);
            let want = if hide { HIDDEN } else { SHOWN };
            if slot.last.swap(want, Ordering::Relaxed) == want {
                continue;
            }
            for &(mesh, at) in &slot.placements.instances {
                model.set_instance_hidden(mesh, at, hide);
            }
        }
    }
}
