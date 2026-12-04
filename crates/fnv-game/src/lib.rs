//! Game state that scripts read and change, and the running of scripts
//! against it.
//!
//! [`Game`] is built from a load order: every global variable (`GLOB`) and
//! quest (`QUST`, with its script's variables) starts in its authored
//! state, later plugins overriding earlier ones. It owns the opcode
//! registry with the vanilla commands implemented so far
//! ([`commands`]), and runs scripts through the VM with itself as the
//! world.
//!
//! Quest stages follow the original's rules:
//!
//! * A stage number is one byte. Setting a stage the quest does not define
//!   does nothing.
//! * Setting a stage starts the quest (unless it is completed and does not
//!   allow repeated stages), raises the quest's current stage if the new
//!   one is higher (it never goes down), and marks the stage done.
//! * Each log entry of the stage whose conditions hold is logged once
//!   (again only if the quest allows repeated stages): its flags can
//!   complete or fail the quest, and its result script runs on the player.
//! * Objectives are dormant, displayed, completed, or completed and
//!   displayed. Scripts cannot change them once the quest is completed
//!   (except by completing all of them). Displaying an objective starts
//!   the quest; "displaying" one that is completed but hidden makes it
//!   plain displayed again, and un-setting completion makes it dormant —
//!   both as the original behaves.
//! * Failing a quest also completes it; a completed quest cannot fail. A
//!   log entry flagged both "complete" and "fail" therefore completes.
//! * Conditions combine as the editor documents: consecutive conditions
//!   joined by "or" form a group, and all groups must hold.
//!
//! Commands and condition functions that are not implemented yet return 0
//! and are counted in [`Game::missing`] / [`Game::missing_conditions`].

#![forbid(unsafe_code)]

pub mod activation;
pub mod actor_values;
pub mod actors;
pub mod commands;
pub mod events;
pub mod inventory;
pub mod location;
pub mod references;
pub mod reputation;
pub mod schedule;
pub mod script_events;

use fnv_esm::script::{EmbeddedScript, ScriptHeader, ScriptRef, ScriptType};
use fnv_esm::{FormId, GlobalFormId, GroupKind, LoadOrder, RecordType};
use fnv_records::{Condition, GameSetting, Global, Operand, Quest, Reputation};
use fnv_script::program::Program;
use fnv_script::registry::{Dispatcher, Registry, Variables};
use fnv_script::vm::{Locals, Machine, Outcome, RunError};
use fnv_script::{Arg, ExeTables, Value};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// The player's reference.
pub const PLAYER_REF: GlobalFormId = GlobalFormId(0x14);
/// The NPC the player's reference places.
pub const PLAYER_BASE: GlobalFormId = GlobalFormId(0x7);

/// `QUST` flag: the quest runs from the start of the game.
const QUEST_START_ENABLED: u8 = 0x01;
/// `QUST` flag: stages can be set, and entries logged, more than once.
const QUEST_REPEAT_STAGES: u8 = 0x04;
/// Log entry flag: logging the entry completes the quest.
const ENTRY_COMPLETES: u8 = 0x01;
/// Log entry flag: logging the entry fails the quest.
const ENTRY_FAILS: u8 = 0x02;
/// Scripts running scripts (a stage result setting another stage, …)
/// deeper than this are stopped.
const MAX_SCRIPT_DEPTH: usize = 64;

/// Where a quest objective stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectiveState {
    #[default]
    Dormant,
    Displayed,
    Completed,
    CompletedDisplayed,
}

impl ObjectiveState {
    pub fn displayed(self) -> bool {
        matches!(self, Self::Displayed | Self::CompletedDisplayed)
    }

    pub fn completed(self) -> bool {
        matches!(self, Self::Completed | Self::CompletedDisplayed)
    }
}

/// A quest's or an object's script, decoded once.
struct QuestScript {
    script: EmbeddedScript,
    program: Program,
    /// Plugin the script record came from (its forms are local to it).
    plugin: u8,
}

/// A quest and where it stands.
pub struct QuestState {
    pub def: Quest,
    /// Plugin the winning quest record came from.
    plugin: u8,
    pub running: bool,
    pub completed: bool,
    pub failed: bool,
    /// Highest stage set so far (what `GetStage` returns).
    pub stage: u8,
    /// Seconds between runs of the quest script, once a script has set
    /// it (`SetQuestDelay`); otherwise the record's.
    pub delay: Option<f32>,
    /// Per stage of `def.stages`: done, and which entries were logged.
    progress: Vec<(bool, Vec<bool>)>,
    /// State of each objective of `def.objectives`.
    objectives: Vec<ObjectiveState>,
    script: Option<Rc<QuestScript>>,
    /// Seconds until the quest script runs again (see [`schedule`]).
    pub countdown: f32,
    /// Seconds gathered since the script last ran.
    pub seconds_passed: f32,
    /// The quest script's variables.
    pub locals: Locals,
}

