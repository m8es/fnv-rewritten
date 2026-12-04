//! Actor values: the numbered statistics every actor has (S.P.E.C.I.A.L.,
//! skills, health, resistances, AI attributes, limb conditions, and ten
//! free variables).
//!
//! The original registers its 77 values in code, each with an index (the
//! number scripts and records store), the name scripts use, a kind, and
//! flags. [`TABLE`] is that list: facts needed to read scripts and
//! records, not data from the game's files. The flags used so far:
//!
//! * [`flags::SKILL_RANGE`]: the value is kept between 0 and 100;
//! * [`flags::ATTRIBUTE_RANGE`]: kept between 0 and 10, or between 1 and
//!   10 with [`flags::AT_LEAST_ONE`];
//! * [`flags::AMOUNT_AS_GIVEN`]: `DamageActorValue` and
//!   `RestoreActorValue` use the amount with the sign it was given (for
//!   values where more is worse: radiation, hunger, thirst, sleep);
//! * [`flags::NOT_FOR_SCRIPTS`]: scripts and the console cannot change
//!   it (karma and experience have their own commands).
//!
//! What an actor's value is, as far as it is modelled:
//!
//! * The *base* comes from the actor's base record: S.P.E.C.I.A.L.,
//!   health, fatigue, speed multiplier, karma and the AI attributes for
//!   characters and creatures; for a character also the fourteen skills
//!   (the record's skill value plus its skill offset, the offset left out
//!   for a character whose statistics are calculated automatically).
//!   Every other value has a base of 0 here.
//! * `SetActorValue value amount` replaces the value for that one actor
//!   (not for its base). Values that are a choice from a list
//!   (aggression, assistance, confidence, mood) are kept inside the list.
//!   Values scripts may not change are left alone.
//! * `GetActorValue value` is what was set, or else the base.
//!
//! Not modelled yet, so numbers can differ from the original where these
//! matter: values derived by formula (action points, carry weight,
//! resistances, limb conditions; health and skills of automatically
//! calculated actors), the modifier layers that `ModActorValue`,
//! `ForceActorValue`, `DamageActorValue`, `RestoreActorValue`, equipment
//! and effects write to, the ranges values are kept in when read, a
//! creature's skills, and actors that take their statistics from a
//! template or a leveled list.

/// What sort of value it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Aggression, confidence and the like.
    AiAttribute,
    /// S.P.E.C.I.A.L.
    Attribute,
    /// Worked out from other values unless set.
    Derived,
    Resistance,
    /// Limb condition.
    Condition,
    Skill,
    /// Counters and switches (paralysis, radiation, hunger...).
    Counter,
    /// Free for scripts.
    Variable,
}

/// Flag bits of an actor value, as the original numbers them.
pub mod flags {
    /// Kept between 0 and 10.
    pub const ATTRIBUTE_RANGE: u32 = 0x8;
    /// Kept between 0 and 100.
    pub const SKILL_RANGE: u32 = 0x10;
    /// Damage leaves it unchanged.
    pub const NOT_DAMAGED: u32 = 0x100;
    /// Damage and restore commands keep the amount's sign.
    pub const AMOUNT_AS_GIVEN: u32 = 0x200;
    /// Scripts and the console cannot change it.
    pub const NOT_FOR_SCRIPTS: u32 = 0x4000;
    /// With [`ATTRIBUTE_RANGE`]: never below 1.
    pub const AT_LEAST_ONE: u32 = 0x8000;
}

/// One actor value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActorValue {
    /// The name scripts use.
    pub name: &'static str,
    pub kind: Kind,
    pub flags: u32,
}

/// Number of actor values.
pub const COUNT: usize = 77;

/// Index of the first S.P.E.C.I.A.L. value (strength) and of the first
/// skill (barter); the others follow in the records' order.
const FIRST_ATTRIBUTE: usize = 5;
const FIRST_SKILL: usize = 32;

/// How many choices an actor value that is a choice from a list has
/// (`None` for a plain number): values from 0 to one less are valid.
pub fn choices(index: u16) -> Option<u8> {
    match index {
        0 => Some(4),  // aggression
        1 => Some(5),  // confidence
        4 => Some(9),  // mood
        57 => Some(3), // assistance
        _ => None,
    }
}

