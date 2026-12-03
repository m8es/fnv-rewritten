//! Actors' faction membership.
//!
//! An actor is a placed reference whose base object is an NPC or a
//! creature. Its factions start as the base record's list and are read
//! the first time something asks; changes belong to the reference, not to
//! the base.
//!
//! * `GetInFaction` is 1 for a member; `GetFactionRank` is the rank, or -1
//!   for a non-member or a reference that is not an actor.
//! * `AddToFaction` makes the actor a member with the given rank (changing
//!   the rank of one that already is); `RemoveFromFaction` ends the
//!   membership.
//!
//! Not handled yet: actors that take their factions from a template, and
//! the original's one-entry `GetInFaction` cache (which can return a stale
//! answer for the same actor and faction asked twice in a row).

use crate::Game;
use fnv_esm::{GlobalFormId, RecordType};
use fnv_records::{Creature, Npc};

/// Script-visible state of one actor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActorState {
    /// Factions and the actor's rank in each.
    pub factions: Vec<(GlobalFormId, i8)>,
}

impl ActorState {
    pub fn faction_rank(&self, faction: GlobalFormId) -> Option<i8> {
        self.factions
            .iter()
            .find(|(f, _)| *f == faction)
            .map(|&(_, rank)| rank)
    }
}

impl Game<'_> {
    /// State of the actor `id`, read from its base record on first use.
    /// `None` if `id` is not a reference to an NPC or creature.
    pub fn actor(&mut self, id: GlobalFormId) -> Option<&mut ActorState> {
        if !self.actors.contains_key(&id) {
            let base = self.reference(id)?.base?;
            let (owner, rec) = self.lo.get(base).ok()??;
            // A base record that does not parse gives an actor without
            // factions.
            let common = match rec.record_type() {
                RecordType::Npc => Npc::parse(&rec, owner).map(|n| n.common),
                RecordType::Crea => Creature::parse(&rec, owner).map(|c| c.common),
                _ => return None,
            }
            .unwrap_or_default();
            let mut state = ActorState::default();
            for (faction, rank) in common.factions {
                state.set_rank(faction, rank as i8);
            }
            self.actors.insert(id, state);
        }
        self.actors.get_mut(&id)
    }

    /// `AddToFaction`. False if `id` is not an actor.
    pub fn add_to_faction(&mut self, id: GlobalFormId, faction: GlobalFormId, rank: i8) -> bool {
        self.actor(id).map(|a| a.set_rank(faction, rank)).is_some()
    }

    /// `RemoveFromFaction`. False if `id` is not an actor.
    pub fn remove_from_faction(&mut self, id: GlobalFormId, faction: GlobalFormId) -> bool {
        self.actor(id)
            .map(|a| a.factions.retain(|(f, _)| *f != faction))
            .is_some()
    }
}

impl ActorState {
    fn set_rank(&mut self, faction: GlobalFormId, rank: i8) {
        match self.factions.iter_mut().find(|(f, _)| *f == faction) {
            Some(entry) => entry.1 = rank,
            None => self.factions.push((faction, rank)),
        }
    }
}