impl QuestState {
    fn position(&self, stage: u8) -> Option<usize> {
        // Stage numbers are stored as 16 bits but used as one byte.
        self.def.stages.iter().position(|s| s.index as u8 == stage)
    }

    pub fn stage_done(&self, stage: u8) -> bool {
        self.position(stage).is_some_and(|i| self.progress[i].0)
    }

    /// State of the objective numbered `index`, if the quest has it.
    pub fn objective(&self, index: i32) -> Option<ObjectiveState> {
        let i = self.def.objectives.iter().position(|o| o.index == index)?;
        Some(self.objectives[i])
    }

    /// Change an objective as a script would; false if it does not exist.
    fn set_objective(&mut self, index: i32, change: ObjectiveChange) -> bool {
        let Some(i) = self.def.objectives.iter().position(|o| o.index == index) else {
            return false;
        };
        if self.completed {
            return true;
        }
        let now = self.objectives[i];
        let new = match change {
            ObjectiveChange::Display(true) if now.displayed() => return true,
            ObjectiveChange::Display(true) => ObjectiveState::Displayed,
            ObjectiveChange::Complete(true) if now.completed() => return true,
            ObjectiveChange::Complete(true) if now.displayed() => {
                ObjectiveState::CompletedDisplayed
            }
            ObjectiveChange::Complete(true) => ObjectiveState::Completed,
            ObjectiveChange::Display(false) | ObjectiveChange::Complete(false) => {
                ObjectiveState::Dormant
            }
        };
        // Showing an objective starts its quest.
        self.running |= new == ObjectiveState::Displayed;
        self.objectives[i] = new;
        true
    }

    /// Fail the quest: a failed quest also counts as completed, and a
    /// quest already completed cannot fail.
    fn fail(&mut self) {
        if !self.completed {
            self.failed = true;
            self.completed = true;
        }
    }

    fn repeats(&self) -> bool {
        self.def.flags & QUEST_REPEAT_STAGES != 0
    }
}

#[derive(Debug, Clone, Copy)]
enum ObjectiveChange {
    Display(bool),
    Complete(bool),
}

/// Whose variables a running script uses, and which plugin its forms are
/// local to.
struct Frame {
    plugin: u8,
    vars: Vars,
    /// The reference the script runs on, if any.
    this: Option<GlobalFormId>,
}

enum Vars {
    /// The quest's own script instance.
    Quest(GlobalFormId),
    /// A result script's private variables.
    Own(Locals),
    /// The script instance of a placed reference.
    Reference(GlobalFormId),
}

/// What a condition function is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subject {
    /// Plugin the condition came from (its parameters are local to it).
    pub plugin: u8,
    /// The reference the condition runs on, if there is one.
    pub reference: Option<GlobalFormId>,
}

