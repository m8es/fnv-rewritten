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
//! * Life: an actor is alive or dead. Killing a dead actor does nothing. An
//!   *essential* actor (a flag of its base) cannot be killed: the
//!   original knocks it out instead, which is not modelled, so it simply
//!   stays alive. A death is counted for the actor's base (`GetDeadCount`),
//!   tells the actor's script (`OnDeath`, with the killer), and is
//!   reported as [`Event::Died`]. `KillActor [killer]` kills the actor it
//!   is called on; `ResurrectActor` brings it back (the death stays
//!   counted). `GetDead` is 1 for a dead actor, 0 for anything else.
//!
//! * `SetEssential base flag` changes the flag on the base (as the
//!   original does: every actor placing it, including ones already met).
//! * `SetRestrained flag` / `SetUnconscious flag` hold an actor in place /
//!   knock it out (any non-zero flag), read back by the `GetRestrained` /
//!   `GetUnconscious` conditions (0 for anything not an actor). Their
//!   effect on movement and AI belongs to the AI, which is not built yet.
//! * `SetGhost flag`: nothing can hurt the actor (any flag above 0).
//! * Faction relations: `SetAlly a b [a-friend] [b-friend]` makes each
//!   faction the other's ally (or friend, with the flag); `SetEnemy a b
//!   [a-neutral] [b-neutral]` makes them enemies (or neutral). A relation
//!   already in a faction's record keeps its disposition modifier.
//! * Karma: `RewardKarma amount` (see [`Game::reward_karma`]).
//! * Notes: `AddNote note` gives the player a note (a second time changes
//!   nothing); `GetHasNote note` is 1 once the player has it, whatever it is
//!   asked on.
//! * Script packages: `AddScriptPackage package` makes the package the
//!   actor's current one, over whatever its own package list says, until
//!   `RemoveScriptPackage`. The actor's script hears `PackageChange`
//!   about the scripted package it replaces and `PackageStart` about the
//!   new one. Running the package is the AI's job (not built yet).
//! * Experience: `RewardXP amount` adds to the player's experience
//!   points and is reported as [`Event::ExperienceGained`].
//!
//! Not handled yet: perks that change experience gains, levelling up,
//! the package an actor's own list picks (so `PackageChange` is only
//! sent for scripted packages), actors placed dead (how the data marks a corpse is
//! not established: no placed actor of the game uses a record flag for
//! it), experience for a kill credited to the player, limb
//! damage arguments of `KillActor`, unconsciousness, leveled actors'
//! death counts, `RemovePerk` (whether it takes one rank or all is not
//! established), perk effects, actors that take their factions from a template, and
//! the original's one-entry `GetInFaction` cache (which can return a stale
//! answer for the same actor and faction asked twice in a row).

use crate::events::Event;
use crate::script_events::ScriptEvent;
use crate::Game;
use fnv_esm::{GlobalFormId, RecordType};
use fnv_records::{Creature, Faction, Npc, Perk};

/// Script-visible state of one actor.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActorState {
    /// Factions and the actor's rank in each.
    pub factions: Vec<(GlobalFormId, i8)>,
    /// Perks and the actor's rank in each: its own list, then the
    /// alternate list.
    pub perks: [Vec<(GlobalFormId, u8)>; 2],
    pub dead: bool,
    /// Its actor values as its base record gives them, by index
    /// ([`crate::actor_values`]).
    pub(crate) base_values: Vec<f32>,
    /// Actor values set for this actor, over the base.
    pub(crate) set_values: Vec<(u16, f32)>,
    /// Damage taken by actor values (negative lowers them).
    pub(crate) damage: Vec<(u16, f32)>,
    /// The package a script gave it (`AddScriptPackage`).
    pub script_package: Option<GlobalFormId>,
    /// Its base is flagged essential: it cannot be killed.
    pub essential: bool,
    /// Held in place by a script (`SetRestrained`).
    pub restrained: bool,
    /// Knocked out by a script (`SetUnconscious`).
    pub unconscious: bool,
    /// Nothing can hurt it (`SetGhost`).
    pub ghost: bool,
}