/// The values a base record gives, by index.
pub(crate) fn base_values(
    common: &fnv_records::ActorCommon,
    special: &[u8; 7],
    health: i32,
    skills: Option<[u8; 14]>,
) -> Vec<f32> {
    let mut values = vec![0.0; COUNT];
    let ai = &common.ai;
    values[0] = ai.aggression as f32;
    values[1] = ai.confidence as f32;
    values[2] = ai.energy as f32;
    values[3] = ai.responsibility as f32;
    values[4] = ai.mood as f32;
    values[57] = ai.assistance as f32;
    for (i, v) in special.iter().enumerate() {
        values[FIRST_ATTRIBUTE + i] = *v as f32;
    }
    values[HEALTH as usize] = health as f32;
    values[21] = common.speed_multiplier as f32;
    values[22] = common.fatigue as f32;
    // The original reads karma as a whole number.
    values[23] = common.karma.trunc();
    if let Some(skills) = skills {
        for (i, v) in skills.iter().enumerate() {
            values[FIRST_SKILL + i] = *v as f32;
        }
    }
    values
}

const fn av(name: &'static str, kind: Kind, flags: u32) -> ActorValue {
    ActorValue { name, kind, flags }
}

/// Index of the health value.
pub const HEALTH: u16 = 16;

/// Every actor value, by index.
pub const TABLE: [ActorValue; 77] = {
    use Kind::*;
    [
        av("Aggression", AiAttribute, 0x101),
        av("Confidence", AiAttribute, 0x101),
        av("Energy", AiAttribute, 0x1),
        av("Responsibility", AiAttribute, 0x1),
        av("Mood", AiAttribute, 0x101),
        av("Strength", Attribute, 0x8009),
        av("Perception", Attribute, 0x8009),
        av("Endurance", Attribute, 0x8009),
        av("Charisma", Attribute, 0x8009),
        av("Intelligence", Attribute, 0x8009),
        av("Agility", Attribute, 0x8009),
        av("Luck", Attribute, 0x8009),
        av("ActionPoints", Derived, 0x0),
        av("CarryWeight", Derived, 0x801),
        av("CritChance", Derived, 0x800),
        av("HealRate", Derived, 0x801),
        av("Health", Derived, 0x10C1),
        av("MeleeDamage", Derived, 0x800),
        av("DamageResist", Resistance, 0x800),
        av("PoisonResist", Resistance, 0x800),
        av("RadResist", Resistance, 0x800),
        av("SpeedMult", Derived, 0x801),
        av("Fatigue", Derived, 0x1841),
        av("Karma", Derived, 0x4000),
        av("XP", Derived, 0x4000),
        av("PerceptionCondition", Condition, 0x821),
        av("EnduranceCondition", Condition, 0x821),
        av("LeftAttackCondition", Condition, 0x821),
        av("RightAttackCondition", Condition, 0x821),
        av("LeftMobilityCondition", Condition, 0x821),
        av("RightMobilityCondition", Condition, 0x821),
        av("BrainCondition", Condition, 0x820),
        av("Barter", Skill, 0x10),
        av("BigGuns", Skill, 0x2000),
        av("EnergyWeapons", Skill, 0x410),
        av("Explosives", Skill, 0x410),
        av("Lockpick", Skill, 0x10),
        av("Medicine", Skill, 0x10),
        av("MeleeWeapons", Skill, 0x410),
        av("Repair", Skill, 0x10),
        av("Science", Skill, 0x10),
        av("Guns", Skill, 0x410),
        av("Sneak", Skill, 0x11),
        av("Speech", Skill, 0x10),
        av("Survival", Skill, 0x10),
        av("Unarmed", Skill, 0x410),
        av("InventoryWeight", Derived, 0x1),
        av("Paralysis", Counter, 0x1),
        av("Invisibility", Counter, 0x0),
        av("Chameleon", Counter, 0x0),
        av("NightEye", Counter, 0x0),
        av("Turbo", Counter, 0x0),
        av("FireResist", Resistance, 0x0),
        av("WaterBreathing", Counter, 0x1),
        av("RadiationRads", Counter, 0x220),
        av("BloodyMess", Counter, 0x0),
        av("UnarmedDamage", Derived, 0x800),
        av("Assistance", AiAttribute, 0x101),
        av("ElectricResist", Resistance, 0x0),
        av("FrostResist", Resistance, 0x0),
        av("EnergyResist", Resistance, 0x0),
        av("EmpResist", Resistance, 0x0),
        av("Variable01", Variable, 0x0),
        av("Variable02", Variable, 0x0),
        av("Variable03", Variable, 0x0),
        av("Variable04", Variable, 0x0),
        av("Variable05", Variable, 0x0),
        av("Variable06", Variable, 0x0),
        av("Variable07", Variable, 0x0),
        av("Variable08", Variable, 0x0),
        av("Variable09", Variable, 0x0),
        av("Variable10", Variable, 0x0),
        av("IgnoreCrippledLimbs", Variable, 0x1),
        av("Dehydration", Counter, 0x221),
        av("Hunger", Counter, 0x221),
        av("SleepDeprevation", Counter, 0x221),
        av("DamageThreshold", Resistance, 0x800),
    ]
};