/// A condition function: (game, what it is asked about, raw parameters)
/// to its value.
pub type ConditionFn = fn(&mut Game<'_>, Subject, [u32; 2]) -> f64;

/// `CTDA` run-on: the condition's subject.
const RUN_ON_SUBJECT: u32 = 0;
/// `CTDA` run-on: the reference named in the condition.
const RUN_ON_REFERENCE: u32 = 2;

pub struct Game<'a> {
    lo: &'a LoadOrder,
    tables: &'a ExeTables,
    commands: Rc<Registry<Game<'a>>>,
    conditions: HashMap<u32, ConditionFn>,
    globals: HashMap<GlobalFormId, f32>,
    /// Numeric game settings the load order defines, by lower-case name.
    settings: HashMap<String, f32>,
    reputations: HashMap<GlobalFormId, reputation::ReputationState>,
    quests: HashMap<GlobalFormId, QuestState>,
    /// Placed references scripts have asked about or changed.
    refs: HashMap<GlobalFormId, references::RefState>,
    /// Script variables of the references scripts have asked about
    /// (`None` for a reference without a script).
    ref_locals: HashMap<GlobalFormId, Option<Locals>>,
    /// What happened to scripted references since their script last ran.
    ref_events: HashMap<GlobalFormId, script_events::Pending>,
    /// The block types that run on an event.
    event_blocks: Vec<script_events::EventBlock>,
    /// Reused each run: which blocks of a script run now.
    selected_blocks: Vec<bool>,
    /// The player's experience points.
    player_xp: i32,
    /// The player's notes, in the order they were added.
    player_notes: Vec<GlobalFormId>,
    /// Factions' relations with other factions, read from the record the
    /// first time a script changes one: (other faction, disposition
    /// modifier, combat reaction).
    faction_relations: HashMap<GlobalFormId, Vec<(GlobalFormId, i32, u32)>>,
    /// The quest the player's Pip-Boy shows as active (`ForceActiveQuest`).
    active_quest: Option<GlobalFormId>,
    /// How many actors of each base have died.
    dead_counts: HashMap<GlobalFormId, i16>,
    /// Bases whose essential flag a script changed (`SetEssential`).
    essential_bases: HashMap<GlobalFormId, bool>,
    /// The scripts of the references that have run one, decoded once
    /// (`None` for a reference without a script that decodes).
    ref_scripts: HashMap<GlobalFormId, Option<Rc<QuestScript>>>,
    /// Activation in progress (see [`activation`]).
    activating: activation::InProgress,
    /// The `OnActivate` block type, if the executable's table has it.
    on_activate: Option<u16>,
    /// The cell each placed reference is authored in.
    ref_cells: HashMap<GlobalFormId, GlobalFormId>,
    /// The references authored in each cell, by form ID.
    cell_refs: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// References in the loaded cells whose script has a `GameMode`
    /// block, in the order they get their turn (see [`schedule`]).
    active_refs: Vec<GlobalFormId>,
    /// The worldspace of each exterior cell.
    cell_worlds: HashMap<GlobalFormId, GlobalFormId>,
    /// Requests for the presentation layers, until they are taken.
    events: Vec<events::Event>,
    dropped_events: u64,
    /// Form lists scripts have read or added to.
    form_lists: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// State of the random number generator (never zero).
    rng: u64,
    /// Actors scripts have asked about or changed.
    actors: HashMap<GlobalFormId, actors::ActorState>,
    /// Inventories of the holders scripts have asked about or changed.
    inventories: HashMap<GlobalFormId, HashMap<GlobalFormId, i32>>,
    frames: Vec<Frame>,
    /// Quests in the order their scripts get their turn each frame.
    quest_order: Vec<GlobalFormId>,
    /// The `GameMode` block type, if the executable's table has it.
    game_mode: Option<u16>,
    /// Length of the current frame in seconds.
    frame_seconds: f32,
    /// Commands called without an implementation, with how often.
    pub missing: BTreeMap<u16, u64>,
    /// Condition functions (by function index) evaluated without an
    /// implementation, with how often.
    pub missing_conditions: BTreeMap<u32, u64>,
    /// Errors that stopped a script, with how often.
    pub halts: BTreeMap<RunError, u64>,
}

