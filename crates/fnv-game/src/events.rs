//! What scripts ask the presentation layers to do.
//!
//! Commands such as `ShowMessage` or `PlaySound` change nothing in the
//! game's state; they ask the interface, audio or renderer for something.
//! The game records each request as an [`Event`] and the layer that owns
//! it takes them with [`Game::drain_events`], normally once a frame.
//!
//! * `ShowMessage message [variables…] [seconds]`: the message record
//!   decides whether it is a corner message or a message box; the
//!   variables fill its number placeholders.
//! * `PlaySound sound [flag]`: a sound not placed in the world. A flag
//!   above 0 plays it as an interface ("system") sound.
//! * `ApplyImageSpaceModifier modifier [strength]` (strength 1 if left
//!   out) and `RemoveImageSpaceModifier modifier`.
//!
//! * Activation ([`crate::activation`]): what an activated object does
//!   by itself belongs to the systems that own doors, containers, items
//!   and dialogue; the game tells them with `Activated`, and tells the
//!   interface about a locked object with `Locked`.
//!
//! If nothing takes the events, the queue stops growing at
//! [`MAX_PENDING_EVENTS`] and later requests are counted as dropped.

use crate::Game;
use fnv_esm::GlobalFormId;

/// Most events kept while nobody drains them.
pub const MAX_PENDING_EVENTS: usize = 4096;

/// A request from a script to a presentation layer.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Message {
        message: GlobalFormId,
        /// Values for the message's number placeholders, in order.
        values: Vec<f64>,
        /// How long to show it, if the script said.
        seconds: Option<i32>,
    },
    Sound {
        sound: GlobalFormId,
        /// Played as an interface sound.
        system: bool,
    },
    ImageSpaceModifier {
        modifier: GlobalFormId,
        strength: f32,
    },
    ImageSpaceModifierRemoved {
        modifier: GlobalFormId,
    },
    /// A reference was activated and does what its kind of object does
    /// (a door opens or leads elsewhere, a container opens, an item is
    /// picked up, an actor talks): see [`crate::activation`].
    Activated {
        target: GlobalFormId,
        /// Who activated it.
        by: GlobalFormId,
    },
    /// The player's experience changed by `amount` (`RewardXP`).
    ExperienceGained {
        amount: i32,
    },
    /// An actor died (see [`crate::actors`]).
    Died {
        actor: GlobalFormId,
        killer: Option<GlobalFormId>,
    },
    /// The player tried a locked reference they cannot open.
    Locked {
        target: GlobalFormId,
    },
    /// A script opened or closed a door, container, terminal or activator
    /// (`SetOpenState`): the presentation plays its open or close swing.
    OpenStateChanged {
        target: GlobalFormId,
        open: bool,
    },
    /// The player's karma was rewarded (`RewardKarma`): the amount after
    /// the limits, shown as a message with the karma sound. Sent even
    /// when the karma is already at its limit, as in the original.
    KarmaChanged {
        amount: i32,
    },
    /// A note joined the player's Pip-Boy notes (`AddNote`).
    NoteAdded {
        note: GlobalFormId,
    },
}

impl Game<'_> {
    /// Record a request for the presentation layers.
    pub(crate) fn emit(&mut self, event: Event) {
        if self.events.len() < MAX_PENDING_EVENTS {
            self.events.push(event);
        } else {
            self.dropped_events += 1;
        }
    }

    /// Take the requests recorded since the last call, oldest first.
    pub fn drain_events(&mut self) -> std::vec::Drain<'_, Event> {
        self.events.drain(..)
    }

    /// Requests recorded and not yet taken.
    pub fn pending_events(&self) -> &[Event] {
        &self.events
    }

    /// Requests thrown away because the queue was full.
    pub fn dropped_events(&self) -> u64 {
        self.dropped_events
    }
}