impl ActorState {
    /// The damage taken by actor value `index` (0 for none).
    pub(crate) fn damage_of(&self, index: u16) -> f32 {
        self.damage
            .iter()
            .find(|(i, _)| *i == index)
            .map_or(0.0, |d| d.1)
    }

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
            let (common, base_values) = match rec.record_type() {
                RecordType::Npc => Npc::parse(&rec, owner).map(|n| {
                    let offsets = !n.common.auto_calculated();
                    let skills = std::array::from_fn(|i| {
                        n.skill_values[i].saturating_add(if offsets {
                            n.skill_offsets[i]
                        } else {
                            0
                        })
                    });
                    let values = crate::actor_values::base_values(
                        &n.common,
                        &n.special,
                        n.base_health,
                        Some(skills),
                    );
                    (n.common, values)
                }),
                RecordType::Crea => Creature::parse(&rec, owner).map(|c| {
                    let values = crate::actor_values::base_values(
                        &c.common,
                        &c.special,
                        c.health as i32,
                        None,
                    );
                    (c.common, values)
                }),
                _ => return None,
            }
            .unwrap_or_default();
            let essential = self
                .essential_bases
                .get(&base)
                .copied()
                .unwrap_or_else(|| common.essential());
            let mut state = ActorState {
                essential,
                base_values,
                ..Default::default()
            };
            for (faction, rank) in common.factions {
                state.set_rank(faction, rank as i8);
            }
            self.actors.insert(id, state);
        }
        self.actors.get_mut(&id)
    }

    /// `SetEssential`: change the essential flag of the actor base `base`,
    /// for every actor placing it, now and later.
    pub fn set_essential(&mut self, base: GlobalFormId, essential: bool) {
        self.essential_bases.insert(base, essential);
        let placed: Vec<GlobalFormId> = self.actors.keys().copied().collect();
        for id in placed {
            if self.reference(id).and_then(|r| r.base) == Some(base) {
                if let Some(actor) = self.actors.get_mut(&id) {
                    actor.essential = essential;
                }
            }
        }
    }

    /// `SetRestrained`. False if `id` is not an actor.
    pub fn set_restrained(&mut self, id: GlobalFormId, on: bool) -> bool {
        self.actor(id).map(|a| a.restrained = on).is_some()
    }

    /// `SetGhost`. False if `id` is not an actor.
    pub fn set_ghost(&mut self, id: GlobalFormId, on: bool) -> bool {
        self.actor(id).map(|a| a.ghost = on).is_some()
    }

    /// A faction's relations with others, read from its record on first
    /// use (none for a form that is not a faction).
    fn relations(&mut self, faction: GlobalFormId) -> &mut Vec<(GlobalFormId, i32, u32)> {
        let lo = self.lo;
        self.faction_relations.entry(faction).or_insert_with(|| {
            lo.get(faction)
                .ok()
                .flatten()
                .filter(|(_, rec)| rec.record_type() == RecordType::Fact)
                .and_then(|(owner, rec)| Faction::parse(&rec, owner).ok())
                .map(|f| {
                    f.relations
                        .iter()
                        .map(|r| (r.faction, r.modifier, r.combat_reaction))
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// How `faction` fights `other`: 0 neutral, 1 enemy, 2 ally, 3 friend
    /// (its record's relation, then what scripts set).
    pub fn fight_reaction(&mut self, faction: GlobalFormId, other: GlobalFormId) -> u32 {
        self.relations(faction)
            .iter()
            .find(|r| r.0 == other)
            .map_or(0, |r| r.2)
    }

    /// Set how `faction` fights `other`, as the original does: an existing
    /// relation keeps its disposition modifier; a new one (made only for a
    /// reaction other than neutral) starts at 0.
    pub fn set_fight_reaction(
        &mut self,
        faction: GlobalFormId,
        other: GlobalFormId,
        reaction: u32,
    ) {
        let relations = self.relations(faction);
        match relations.iter_mut().find(|r| r.0 == other) {
            Some(r) => r.2 = reaction,
            None if reaction != 0 => relations.push((other, 0, reaction)),
            None => {}
        }
    }

    /// `SetUnconscious`. False if `id` is not an actor.
    pub fn set_unconscious(&mut self, id: GlobalFormId, on: bool) -> bool {
        self.actor(id).map(|a| a.unconscious = on).is_some()
    }

    /// `RewardKarma amount`: change the player's karma within `iKarmaMin`
    /// and `iKarmaMax` (-1000 and 1000 unless the load order changes
    /// them). Reported as [`Event::KarmaChanged`] even when nothing
    /// changes; false if the player has no actor record.
    pub fn reward_karma(&mut self, amount: i32) -> bool {
        let Some(karma) = crate::actor_values::index_of("Karma") else {
            return false;
        };
        let Some(current) = self.actor_value(crate::PLAYER_REF, karma) else {
            return false;
        };
        let current = current as i32;
        let least = self.setting_f32("ikarmamin").map_or(-1000, |v| v as i32);
        let most = self.setting_f32("ikarmamax").map_or(1000, |v| v as i32);
        let amount = if amount < 0 {
            amount.max(least.saturating_sub(current))
        } else {
            amount.min(most.saturating_sub(current))
        };
        self.emit(Event::KarmaChanged { amount });
        if (amount > 0 && current >= most) || (amount < 0 && current <= least) {
            return true;
        }
        let actor = self.actor(crate::PLAYER_REF);
        if let Some(a) = actor {
            let now = (current + amount) as f32;
            match a.set_values.iter_mut().find(|(i, _)| *i == karma) {
                Some(entry) => entry.1 = now,
                None => a.set_values.push((karma, now)),
            }
        }
        true
    }

    /// `AddNote`: give the player a note, once; reported as
    /// [`Event::NoteAdded`] the first time.
    pub fn add_note(&mut self, note: GlobalFormId) -> bool {
        if self.player_notes.contains(&note) {
            return false;
        }
        self.player_notes.push(note);
        self.emit(Event::NoteAdded { note });
        true
    }

    /// `GetHasNote`: whether the player has the note.
    pub fn has_note(&self, note: GlobalFormId) -> bool {
        self.player_notes.contains(&note)
    }

    /// `GetDead`: whether `id` is a dead actor.
    pub fn is_dead(&mut self, id: GlobalFormId) -> bool {
        self.actor(id).is_some_and(|a| a.dead)
    }

    /// Kill the actor `id`, by `killer` if there is one. False if `id` is
    /// not an actor, is dead already, or is essential.
    pub fn kill(&mut self, id: GlobalFormId, killer: Option<GlobalFormId>) -> bool {
        let Some(actor) = self.actor(id) else {
            return false;
        };
        if actor.dead || actor.essential {
            return false;
        }
        actor.dead = true;
        if let Some(base) = self.reference(id).and_then(|r| r.base) {
            let count = self.dead_counts.entry(base).or_insert(0);
            *count = count.saturating_add(1);
        }
        self.signal(id, ScriptEvent::Death, killer);
        self.emit(Event::Died { actor: id, killer });
        true
    }

    /// `AddScriptPackage`. False if `id` is not an actor.
    pub fn add_script_package(&mut self, id: GlobalFormId, package: GlobalFormId) -> bool {
        let Some(actor) = self.actor(id) else {
            return false;
        };
        let old = actor.script_package.replace(package);
        if let Some(old) = old {
            self.signal(id, ScriptEvent::PackageChange, Some(old));
        }
        self.signal(id, ScriptEvent::PackageStart, Some(package));
        true
    }

    /// `RemoveScriptPackage`. False if `id` is not an actor.
    pub fn remove_script_package(&mut self, id: GlobalFormId) -> bool {
        self.actor(id).map(|a| a.script_package = None).is_some()
    }

    /// `RewardXP`: the player gains (or, below zero, loses) experience.
    pub fn reward_xp(&mut self, amount: i32) {
        self.player_xp = self.player_xp.saturating_add(amount);
        self.emit(Event::ExperienceGained { amount });
    }

    /// The player's experience points.
    pub fn player_xp(&self) -> i32 {
        self.player_xp
    }

    /// `ResurrectActor`. False if `id` is not a dead actor.
    pub fn resurrect(&mut self, id: GlobalFormId) -> bool {
        match self.actor(id) {
            Some(actor) if actor.dead => {
                actor.dead = false;
                true
            }
            _ => false,
        }
    }

    /// `GetDeadCount`: how many actors of this base have died.
    pub fn dead_count(&self, base: GlobalFormId) -> i16 {
        self.dead_counts.get(&base).copied().unwrap_or(0)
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