impl<'a> Game<'a> {
    /// The game at its start, from the load order's winning records.
    pub fn new(lo: &'a LoadOrder, tables: &'a ExeTables) -> fnv_esm::Result<Self> {
        let mut registry = Registry::new();
        let mut conditions = HashMap::new();
        commands::register(&mut registry, &mut conditions, tables);
        let mut game = Game {
            lo,
            tables,
            commands: Rc::new(registry),
            conditions,
            globals: HashMap::new(),
            settings: HashMap::new(),
            reputations: HashMap::new(),
            quests: HashMap::new(),
            refs: HashMap::new(),
            ref_locals: HashMap::new(),
            ref_events: HashMap::new(),
            event_blocks: script_events::event_blocks(tables),
            selected_blocks: Vec::new(),
            player_xp: 0,
            player_notes: Vec::new(),
            active_quest: None,
            faction_relations: HashMap::new(),
            dead_counts: HashMap::new(),
            essential_bases: HashMap::new(),
            ref_scripts: HashMap::new(),
            activating: Default::default(),
            on_activate: fnv_script::program::block_type(tables, "OnActivate"),
            ref_cells: HashMap::new(),
            cell_refs: HashMap::new(),
            active_refs: Vec::new(),
            cell_worlds: HashMap::new(),
            events: Vec::new(),
            dropped_events: 0,
            form_lists: HashMap::new(),
            rng: 0x9E37_79B9_7F4A_7C15,
            actors: HashMap::new(),
            inventories: HashMap::new(),
            frames: Vec::new(),
            quest_order: Vec::new(),
            game_mode: fnv_script::program::block_type(tables, "GameMode"),
            frame_seconds: 0.0,
            missing: BTreeMap::new(),
            missing_conditions: BTreeMap::new(),
            halts: BTreeMap::new(),
        };
        let (mut load_number, mut quest_scripts) = (HashMap::new(), 0u32);
        // In load order, so a later plugin's version replaces an earlier one.
        for owner in lo.plugins() {
            let plugin = owner.global_index();
            owner.plugin.for_each_record(|stack, r| {
                match r.record_type() {
                    RecordType::Refr | RecordType::Achr | RecordType::Acre => {
                        let cell = stack.iter().rev().find_map(|g| match g {
                            GroupKind::CellChildren(c) => Some(owner.resolve(*c)),
                            _ => None,
                        });
                        if let Some(cell) = cell {
                            game.ref_cells.insert(owner.resolve(r.form_id), cell);
                        }
                    }
                    RecordType::Cell => {
                        let world = stack.iter().rev().find_map(|g| match g {
                            GroupKind::WorldChildren(w) => Some(owner.resolve(*w)),
                            _ => None,
                        });
                        if let Some(world) = world {
                            game.cell_worlds.insert(owner.resolve(r.form_id), world);
                        }
                    }
                    RecordType::Glob => {
                        let g = Global::parse(r, owner)?;
                        game.globals.insert(owner.resolve(r.form_id), g.value);
                    }
                    RecordType::Scpt => {
                        // Quest scripts are numbered as they load, for
                        // their starting countdown.
                        let subs = r.subrecords()?;
                        let header = subs
                            .iter()
                            .find(|s| &s.sig.0 == b"SCHR")
                            .and_then(|s| ScriptHeader::parse(&s.data).ok());
                        if header.is_some_and(|h| h.script_type == ScriptType::Quest) {
                            load_number.insert(owner.resolve(r.form_id), quest_scripts);
                            quest_scripts += 1;
                        }
                    }
                    RecordType::Gmst => {
                        let g = GameSetting::parse(r, owner)?;
                        if let Some(v) = g.as_f32() {
                            game.settings.insert(g.editor_id.to_ascii_lowercase(), v);
                        }
                    }
                    RecordType::Repu => {
                        let rep = Reputation::parse(r, owner)?;
                        game.reputations.insert(
                            owner.resolve(r.form_id),
                            reputation::ReputationState::new(rep.max),
                        );
                    }
                    RecordType::Qust => {
                        let def = Quest::parse(r, owner)?;
                        let state = QuestState {
                            plugin,
                            running: def.flags & QUEST_START_ENABLED != 0,
                            completed: false,
                            failed: false,
                            stage: 0,
                            delay: def.delay,
                            progress: def
                                .stages
                                .iter()
                                .map(|s| (false, vec![false; s.entries.len()]))
                                .collect(),
                            objectives: vec![ObjectiveState::Dormant; def.objectives.len()],
                            script: None,
                            countdown: 0.0,
                            seconds_passed: 0.0,
                            locals: Locals::default(),
                            def,
                        };
                        game.quests.insert(owner.resolve(r.form_id), state);
                    }
                    _ => {}
                }
                Ok(())
            })?;
        }
        // Quest scripts, once every plugin's overrides are known.
        let scripted: Vec<(GlobalFormId, GlobalFormId)> = game
            .quests
            .iter()
            .filter_map(|(id, q)| Some((*id, q.def.script?)))
            .collect();
        for (quest, script_id) in scripted {
            let Some((owner, rec)) = lo.get(script_id)? else {
                continue;
            };
            let Some(script) = EmbeddedScript::all_in(&rec.subrecords()?)?
                .into_iter()
                .next()
            else {
                continue;
            };
            // A script that does not decode stays off, as in the original.
            let Ok(program) = Program::compile(tables, &script) else {
                continue;
            };
            let default_delay = game.default_quest_delay();
            if let Some(q) = game.quests.get_mut(&quest) {
                q.countdown = match load_number.get(&script_id) {
                    Some(n) if default_delay > 0.0 => {
                        schedule::initial_countdown(*n, default_delay)
                    }
                    _ => 0.0,
                };
                q.locals = Locals::for_script(&script);
                q.script = Some(Rc::new(QuestScript {
                    script,
                    program,
                    plugin: owner.global_index(),
                }));
            }
        }
        for (reference, cell) in &game.ref_cells {
            game.cell_refs.entry(*cell).or_default().push(*reference);
        }
        for refs in game.cell_refs.values_mut() {
            refs.sort_unstable();
        }
        game.quest_order = game.quests.keys().copied().collect();
        game.quest_order.sort_unstable();
        Ok(game)
    }

    pub fn quest(&self, id: GlobalFormId) -> Option<&QuestState> {
        self.quests.get(&id)
    }

