//! The player's reputation with factions and towns.
//!
//! Each reputation (`REPU`) has two run-time values, fame (type 1 in
//! script commands) and infamy (type 0), both starting at 0 and limited to
//! the record's maximum.
//!
//! * The "exact" commands add or remove a given amount. Adding only
//!   checks the maximum and removing only checks 0, as in the original
//!   (so a negative amount can pass the other limit).
//! * `AddReputation` / `RemoveReputation` take a size from 1 to 5 instead
//!   and use the game settings `fReputationBumpVeryMinor`, `…Minor`,
//!   `…Average`, `…Major`, `…VeryMajor`; any other size does nothing.
//! * A type other than 0 or 1 makes the command fail.
//!
//! The bump settings are not in `FalloutNV.esm`; they come from the
//! executable's defaults, of which only the first (1.0) is known so far.
//! A bump whose setting is unknown changes nothing and is reported by
//! [`Game::reputation_bump`] returning `None`.

use crate::Game;
use fnv_esm::GlobalFormId;

/// Game settings for bump sizes 1 to 5, with the executable's default
/// where it is known.
const BUMPS: [(&str, Option<f32>); 5] = [
    ("freputationbumpveryminor", Some(1.0)),
    ("freputationbumpminor", None),
    ("freputationbumpaverage", None),
    ("freputationbumpmajor", None),
    ("freputationbumpverymajor", None),
];

/// The player's standing with one faction or town.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReputationState {
    pub max: f32,
    pub fame: f32,
    pub infamy: f32,
}

impl ReputationState {
    pub(crate) fn new(max: f32) -> Self {
        ReputationState {
            max,
            fame: 0.0,
            infamy: 0.0,
        }
    }

    fn value_mut(&mut self, which: Standing) -> &mut f32 {
        match which {
            Standing::Fame => &mut self.fame,
            Standing::Infamy => &mut self.infamy,
        }
    }
}

/// Which of a reputation's two values a command changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Infamy,
    Fame,
}

impl Standing {
    /// From a script command's type argument (0 infamy, 1 fame).
    pub fn from_script(kind: i32) -> Option<Self> {
        match kind {
            0 => Some(Standing::Infamy),
            1 => Some(Standing::Fame),
            _ => None,
        }
    }
}

impl Game<'_> {
    pub fn reputation(&self, id: GlobalFormId) -> Option<&ReputationState> {
        self.reputations.get(&id)
    }

    /// Add `amount` of fame or infamy, up to the maximum. False if there
    /// is no such reputation.
    pub fn add_reputation(&mut self, id: GlobalFormId, which: Standing, amount: f32) -> bool {
        let Some(rep) = self.reputations.get_mut(&id) else {
            return false;
        };
        let max = rep.max;
        let value = rep.value_mut(which);
        *value += amount;
        if *value > max {
            *value = max;
        }
        true
    }

    /// Remove `amount` of fame or infamy, down to 0. False if there is no
    /// such reputation.
    pub fn remove_reputation(&mut self, id: GlobalFormId, which: Standing, amount: f32) -> bool {
        let Some(rep) = self.reputations.get_mut(&id) else {
            return false;
        };
        let value = rep.value_mut(which);
        *value -= amount;
        if *value < 0.0 {
            *value = 0.0;
        }
        true
    }

    /// The amount a bump of `size` (1 to 5) adds or removes: the game
    /// setting, or the executable's default if known.
    pub fn reputation_bump(&self, size: i32) -> Option<f32> {
        let (name, default) = *BUMPS.get(usize::try_from(size.checked_sub(1)?).ok()?)?;
        self.setting_f32(name).or(default)
    }
}
