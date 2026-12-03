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
//! This module is the table only; what an actor's values are and how the
//! commands change them comes next (STATUS.md).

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