    pub fn quest_count(&self) -> usize {
        self.quests.len()
    }

    pub fn global_value(&self, id: GlobalFormId) -> Option<f32> {
        self.globals.get(&id).copied()
    }

    pub fn set_global_value(&mut self, id: GlobalFormId, value: f32) -> bool {
        self.globals.get_mut(&id).map(|g| *g = value).is_some()
    }

    /// Start the random number sequence over from `seed`.
    pub fn seed_random(&mut self, seed: u64) {
        // The generator needs a non-zero state.
        self.rng = seed | 1;
    }

    /// A random whole number from 0 to `below - 1` (0 if `below` is 0).
    /// The original draws from a Mersenne Twister; the sequence here is
    /// different (xorshift64*), the range is the same.
    pub fn random_below(&mut self, below: u32) -> u32 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let bits = (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32;
        // Multiply-shift keeps the result unbiased enough for game rolls
        // without a division.
        ((bits as u64 * below as u64) >> 32) as u32
    }

    /// A numeric game setting from the load order (`name` in lower
    /// case). Settings only the executable defines are not known here.
    pub fn setting_f32(&self, name: &str) -> Option<f32> {
        self.settings.get(name).copied()
    }

    /// Number of commands with an implementation.
    pub fn command_count(&self) -> usize {
        self.commands.len()
    }

    fn resolve(&self, plugin: u8, local: FormId) -> GlobalFormId {
        match self.lo.plugin(plugin) {
            Some(p) => p.resolve(local),
            None => GlobalFormId(local.0),
        }
    }

    /// The plugin whose script is running (0 outside any script).
    fn scope(&self) -> u8 {
        self.frames.last().map_or(0, |f| f.plugin)
    }

    pub fn start_quest(&mut self, id: GlobalFormId) -> bool {
        self.quests.get_mut(&id).map(|q| q.running = true).is_some()
    }

    pub fn stop_quest(&mut self, id: GlobalFormId) -> bool {
        self.quests
            .get_mut(&id)
            .map(|q| q.running = false)
            .is_some()
    }

    /// `ResetQuest`: the quest as it was at the start of the game: no
    /// stage done, every objective dormant, fresh script variables (for a
    /// quest whose script has them), not completed or failed, and running
    /// only if it starts enabled. False if there is no such quest. (The
    /// original also forgets which of its dialogue lines were said once;
    /// dialogue is not built yet.)
    pub fn reset_quest(&mut self, id: GlobalFormId) -> bool {
        let Some(q) = self.quests.get_mut(&id) else {
            return false;
        };
        for (done, logged) in &mut q.progress {
            *done = false;
            logged.iter_mut().for_each(|l| *l = false);
        }
        q.stage = 0;
        q.objectives.fill(ObjectiveState::Dormant);
        if let Some(script) = &q.script {
            q.locals = Locals::for_script(&script.script);
        }
        q.completed = false;
        q.failed = false;
        q.running = q.def.flags & QUEST_START_ENABLED != 0;
        true
    }

    /// `ForceActiveQuest`: the quest the Pip-Boy shows as active.
    pub fn force_active_quest(&mut self, id: GlobalFormId) {
        self.active_quest = Some(id);
    }

    /// The quest the Pip-Boy shows as active, if a script chose one.
    pub fn active_quest(&self) -> Option<GlobalFormId> {
        self.active_quest
    }

    /// `CompleteQuest`: false if there is no such quest.
    pub fn complete_quest(&mut self, id: GlobalFormId) -> bool {
        self.quests
            .get_mut(&id)
            .map(|q| q.completed = true)
            .is_some()
    }

    /// `SetQuestDelay`: false if there is no such quest.
    pub fn set_quest_delay(&mut self, id: GlobalFormId, seconds: f32) -> bool {
        self.quests
            .get_mut(&id)
            .map(|q| q.delay = Some(seconds))
            .is_some()
    }

    /// `SetObjectiveDisplayed`: false if the quest or objective does not
    /// exist.
    pub fn set_objective_displayed(&mut self, id: GlobalFormId, index: i32, on: bool) -> bool {
        self.quests
            .get_mut(&id)
            .is_some_and(|q| q.set_objective(index, ObjectiveChange::Display(on)))
    }

    /// `SetObjectiveCompleted`: false if the quest or objective does not
    /// exist.
    pub fn set_objective_completed(&mut self, id: GlobalFormId, index: i32, on: bool) -> bool {
        self.quests
            .get_mut(&id)
            .is_some_and(|q| q.set_objective(index, ObjectiveChange::Complete(on)))
    }

