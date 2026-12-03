//! Script events: what makes a script's `OnDeath`, `OnLoad`, `OnHit`…
//! blocks run.
//!
//! Each reference with a script keeps a short list of things that
//! happened to it since its script last ran: an *event* (one bit per
//! kind, the same bits the original uses, so saved games can carry them
//! later) and, for most kinds, the form it was about (who killed it,
//! what was added to it…).
//!
//! * When something happens, the bit is set twice: under the form it is
//!   about, and under "anything".
//! * When the script next runs, a block for that kind runs if its bit is
//!   set under the form the block names (`begin OnDeath player`), or
//!   under "anything" if the block names none. Some kinds never look at
//!   a form (`OnLoad`, `OnOpen`, `OnReset`…).
//! * After the script has run, all its bits are cleared: an event block
//!   runs once per event, however many frames pass.
//!
//! A reference outside the loaded cells keeps its bits until its script
//! runs again. `OnActivate` is not one of these: activation runs its
//! block at once (see [`crate::activation`]).
//!
//! The game sends `Death` ([`crate::actors`]) and `Load`
//! ([`crate::schedule`]) so far; the other kinds are here for the
//! systems that will send them (combat, inventory, packages, triggers).

use crate::Game;
use fnv_esm::script::ScriptRef;
use fnv_esm::GlobalFormId;
use fnv_script::{Arg, ExeTables};

/// Something that happened to a scripted reference. The discriminant is
/// the original's event bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ScriptEvent {
    Add = 0x1,
    Equip = 0x2,
    Drop = 0x4,
    Unequip = 0x8,
    Death = 0x10,
    Murder = 0x20,
    CombatEnd = 0x40,
    Hit = 0x80,
    HitWith = 0x100,
    PackageStart = 0x200,
    PackageEnd = 0x400,
    PackageChange = 0x800,
    Load = 0x1000,
    MagicEffectHit = 0x2000,
    Sell = 0x4000,
    StartCombat = 0x8000,
    Open = 0x1_0000,
    Close = 0x2_0000,
    SayToDone = 0x4_0000,
    Grab = 0x8_0000,
    Release = 0x10_0000,
    DestructionStageChange = 0x20_0000,
    Fire = 0x40_0000,
    Trigger = 0x1000_0000,
    TriggerEnter = 0x2000_0000,
    TriggerLeave = 0x4000_0000,
    Reset = 0x8000_0000,
}

/// Block names, their event, and whether the block may name a form.
const BLOCKS: [(&str, ScriptEvent, bool); 27] = [
    ("OnAdd", ScriptEvent::Add, true),
    ("OnEquip", ScriptEvent::Equip, true),
    ("OnDrop", ScriptEvent::Drop, true),
    ("OnUnequip", ScriptEvent::Unequip, true),
    ("OnDeath", ScriptEvent::Death, true),
    ("OnMurder", ScriptEvent::Murder, true),
    ("OnCombatEnd", ScriptEvent::CombatEnd, false),
    ("OnHit", ScriptEvent::Hit, true),
    ("OnHitWith", ScriptEvent::HitWith, true),
    ("OnPackageStart", ScriptEvent::PackageStart, true),
    ("OnPackageDone", ScriptEvent::PackageEnd, true),
    ("OnPackageChange", ScriptEvent::PackageChange, true),
    ("OnLoad", ScriptEvent::Load, false),
    ("OnMagicEffectHit", ScriptEvent::MagicEffectHit, true),
    ("OnSell", ScriptEvent::Sell, true),
    ("OnStartCombat", ScriptEvent::StartCombat, true),
    ("OnOpen", ScriptEvent::Open, false),
    ("OnClose", ScriptEvent::Close, false),
    ("SayToDone", ScriptEvent::SayToDone, true),
    ("OnGrab", ScriptEvent::Grab, false),
    ("OnRelease", ScriptEvent::Release, false),
    (
        "OnDestructionStageChange",
        ScriptEvent::DestructionStageChange,
        false,
    ),
    ("OnFire", ScriptEvent::Fire, false),
    ("OnTrigger", ScriptEvent::Trigger, true),
    ("OnTriggerEnter", ScriptEvent::TriggerEnter, true),
    ("OnTriggerLeave", ScriptEvent::TriggerLeave, true),
    ("OnReset", ScriptEvent::Reset, false),
];

