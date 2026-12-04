//! Activation: using a door, a switch, a container, an item, a person.
//!
//! When an actor activates a reference:
//!
//! 1. A disabled reference, and the player as a target, cannot be
//!    activated.
//! 2. A locked reference stays shut unless the actor holds its key; the
//!    player is told it is locked.
//! 3. If the reference's script has an `OnActivate` block, the script
//!    decides. The actor becomes the reference's *action reference*
//!    (what `GetActionRef` and `IsActionRef` report; it stays until the
//!    next activation), an activation is marked as pending, and the
//!    `OnActivate` blocks run. A block consumes the pending mark: without
//!    one it does not run. What the object would do by itself does *not*
//!    happen, unless the script asks for it with `Activate`.
//! 4. Otherwise, the object does what its kind does (*default
//!    activation*): the game records the actor as action reference and
//!    emits [`Event::Activated`] for the system that owns that kind. A
//!    door that leads nowhere swings: open if it was closed, closed if it
//!    was open ([`Event::OpenStateChanged`]); one that leads somewhere does
//!    not change (the traveller goes through).
//!
//! The `Activate [actor] [flag]` command activates the reference it is
//! called on. The actor defaults to that reference's action reference;
//! with none, or a disabled one, nothing happens. With the flag left out
//! or 0 the script is skipped and the default activation happens (this
//! is how an `OnActivate` block lets the normal thing go ahead); with a
//! non-zero flag it is a full activation, `OnActivate` block included.
//! A script never activates anything *as a target* on the player.
//!
//! As in the original, activations nest at most a few levels deep
//! ([`MAX_NESTING`]), so two scripted objects that activate each other
//! stop instead of running forever.
//!
//! An activation's result is whether the default activation happened.
//!
//! Not modelled yet: the original's checks on the player's situation
//! (menus, waiting, sneaking in combat), unnamed objects the player
//! cannot use, activation forwarded through marker objects to a linked
//! reference, and what each kind of object then does.

use crate::events::Event;
use crate::{Game, PLAYER_REF};
use fnv_esm::GlobalFormId;

/// How deep activations (and `OnActivate` blocks) nest.
pub const MAX_NESTING: u32 = 5;

/// Activation in progress across nested calls.
#[derive(Debug, Default)]
pub(crate) struct InProgress {
    /// Nested `Activate` commands running.
    commands: u32,
    /// Nested `OnActivate` blocks running.
    blocks: u32,
    /// The innermost activation did the default activation.
    happened: bool,
}

impl Game<'_> {
    /// `by` activates `target`. True if the default activation happened
    /// (directly, or because the target's script asked for it).
    pub fn activate(&mut self, target: GlobalFormId, by: GlobalFormId) -> bool {
        self.activating.happened = false;
        if target == PLAYER_REF || self.is_disabled(target) != Some(false) {
            return false;
        }
        let Some(state) = self.reference(target) else {
            return false;
        };
        let (lock, use_default) = (state.lock, state.use_default);
        if let Some(lock) = lock.filter(|l| l.locked) {
            let has_key = lock
                .key
                .is_some_and(|key| self.item_count(by, key).unwrap_or(0) > 0);
            if !has_key {
                if by == PLAYER_REF {
                    self.emit(Event::Locked { target });
                }
                return false;
            }
        }
        let scripted = !use_default
            && self.on_activate.is_some_and(|kind| {
                self.reference_program(target)
                    .is_some_and(|s| s.program.has_block(kind))
            });
        if let (true, Some(kind)) = (scripted, self.on_activate) {
            if let Some(state) = self.reference(target) {
                state.activate_pending = true;
                state.action_ref = Some(by);
            }
            if self.activating.blocks < MAX_NESTING {
                self.activating.blocks += 1;
                // The block consumes the pending activation.
                if let Some(state) = self.reference(target) {
                    state.activate_pending = false;
                    state.use_default = false;
                }
                self.activating.happened = false;
                self.run_reference_blocks(target, kind);
                self.activating.blocks -= 1;
            }
            return self.activating.happened;
        }
        if let Some(state) = self.reference(target) {
            state.action_ref = Some(by);
        }
        self.swing_if_door(target);
        self.emit(Event::Activated { target, by });
        self.activating.happened = true;
        true
    }

    /// The `Activate` command on `target`: see the module text.
    pub(crate) fn script_activate(
        &mut self,
        target: GlobalFormId,
        by: Option<GlobalFormId>,
        full: bool,
    ) {
        if target == PLAYER_REF || self.activating.commands > MAX_NESTING {
            return;
        }
        let Some(by) = by.or_else(|| self.reference(target).and_then(|r| r.action_ref)) else {
            return;
        };
        if self.is_disabled(by) != Some(false) {
            return;
        }
        self.activating.commands += 1;
        if full {
            self.activate(target, by);
        } else {
            let was_default = self.reference(target).is_some_and(|r| {
                let was = r.use_default;
                r.use_default = true;
                was
            });
            self.activate(target, by);
            let happened = self.activating.happened;
            if let Some(state) = self.reference(target) {
                state.activate_pending = false;
                state.use_default = was_default;
            }
            self.activating.happened = happened;
        }
        self.activating.commands -= 1;
    }

    /// Who activated `id` last.
    pub fn action_ref(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        self.reference(id)?.action_ref
    }
}