    /// `CompleteAllObjectives`: every objective becomes completed, staying
    /// displayed if it was. Works on completed quests too.
    pub fn complete_all_objectives(&mut self, id: GlobalFormId) -> bool {
        let Some(q) = self.quests.get_mut(&id) else {
            return false;
        };
        for o in &mut q.objectives {
            *o = if o.displayed() {
                ObjectiveState::CompletedDisplayed
            } else {
                ObjectiveState::Completed
            };
        }
        true
    }

    /// Set a quest stage (see the module notes). False if the quest or the
    /// stage does not exist.
    pub fn set_stage(&mut self, id: GlobalFormId, stage: u8) -> bool {
        let Some(q) = self.quests.get_mut(&id) else {
            return false;
        };
        let Some(si) = q.position(stage) else {
            return false;
        };
        if !q.completed || q.repeats() {
            q.running = true;
        }
        q.stage = q.stage.max(stage);
        q.progress[si].0 = true;
        let plugin = q.plugin;
        for ei in 0..q.def.stages[si].entries.len() {
            // Looked up again each time: a result script may have changed
            // any quest, this one included.
            let Some(q) = self.quests.get(&id) else { break };
            if q.progress[si].1[ei] && !q.repeats() {
                continue;
            }
            let entry = &q.def.stages[si].entries[ei];
            let (flags, conditions) = (entry.flags, entry.conditions.clone());
            let result = entry.result.clone().filter(|s| !s.bytecode.is_empty());
            // Log entry conditions are checked on the player.
            if !self.conditions_hold(plugin, Some(PLAYER_REF), &conditions) {
                continue;
            }
            if let Some(q) = self.quests.get_mut(&id) {
                q.progress[si].1[ei] = true;
                if flags & ENTRY_COMPLETES != 0 {
                    q.completed = true;
                }
                if flags & ENTRY_FAILS != 0 {
                    q.fail();
                }
            }
            if let Some(script) = result {
                // An error stops that result script only.
                let _ = self.run_result(plugin, &script);
            }
        }
        true
    }

    /// Whether a condition list holds: "or"-joined neighbours form groups,
    /// and every group must hold. An empty list holds.
    ///
    /// Each condition runs on `subject` or on the reference it names;
    /// conditions on a target, combat target or linked reference run on
    /// nothing yet (reference functions then answer 0).
    pub fn conditions_hold(
        &mut self,
        plugin: u8,
        subject: Option<GlobalFormId>,
        conditions: &[Condition],
    ) -> bool {
        let (mut all, mut group, mut open) = (true, false, false);
        for c in conditions {
            group |= self.condition(plugin, subject, c);
            open = c.or_next;
            if !open {
                all &= group;
                group = false;
            }
        }
        if open {
            all &= group;
        }
        all
    }

    fn condition(&mut self, plugin: u8, subject: Option<GlobalFormId>, c: &Condition) -> bool {
        let on = Subject {
            plugin,
            reference: match c.run_on {
                RUN_ON_SUBJECT => subject,
                RUN_ON_REFERENCE => c.reference,
                _ => None,
            },
        };
        let result = match self.conditions.get(&c.function).copied() {
            Some(f) => f(self, on, c.params),
            None => {
                *self.missing_conditions.entry(c.function).or_default() += 1;
                0.0
            }
        };
        let operand = match c.operand {
            Operand::Value(v) => v,
            Operand::Global(g) => g.and_then(|g| self.global_value(g)).unwrap_or(0.0),
        };
        c.compare(result as f32, operand)
    }

