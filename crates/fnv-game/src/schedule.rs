//! When scripts run.
//!
//! Every frame, in this order:
//!
//! 1. each running quest's script is offered a run, in quest order;
//! 2. the scripts of the references in the loaded cells run: the one
//!    interior the player is in, or every loaded exterior cell, cell by
//!    cell. A reference's script runs every frame, with no delay, and it
//!    runs whether the reference is enabled or disabled;
//! 3. the player's own script, if the player's base object has one.
//!
//! The game does not know by itself which cells are loaded: the layer
//! that streams the world tells it ([`Game::set_loaded_cells`]). Here a
//! cell's references are those authored in it, visited by form ID; a
//! reference that a script moved out of the loaded cells is skipped, and
//! one moved in from elsewhere, or a persistent reference kept in its
//! worldspace's persistent cell, is not picked up yet.
//!
//! A script's run is its `GameMode` blocks plus the blocks of the events
//! waiting for it ([`crate::script_events`]). A reference coming into
//! the loaded cells gets the `Load` event.
//!
//! A quest script holds a countdown:
//!
//! * While the countdown is above zero, the frame's time is taken off it
//!   and added to the script's "seconds passed"; if it is still above
//!   zero, the script does not run this frame.
//! * After a run, the quest's delay (or, if that is zero, the game setting
//!   `fQuestScriptDelayTime`) is added to the countdown and "seconds
//!   passed" goes back to zero. With the setting at zero or below, scripts
//!   run every frame.
//! * `GetSecondsPassed` in a quest script is the time gathered since its
//!   last run, or the frame's time if none has been gathered; in any other
//!   script it is the frame's time.
//! * So that scripts do not all fire in the same frame, each quest
//!   script starts with a different countdown: the n-th quest script
//!   loaded (n counted in its low 8 bits) gets the default delay for
//!   n = 0, and otherwise the default delay times the sum of 1/2, 1/4, …
//!   for each set bit of n, lowest bit first.
//!
//! `fQuestScriptDelayTime` is not in `FalloutNV.esm`; its default in the
//! executable is 5 seconds according to the GECK documentation. Quests
//! are visited in form ID order here (the original walks its quest list).

use crate::Game;
use fnv_esm::GlobalFormId;
use fnv_script::vm::Outcome;

/// The executable's default for `fQuestScriptDelayTime`, in seconds.
const DEFAULT_QUEST_SCRIPT_DELAY: f32 = 5.0;

/// The countdown the `n`-th loaded quest script starts with.
pub(crate) fn initial_countdown(n: u32, default_delay: f32) -> f32 {
    let bits = n & 0xFF;
    if bits == 0 {
        return default_delay;
    }
    let (mut countdown, mut part) = (0.0, default_delay);
    for bit in 0..8 {
        part /= 2.0;
        if bits & (1 << bit) != 0 {
            countdown += part;
        }
    }
    countdown
}

impl Game<'_> {
    /// Seconds between runs of a quest script that sets no delay of its
    /// own.
    pub fn default_quest_delay(&self) -> f32 {
        self.setting_f32("fquestscriptdelaytime")
            .unwrap_or(DEFAULT_QUEST_SCRIPT_DELAY)
    }

    /// Tell the game which cells are loaded, in the order their scripts
    /// run. The scripted references in them get their turn every frame
    /// from the next [`Game::tick`] on.
    pub fn set_loaded_cells(&mut self, cells: &[GlobalFormId]) {
        let mut was = std::mem::take(&mut self.active_refs);
        was.sort_unstable();
        for cell in cells {
            let count = self.cell_refs.get(cell).map_or(0, Vec::len);
            for i in 0..count {
                let Some(reference) = self.cell_refs.get(cell).and_then(|refs| refs.get(i)) else {
                    break;
                };
                let reference = *reference;
                // Any script with blocks may have something to run.
                let scripted = self
                    .reference_program(reference)
                    .is_some_and(|s| !s.program.blocks.is_empty());
                if scripted {
                    self.active_refs.push(reference);
                }
            }
        }
        // What was not loaded a moment ago has just been loaded.
        for i in 0..self.active_refs.len() {
            let reference = self.active_refs[i];
            if was.binary_search(&reference).is_err() {
                self.signal(reference, crate::script_events::ScriptEvent::Load, None);
            }
        }
    }

    /// Number of scripted references in the loaded cells.
    pub fn active_reference_count(&self) -> usize {
        self.active_refs.len()
    }

    /// Advance the game by one frame of `seconds`: every running quest's
    /// script gets its turn, then the scripts of the references in the
    /// loaded cells, then the player's. Returns how many scripts ran.
    pub fn tick(&mut self, seconds: f32) -> usize {
        self.frame_seconds = seconds;
        let Some(game_mode) = self.game_mode else {
            return 0;
        };
        let default_delay = self.default_quest_delay();
        let mut ran = 0;
        for i in 0..self.quest_order.len() {
            let id = self.quest_order[i];
            if !self.quest_script_due(id, seconds) {
                continue;
            }
            // An error ends this run only; the countdown restarts as usual.
            let _: Option<Outcome> = self.run_quest_blocks(id, game_mode);
            ran += 1;
            if let Some(q) = self.quests.get_mut(&id) {
                if default_delay > 0.0 {
                    q.countdown += match q.delay {
                        Some(delay) if delay > 0.0 => delay,
                        _ => default_delay,
                    };
                    q.seconds_passed = 0.0;
                }
            }
        }
        for i in 0..self.active_refs.len() {
            let reference = self.active_refs[i];
            // Still where it was loaded? A script may have moved it away.
            let here = self.ref_cells.get(&reference).copied();
            if self.reference(reference).is_none_or(|r| r.cell != here) {
                continue;
            }
            if self.run_reference_script(reference).is_some() {
                ran += 1;
            }
        }
        if self.run_reference_script(crate::PLAYER_REF).is_some() {
            ran += 1;
        }
        ran
    }

    /// Count the frame against the quest's countdown; true if its script
    /// runs this frame.
    fn quest_script_due(&mut self, id: GlobalFormId, seconds: f32) -> bool {
        let Some(q) = self.quests.get_mut(&id) else {
            return false;
        };
        if !q.running || q.script.is_none() {
            return false;
        }
        if q.countdown > 0.0 {
            q.countdown -= seconds;
            q.seconds_passed += seconds;
            if q.countdown > 0.0 {
                return false;
            }
        }
        true
    }

    /// What `GetSecondsPassed` gives the running script.
    pub fn seconds_passed(&self) -> f32 {
        let gathered = match self.frames.last().map(|f| &f.vars) {
            Some(crate::Vars::Quest(id)) => self.quests.get(id).map_or(0.0, |q| q.seconds_passed),
            _ => 0.0,
        };
        if gathered > 0.0 {
            gathered
        } else {
            self.frame_seconds
        }
    }
}