/// The actor value with this index.
pub fn get(index: u16) -> Option<&'static ActorValue> {
    TABLE.get(index as usize)
}

/// The index of the actor value scripts call `name` (case-insensitive).
pub fn index_of(name: &str) -> Option<u16> {
    TABLE
        .iter()
        .position(|v| v.name.eq_ignore_ascii_case(name))
        .map(|i| i as u16)
}

// Damage, from the original: `DamageActorValue` lowers a value by the
// amount's size (keeping the sign only for values flagged so: radiation,
// hunger, thirst, sleep); values flagged as not damaged (the AI
// attributes) and values scripts may not change are left alone. Damage is
// a separate figure from the base, so `GetActorValue` is the base plus
// damage, `GetBaseActorValue` the base alone, and `RestoreActorValue`
// raises a damaged value back towards its base, never past it. Health at
// or below zero kills; the original does that in the actor's own update
// and through its difficulty scaling of the player's and enemies' health
// damage, neither of which is modelled yet.

impl crate::Game<'_> {
    /// `GetActorValue`: the actor's value now, its base with any damage.
    /// `None` if `id` is not an actor or `index` is not an actor value.
    pub fn actor_value(&mut self, id: fnv_esm::GlobalFormId, index: u16) -> Option<f32> {
        let base = self.base_actor_value(id, index)?;
        let damage = self.actor(id)?.damage_of(index);
        Some(base + damage)
    }

    /// `GetBaseActorValue`: the value before damage: the base record's,
    /// or what a script set.
    pub fn base_actor_value(&mut self, id: fnv_esm::GlobalFormId, index: u16) -> Option<f32> {
        get(index)?;
        let actor = self.actor(id)?;
        let set = actor.set_values.iter().find(|(i, _)| *i == index);
        Some(match set {
            Some((_, value)) => *value,
            None => actor
                .base_values
                .get(index as usize)
                .copied()
                .unwrap_or(0.0),
        })
    }

    /// Add `delta` to an actor value's damage. Values flagged as not
    /// damaged ignore it. (The original also limits a single fall of
    /// some values, those flagged 0x20, to their base; which of its
    /// processes apply that is not established, so it is not done here.)
    fn damage_by(&mut self, id: fnv_esm::GlobalFormId, index: u16, delta: f32) -> bool {
        let Some(info) = get(index) else {
            return false;
        };
        if info.has(flags::NOT_DAMAGED) {
            return false;
        }
        let Some(actor) = self.actor(id) else {
            return false;
        };
        match actor.damage.iter_mut().find(|(i, _)| *i == index) {
            Some(entry) => entry.1 += delta,
            None => actor.damage.push((index, delta)),
        }
        true
    }

    /// `DamageActorValue value amount`: lower the value by the amount
    /// (its size; values flagged to keep the sign take it as given).
    /// Health at or below zero kills the actor (an essential one stays
    /// alive, see [`crate::actors`]). False when nothing changed: not an
    /// actor, not for scripts, or not damaged.
    pub fn damage_actor_value(
        &mut self,
        id: fnv_esm::GlobalFormId,
        index: u16,
        amount: f32,
    ) -> bool {
        let Some(info) = get(index) else {
            return false;
        };
        if !info.scripts_may_change() {
            return false;
        }
        let delta = if info.has(flags::AMOUNT_AS_GIVEN) {
            amount
        } else {
            -amount.abs()
        };
        if !self.damage_by(id, index, delta) {
            return false;
        }
        if index == HEALTH && self.actor_value(id, HEALTH).is_some_and(|h| h <= 0.0) {
            self.kill(id, None);
        }
        true
    }

    /// `RestoreActorValue value amount`: undo damage, never past the base
    /// (values flagged to keep the sign take a negative amount as given).
    pub fn restore_actor_value(
        &mut self,
        id: fnv_esm::GlobalFormId,
        index: u16,
        amount: f32,
    ) -> bool {
        let Some(info) = get(index) else {
            return false;
        };
        if !info.scripts_may_change() {
            return false;
        }
        let amount = if info.has(flags::AMOUNT_AS_GIVEN) {
            -amount
        } else {
            amount.abs()
        };
        let Some(damage) = self.actor(id).map(|a| a.damage_of(index)) else {
            return false;
        };
        if amount > 0.0 && damage < 0.0 {
            self.damage_by(id, index, amount.min(-damage))
        } else if info.has(flags::AMOUNT_AS_GIVEN) && amount < 0.0 {
            self.damage_by(id, index, amount)
        } else {
            false
        }
    }

    /// `GetHealthPercentage`: health now over base health (1 for an
    /// actor with no base health). `None` if `id` is not an actor.
    pub fn health_percentage(&mut self, id: fnv_esm::GlobalFormId) -> Option<f32> {
        let base = self.base_actor_value(id, HEALTH)?;
        let now = self.actor_value(id, HEALTH)?;
        Some(if base == 0.0 { 1.0 } else { now / base })
    }

    /// `SetActorValue`. False if `id` is not an actor, `index` is not an
    /// actor value, or scripts may not change it.
    pub fn set_actor_value(&mut self, id: fnv_esm::GlobalFormId, index: u16, value: f32) -> bool {
        if !get(index).is_some_and(ActorValue::scripts_may_change) {
            return false;
        }
        let Some(actor) = self.actor(id) else {
            return false;
        };
        let value = match choices(index) {
            Some(count) => value.clamp(0.0, count as f32 - 1.0),
            None => value,
        };
        match actor.set_values.iter_mut().find(|(i, _)| *i == index) {
            Some(entry) => entry.1 = value,
            None => actor.set_values.push((index, value)),
        }
        true
    }
}