    /// Run a script with `frame` as its variables, through the VM.
    fn run_frame(
        &mut self,
        frame: Frame,
        script: &EmbeddedScript,
        run: &dyn Fn(&mut Machine<'_, Dispatcher<'_, Game<'a>>>) -> Outcome,
    ) -> Outcome {
        if self.frames.len() >= MAX_SCRIPT_DEPTH {
            return Outcome::Halted {
                line: 0,
                error: RunError::Unsupported("scripts nested this deep"),
            };
        }
        self.frames.push(frame);
        let registry = self.commands.clone();
        // Nested runs count into the (emptied) map on `self`; merged below.
        let mut missing = std::mem::take(&mut self.missing);
        let outcome = {
            let mut host = Dispatcher {
                world: self,
                registry: &registry,
                missing: &mut missing,
            };
            run(&mut Machine {
                script,
                host: &mut host,
                // The frame knows what the script runs on.
                this: None,
            })
        };
        for (opcode, n) in std::mem::take(&mut self.missing) {
            *missing.entry(opcode).or_default() += n;
        }
        self.missing = missing;
        self.frames.pop();
        if let Outcome::Halted { error, .. } = &outcome {
            *self.halts.entry(error.clone()).or_default() += 1;
        }
        outcome
    }

    /// Run a result script (quest stage, dialogue) from `plugin` on the
    /// player, with its own variables.
    pub fn run_result(&mut self, plugin: u8, script: &EmbeddedScript) -> Outcome {
        let program = match Program::compile(self.tables, script) {
            Ok(p) => p,
            Err(_) => {
                return Outcome::Halted {
                    line: 0,
                    error: RunError::Unsupported("bytecode that does not decode"),
                }
            }
        };
        let frame = Frame {
            plugin,
            vars: Vars::Own(Locals::for_script(script)),
            this: Some(PLAYER_REF),
        };
        self.run_frame(frame, script, &|m| program.run_result(m))
    }

    /// Run a quest script's blocks of type `kind` (see
    /// [`fnv_script::program::block_type`]). `None` if the quest has no
    /// script.
    pub fn run_quest_blocks(&mut self, id: GlobalFormId, kind: u16) -> Option<Outcome> {
        let qs = self.quests.get(&id)?.script.clone()?;
        let frame = Frame {
            plugin: qs.plugin,
            vars: Vars::Quest(id),
            this: None,
        };
        Some(self.run_frame(frame, &qs.script, &|m| {
            qs.program.run_blocks(kind, m, &mut |_| true)
        }))
    }

    /// The script variables of a quest or of a placed reference (those of
    /// its base object's script). `None` if `owner` is neither or has no
    /// script.
    pub fn script_locals(&mut self, owner: GlobalFormId) -> Option<&mut Locals> {
        if self.quests.contains_key(&owner) {
            return self.quests.get_mut(&owner).map(|q| &mut q.locals);
        }
        if !self.ref_locals.contains_key(&owner) {
            let locals = self
                .reference_script(owner)
                .as_ref()
                .map(Locals::for_script);
            self.ref_locals.insert(owner, locals);
        }
        self.ref_locals.get_mut(&owner)?.as_mut()
    }

    /// The script of a placed reference's base object.
    fn reference_script(&mut self, id: GlobalFormId) -> Option<EmbeddedScript> {
        self.reference_script_from(id).map(|(script, _)| script)
    }

    /// The script of a placed reference's base object and the plugin the
    /// script record came from.
    fn reference_script_from(&mut self, id: GlobalFormId) -> Option<(EmbeddedScript, u8)> {
        let base = self.reference(id)?.base?;
        let (owner, rec) = self.lo.get(base).ok()??;
        let subs = rec.subrecords().ok()?;
        let scri = subs.iter().find(|s| &s.sig.0 == b"SCRI")?;
        let local = u32::from_le_bytes(scri.data.get(..4)?.try_into().ok()?);
        let (script_owner, script) = self.lo.get(owner.resolve(FormId(local))).ok()??;
        let script = EmbeddedScript::all_in(&script.subrecords().ok()?)
            .ok()?
            .into_iter()
            .next()?;
        Some((script, script_owner.global_index()))
    }

    /// A placed reference's script, decoded on first use.
    fn reference_program(&mut self, id: GlobalFormId) -> Option<Rc<QuestScript>> {
        if let Some(known) = self.ref_scripts.get(&id) {
            return known.clone();
        }
        let decoded = self.reference_script_from(id).and_then(|(script, plugin)| {
            let program = Program::compile(self.tables, &script).ok()?;
            Some(Rc::new(QuestScript {
                script,
                program,
                plugin,
            }))
        });
        self.ref_scripts.insert(id, decoded.clone());
        decoded
    }

    /// One run of a placed reference's script: its `GameMode` blocks and
    /// the blocks of the events waiting for it, which are then cleared.
    /// `None` if it has no script or no block to run now.
    pub fn run_reference_script(&mut self, id: GlobalFormId) -> Option<Outcome> {
        let rs = self.reference_program(id)?;
        self.script_locals(id)?;
        let mut selected = std::mem::take(&mut self.selected_blocks);
        let outcome = if self.select_blocks(id, &rs, &mut selected) {
            let frame = Frame {
                plugin: rs.plugin,
                vars: Vars::Reference(id),
                this: Some(id),
            };
            Some(self.run_frame(frame, &rs.script, &|m| {
                rs.program.run_selected(&selected, m)
            }))
        } else {
            None
        };
        self.selected_blocks = selected;
        if let Some(pending) = self.ref_events.get_mut(&id) {
            pending.clear();
        }
        outcome
    }

    /// Run the blocks of type `kind` of a placed reference's script, on
    /// that reference. `None` if it has no script.
    pub fn run_reference_blocks(&mut self, id: GlobalFormId, kind: u16) -> Option<Outcome> {
        let rs = self.reference_program(id)?;
        // Its variables exist from the first run on.
        self.script_locals(id)?;
        let frame = Frame {
            plugin: rs.plugin,
            vars: Vars::Reference(id),
            this: Some(id),
        };
        Some(self.run_frame(frame, &rs.script, &|m| {
            rs.program.run_blocks(kind, m, &mut |_| true)
        }))
    }

    /// The placed reference a command is called on: the explicit one
    /// (`Ref.Command`) or the script's own.
    fn target(&mut self, on: Option<ScriptRef>) -> Option<GlobalFormId> {
        match on {
            None => self.frames.last()?.this,
            Some(ScriptRef::Form(f)) => Some(self.resolve(self.scope(), f)),
            Some(ScriptRef::Local(l)) => Some(GlobalFormId(self.local(l)? as u32)),
        }
    }

    /// The form a command argument names.
    fn arg_form(&mut self, script: &EmbeddedScript, arg: Option<&Arg>) -> Option<GlobalFormId> {
        let Arg::Form(index) = arg? else { return None };
        match script.refs.get((*index as usize).checked_sub(1)?)? {
            ScriptRef::Form(f) => Some(self.resolve(self.scope(), *f)),
            // A `ref` variable holds a form ID of the running game.
            ScriptRef::Local(l) => Some(GlobalFormId(self.local(*l)? as u32)),
        }
    }

    /// The number a command argument gives.
    fn arg_number(&mut self, script: &EmbeddedScript, arg: Option<&Arg>) -> Option<f64> {
        let form = |index: u16| match script.refs.get((index as usize).checked_sub(1)?)? {
            ScriptRef::Form(f) => Some(*f),
            ScriptRef::Local(_) => None,
        };
        match arg? {
            Arg::Value(Value::Int(i)) => Some(*i as f64),
            Arg::Value(Value::Float(f)) => Some(*f),
            Arg::Value(Value::Local { index, .. }) => self.local(*index as u32),
            Arg::Value(Value::Global(i)) => Variables::global(self, form(*i)?),
            Arg::Value(Value::RefLocal {
                reference, index, ..
            }) => self.variable(form(*reference)?, *index),
            Arg::Code(c) => Some(*c as f64),
            Arg::Byte(b) => Some(*b as f64),
            _ => None,
        }
    }
}

impl Variables for Game<'_> {
    fn local(&mut self, index: u32) -> Option<f64> {
        match &self.frames.last()?.vars {
            Vars::Quest(q) => self.quests.get(q)?.locals.get(index),
            Vars::Own(l) => l.get(index),
            Vars::Reference(r) => self.ref_locals.get(r)?.as_ref()?.get(index),
        }
    }