/// A block type that runs on an event.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EventBlock {
    /// Block type number in the executable's table.
    pub kind: u16,
    pub bit: u32,
    pub names_form: bool,
}

/// The event block types this executable has.
pub(crate) fn event_blocks(tables: &ExeTables) -> Vec<EventBlock> {
    BLOCKS
        .iter()
        .filter_map(|(name, event, names_form)| {
            Some(EventBlock {
                kind: fnv_script::program::block_type(tables, name)?,
                bit: *event as u32,
                names_form: *names_form,
            })
        })
        .collect()
}

/// What happened to one reference since its script last ran: bits by the
/// form they are about (`None` is "anything").
pub(crate) type Pending = Vec<(Option<GlobalFormId>, u32)>;

impl Game<'_> {
    /// Record that `event` happened to `reference`, about `about` (who
    /// did it, or what it involved). Its script's block for the event
    /// runs with the script's next run. Nothing is kept for a reference
    /// without a script.
    pub fn signal(
        &mut self,
        reference: GlobalFormId,
        event: ScriptEvent,
        about: Option<GlobalFormId>,
    ) {
        if self.reference_program(reference).is_none() {
            return;
        }
        let pending = self.ref_events.entry(reference).or_default();
        let mut set = |key: Option<GlobalFormId>| match pending.iter_mut().find(|(k, _)| *k == key)
        {
            Some(entry) => entry.1 |= event as u32,
            None => pending.push((key, event as u32)),
        };
        set(None);
        if about.is_some() {
            set(about);
        }
    }

    /// Whether `event` is waiting for `reference`'s script, about `about`
    /// (`None`: about anything).
    pub fn event_pending(
        &self,
        reference: GlobalFormId,
        event: ScriptEvent,
        about: Option<GlobalFormId>,
    ) -> bool {
        self.ref_events.get(&reference).is_some_and(|pending| {
            pending
                .iter()
                .any(|(key, bits)| *key == about && bits & event as u32 != 0)
        })
    }

    /// Pick the blocks of `reference`'s script that run now into
    /// `selected`: its `GameMode` blocks, and the event blocks whose
    /// event is waiting. Returns whether any block was picked.
    pub(crate) fn select_blocks(
        &mut self,
        reference: GlobalFormId,
        script: &crate::QuestScript,
        selected: &mut Vec<bool>,
    ) -> bool {
        selected.clear();
        let waiting = self
            .ref_events
            .get(&reference)
            .is_some_and(|p| !p.is_empty());
        for block in &script.program.blocks {
            let on = if Some(block.kind) == self.game_mode {
                true
            } else if !waiting {
                false
            } else {
                match self
                    .event_blocks
                    .iter()
                    .find(|e| e.kind == block.kind)
                    .copied()
                {
                    Some(event) => {
                        let about = if event.names_form {
                            self.block_form(reference, script, block.args.first())
                        } else {
                            None
                        };
                        self.ref_events.get(&reference).is_some_and(|pending| {
                            pending
                                .iter()
                                .any(|(key, bits)| *key == about && bits & event.bit != 0)
                        })
                    }
                    None => false,
                }
            };
            selected.push(on);
        }
        selected.contains(&true)
    }

    /// The form a block names, if it names one.
    fn block_form(
        &mut self,
        reference: GlobalFormId,
        script: &crate::QuestScript,
        arg: Option<&Arg>,
    ) -> Option<GlobalFormId> {
        let Arg::Form(index) = arg? else { return None };
        match script.script.refs.get((*index as usize).checked_sub(1)?)? {
            ScriptRef::Form(f) => Some(self.resolve(script.plugin, *f)),
            // A `ref` variable of the script holds a form ID of the game.
            ScriptRef::Local(l) => {
                let value = self.ref_locals.get(&reference)?.as_ref()?.get(*l)?;
                (value != 0.0).then_some(GlobalFormId(value as u32))
            }
        }
    }
}
