//! Actors' faction membership and perks.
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
//! * Perks: an actor has a rank in each perk it holds, in two separate
//!   lists (its own, and the "alternate" list used for perks a companion
//!   gives the player's team). `AddPerk` raises the rank by one unless the
//!   perk is already at its last rank, and answers with the rank the actor
//!   then has. `HasPerk` is 1 for any rank above 0.
//!
//! Not handled yet: `RemovePerk` (whether it takes one rank or all is not
//! established), perk effects, actors that take their factions from a template, and
//! the original's one-entry `GetInFaction` cache (which can return a stale
//! answer for the same actor and faction asked twice in a row).

use crate::Game;
use fnv_esm::{GlobalFormId, RecordType};
use fnv_records::{Creature, Npc, Perk};

/// Script-visible state of one actor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActorState {
    /// Factions and the actor's rank in each.
    pub factions: Vec<(GlobalFormId, i8)>,
    /// Perks and the actor's rank in each: its own list, then the
    /// alternate list.
    pub perks: [Vec<(GlobalFormId, u8)>; 2],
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

    /// The actor's rank in a perk (0 without it, or if `id` is not an
    /// actor), from its own list or the alternate one.
    pub fn perk_rank(&mut self, id: GlobalFormId, perk: GlobalFormId, alternate: bool) -> u8 {
        self.actor(id)
            .and_then(|a| a.perks[alternate as usize].iter().find(|(p, _)| *p == perk))
            .map_or(0, |&(_, rank)| rank)
    }

    /// `AddPerk`: one more rank, up to the perk's number of ranks. Returns
    /// the rank the actor has afterwards; `None` if `id` is not an actor
    /// or `perk` is not a perk.
    pub fn add_perk(
        &mut self,
        id: GlobalFormId,
        perk: GlobalFormId,
        alternate: bool,
    ) -> Option<u8> {
        let ranks = {
            let (owner, rec) = self.lo.get(perk).ok()??;
            if rec.record_type() != RecordType::Perk {
                return None;
            }
            // A perk record that does not parse has no ranks to give.
            Perk::parse(&rec, owner).map_or(0, |p| p.ranks)
        };
        let list = &mut self.actor(id)?.perks[alternate as usize];
        let rank = list.iter().find(|(p, _)| *p == perk).map_or(0, |e| e.1);
        if ranks <= rank {
            return Some(rank);
        }
        match list.iter_mut().find(|(p, _)| *p == perk) {
            Some(entry) => entry.1 = rank + 1,
            None => list.push((perk, rank + 1)),
        }
        Some(rank + 1)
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