impl ActorValue {
    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// Whether scripts and the console may change it.
    pub fn scripts_may_change(&self) -> bool {
        !self.has(flags::NOT_FOR_SCRIPTS)
    }

    /// `value` brought into the range this actor value is kept in.
    pub fn clamp(&self, value: f32) -> f32 {
        if self.has(flags::SKILL_RANGE) {
            value.clamp(0.0, 100.0)
        } else if self.has(flags::ATTRIBUTE_RANGE) {
            let least = if self.has(flags::AT_LEAST_ONE) {
                1.0
            } else {
                0.0
            };
            value.clamp(least, 10.0)
        } else {
            value
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_lookups_and_ranges() {
        assert_eq!(index_of("health"), Some(HEALTH));
        assert_eq!(index_of("DamageThreshold"), Some(76));
        assert_eq!(index_of("Nonsense"), None);
        assert!(get(77).is_none());
        let names: std::collections::HashSet<_> =
            TABLE.iter().map(|v| v.name.to_ascii_lowercase()).collect();
        assert_eq!(names.len(), TABLE.len(), "names are unique");

        let (strength, guns, health, karma) = (
            get(5).unwrap(),
            get(41).unwrap(),
            get(HEALTH).unwrap(),
            get(23).unwrap(),
        );
        assert_eq!((strength.kind, guns.kind), (Kind::Attribute, Kind::Skill));
        assert_eq!([strength.clamp(0.0), strength.clamp(14.0)], [1.0, 10.0]);
        assert_eq!([guns.clamp(-5.0), guns.clamp(250.0)], [0.0, 100.0]);
        assert_eq!(health.clamp(-40.0), -40.0);
        assert!(health.scripts_may_change() && !karma.scripts_may_change());
        assert!(get(54).unwrap().has(flags::AMOUNT_AS_GIVEN));
    }
}