    fn set_local(&mut self, index: u32, value: f64) -> bool {
        match self.frames.last_mut().map(|f| &mut f.vars) {
            Some(Vars::Quest(q)) => self
                .quests
                .get_mut(q)
                .is_some_and(|q| q.locals.set(index, value)),
            Some(Vars::Own(l)) => l.set(index, value),
            Some(Vars::Reference(r)) => {
                let r = *r;
                self.ref_locals
                    .get_mut(&r)
                    .and_then(Option::as_mut)
                    .is_some_and(|l| l.set(index, value))
            }
            None => false,
        }
    }

    fn global(&mut self, global: FormId) -> Option<f64> {
        let id = self.resolve(self.scope(), global);
        self.globals.get(&id).map(|v| *v as f64)
    }

    fn set_global(&mut self, global: FormId, value: f32) -> bool {
        let id = self.resolve(self.scope(), global);
        self.set_global_value(id, value)
    }

    fn variable(&mut self, owner: FormId, index: u16) -> Option<f64> {
        let id = self.resolve(self.scope(), owner);
        self.script_locals(id)?.get(index as u32)
    }

    fn set_variable(&mut self, owner: FormId, index: u16, value: f64) -> bool {
        let id = self.resolve(self.scope(), owner);
        self.script_locals(id)
            .is_some_and(|l| l.set(index as u32, value))
    }

    fn form_value(&mut self, form: FormId) -> f64 {
        self.resolve(self.scope(), form).0 as f64
    }
}

#[cfg(test)]
mod tests;
