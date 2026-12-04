//! The vanilla script commands implemented so far, and their
//! condition-function forms.
//!
//! Commands are registered by name: the opcode comes from the executable's
//! command table, so nothing here hard-codes a number. A name the table
//! does not have is skipped. A command's condition function has the index
//! `opcode - 0x1000` and takes the reference it is asked about and its
//! parameters raw (forms local to the plugin the condition came from)
//! instead of decoded arguments.
//!
//! | Command | Does |
//! |---|---|
//! | `GetStage quest` | highest stage set so far |
//! | `GetStageDone quest stage` | 1 if that stage has been set |
//! | `SetStage quest stage` | sets the stage (rules in the crate notes) |
//! | `GetQuestRunning quest` | 1 while the quest is running |
//! | `GetQuestCompleted quest` | 1 once the quest is completed |
//! | `StartQuest quest` / `StopQuest quest` | starts / stops the quest |
//! | `CompleteQuest quest` | completes the quest |
//! | `SetQuestDelay quest seconds` | time between runs of the quest script |
//! | `GetGlobalValue global` | the global's value |
//! | `SetObjectiveDisplayed quest objective flag` | shows / hides an objective |
//! | `SetObjectiveCompleted quest objective flag` | completes / resets an objective |
//! | `GetObjectiveDisplayed`, `GetObjectiveCompleted` | 1 if so; 0 for a missing objective |
//! | `CompleteAllObjectives quest` | completes every objective |
//! | `GetQuestVariable quest variable` | condition only: a quest script variable |
//! | `GetScriptVariable ref variable` | condition only: a reference's script variable |
//! | `IsWin32`, `IsXBox`, `IsPS3` | 1, 0, 0 |
//! | `ref.Enable` / `ref.Disable` | enables / disables a reference |
//! | `ref.GetDisabled` | 1 if disabled |
//! | `ref.SetDestroyed flag` / `ref.GetDestroyed` | the destroyed flag |
//! | `ref.Lock [level]` / `ref.UnLock` | locks / unlocks |
//! | `ref.GetLocked` / `ref.GetLockLevel` | 1 if locked / the lock's level |
//! | `AddReputation rep type size` / `RemoveReputation …` | bumps fame (1) or infamy (0) |
//! | `AddReputationExact rep type amount` / `RemoveReputationExact …` | the same by an amount |
//! | `ref.AddItem item count` / `ref.RemoveItem item count` | changes an inventory |
//! | `ref.GetItemCount item` | how many the reference holds |
//! | `ref.AddToFaction faction rank` / `ref.RemoveFromFaction faction` | changes membership |
//! | `ref.GetInFaction faction` / `ref.GetFactionRank faction` | 1 for a member / the rank or -1 |
//! | `ref.GetDistance target` | distance, or the largest float across spaces |
//! | `ref.GetInSameCell ref`, `ref.GetInWorldspace world`, `ref.GetInCell cell` | see [`crate::location`] |
//! | `ref.GetPos axis`, `ref.SetPos axis value`, `ref.GetAngle axis` | position and rotation (degrees) |
//! | `ref.MoveToMarker target [x y z]` (written `MoveTo` in scripts) | moves the reference to another |
//! | `GetRandomPercent` | a whole number from 0 to 99 |
//! | `ref.GetSelf` / `ref.GetLinkedRef` | the reference itself / the one it is linked to (0 for none) |
//! | `AddFormToFormList list form` | adds to a form list (no duplicates) |
//! | `ref.IsInList list` | 1 if the reference's base object is in the list |
//! | `ShowMessage`, `PlaySound`, `ApplyImageSpaceModifier`, `RemoveImageSpaceModifier` | recorded as [`crate::events`] |
//! | `GetSecondsPassed` | time since the script last ran (see [`crate::schedule`]) |
//! | `ref.AddPerk perk [alternate]` / `ref.HasPerk perk [alternate]` | perk ranks |
//! | `ref.GetIsID object` | 1 if the reference places that object (a levelled actor: its list) |
//! | `ref.GetIsReference ref` | 1 if the reference is that one |
//! | `ref.SetAngle axis degrees` | sets the rotation around one axis |
//! | `ref.SetRestrained flag` / `ref.SetUnconscious flag` | see [`crate::actors`]; conditions `GetRestrained`, `GetUnconscious` |
//! | `AddNote note` / `GetHasNote note` | the player's notes |
//! | `ResetQuest quest` / `ForceActiveQuest quest` | see [`Game::reset_quest`] / the Pip-Boy's active quest |
//! | `ref.SetGhost flag`, `SetAlly a b [f f]`, `SetEnemy a b [n n]` | see [`crate::actors`] |
//! | `ref.DamageActorValue value amount` / `ref.RestoreActorValue value amount` | see [`crate::actor_values`] |
//! | `ref.GetBaseActorValue value`, `ref.GetHealthPercentage` | the value before damage; health now over base |
//! | `RewardKarma amount` | see [`Game::reward_karma`] |
//! | `ref.GetOpenState` / `ref.SetOpenState flag` | open (1) or closed (3); see [`crate::references`] |
//! | `SetEssential base flag` | the essential flag of an actor base (flag > 0 sets it) |
//!
//! The faction and perk commands follow [`crate::actors`]. The inventory commands follow [`crate::inventory`], the reputation
//! commands [`crate::reputation`] and the reference commands
//! [`crate::references`]. As condition functions, the `Get…` ones among the
//! reference and inventory commands answer for the reference the
//! condition runs on.

use crate::events::Event;
use crate::inventory::Items;
use crate::location::Axis;
use crate::reputation::Standing;
use crate::{ConditionFn, Game, Subject};
use fnv_esm::{FormId, GlobalFormId};
use fnv_script::registry::{Executor, Registry};
use fnv_script::vm::CallSite;
use fnv_script::{Arg, ExeTables};
use std::collections::HashMap;

/// Name of the provider these commands are registered under.
pub const PROVIDER: &str = "vanilla";

type Command<'a> = (&'static str, Executor<Game<'a>>, Option<ConditionFn>);

/// Every implemented command: name, executor and condition function.
fn table<'a>() -> [Command<'a>; 95] {
    [
        ("AddReputation", add_reputation, None),
        ("RemoveReputation", remove_reputation, None),
        ("AddReputationExact", add_reputation_exact, None),
        ("RemoveReputationExact", remove_reputation_exact, None),
        ("ShowMessage", show_message, None),
        ("PlaySound", play_sound, None),
        ("ApplyImageSpaceModifier", apply_image_space_modifier, None),
        (
            "RemoveImageSpaceModifier",
            remove_image_space_modifier,
            None,
        ),
        ("GetSecondsPassed", get_seconds_passed, None),
        (
            "GetRandomPercent",
            get_random_percent,
            Some(|g, _, _| g.random_below(100) as f64),
        ),
        ("GetDistance", get_distance, Some(c_get_distance)),
        ("GetInSameCell", get_in_same_cell, Some(c_get_in_same_cell)),
        (
            "GetInWorldspace",
            get_in_worldspace,
            Some(c_get_in_worldspace),
        ),
        ("GetInCell", get_in_cell, Some(c_get_in_cell)),
        ("GetPos", get_pos, Some(c_get_pos)),
        ("SetPos", set_pos, None),
        ("GetAngle", get_angle, Some(c_get_angle)),
        ("SetAngle", set_angle, None),
        ("GetIsID", get_is_id, Some(c_get_is_id)),
        ("GetIsReference", get_is_reference, Some(c_get_is_reference)),
        ("SetEssential", set_essential, None),
        ("SetRestrained", set_restrained, None),
        (
            "GetRestrained",
            get_restrained,
            Some(|g, on, _| actor_flag(g, on.reference, |a| a.restrained)),
        ),
        ("SetUnconscious", set_unconscious, None),
        (
            "GetUnconscious",
            get_unconscious,
            Some(|g, on, _| actor_flag(g, on.reference, |a| a.unconscious)),
        ),
        ("AddNote", add_note, None),
        (
            "GetOpenState",
            get_open_state,
            Some(|g, on, _| on.reference.map_or(0.0, |id| g.open_state(id) as u8 as f64)),
        ),
        ("SetOpenState", set_open_state, None),
        ("ResetQuest", reset_quest, None),
        ("ForceActiveQuest", force_active_quest, None),
        ("RewardKarma", reward_karma, None),
        ("SetGhost", set_ghost, None),
        ("DamageActorValue", damage_actor_value, None),
        ("RestoreActorValue", restore_actor_value, None),
        (
            "GetBaseActorValue",
            get_base_actor_value,
            Some(|g, on, p| {
                on.reference
                    .zip(u16::try_from(p[0]).ok())
                    .and_then(|(id, av)| g.base_actor_value(id, av))
                    .unwrap_or(0.0) as f64
            }),
        ),
        (
            "GetHealthPercentage",
            get_health_percentage,
            Some(|g, on, _| {
                on.reference
                    .and_then(|id| g.health_percentage(id))
                    .unwrap_or(0.0) as f64
            }),
        ),
        ("SetAlly", set_ally, None),
        ("SetEnemy", set_enemy, None),
        ("GetHasNote", get_has_note, Some(c_get_has_note)),
        ("MoveToMarker", move_to, None),
        ("GetSelf", get_self, None),
        ("GetLinkedRef", get_linked_ref, None),
        ("AddFormToFormList", add_form_to_form_list, None),
        ("IsInList", is_in_list, Some(c_is_in_list)),
        ("AddPerk", add_perk, None),
        ("HasPerk", has_perk, Some(c_has_perk)),
        ("AddToFaction", add_to_faction, None),
        ("RemoveFromFaction", remove_from_faction, None),
        ("GetInFaction", get_in_faction, Some(c_get_in_faction)),
        ("GetFactionRank", get_faction_rank, Some(c_get_faction_rank)),
        ("AddItem", add_item, None),
        ("RemoveItem", remove_item, None),
        ("GetItemCount", get_item_count, Some(c_get_item_count)),
        ("Enable", enable, None),
        ("Disable", disable, None),
        ("GetDisabled", get_disabled, Some(c_get_disabled)),
        ("SetDestroyed", set_destroyed, None),
        ("GetDestroyed", get_destroyed, Some(c_get_destroyed)),
        ("GetDead", get_dead, Some(c_get_dead)),
        ("GetDeadCount", get_dead_count, Some(c_get_dead_count)),
        ("GetActorValue", get_actor_value, Some(c_get_actor_value)),
        ("SetActorValue", set_actor_value, None),
        ("KillActor", kill_actor, None),
        ("MarkForDelete", mark_for_delete, None),
        ("AddScriptPackage", add_script_package, None),
        ("RemoveScriptPackage", remove_script_package, None),
        ("RewardXP", reward_xp, None),
        ("ResurrectActor", resurrect_actor, None),
        ("Activate", activate, None),
        ("IsActionRef", is_action_ref, None),
        ("GetActionRef", get_action_ref, None),
        ("Lock", lock, None),
        ("UnLock", unlock, None),
        ("GetLocked", get_locked, Some(c_get_locked)),
        ("GetLockLevel", get_lock_level, Some(c_get_lock_level)),
        ("SetObjectiveDisplayed", set_objective_displayed, None),
        ("SetObjectiveCompleted", set_objective_completed, None),
        (
            "GetObjectiveDisplayed",
            get_objective_displayed,
            Some(c_get_objective_displayed),
        ),
        (
            "GetObjectiveCompleted",
            get_objective_completed,
            Some(c_get_objective_completed),
        ),
        ("CompleteAllObjectives", complete_all_objectives, None),
        (
            "GetQuestVariable",
            unused_as_command,
            Some(c_get_script_variable),
        ),
        (
            "GetScriptVariable",
            unused_as_command,
            Some(c_get_script_variable),
        ),
        ("IsWin32", is_win32, Some(|_, _, _| 1.0)),
        ("IsXBox", not_this_platform, Some(|_, _, _| 0.0)),
        ("IsPS3", not_this_platform, Some(|_, _, _| 0.0)),
        ("GetStage", get_stage, Some(c_get_stage)),
        ("GetStageDone", get_stage_done, Some(c_get_stage_done)),
        ("SetStage", set_stage, None),
        (
            "GetQuestRunning",
            get_quest_running,
            Some(c_get_quest_running),
        ),
        (
            "GetQuestCompleted",
            get_quest_completed,
            Some(c_get_quest_completed),
        ),
        ("StartQuest", start_quest, None),
        ("CompleteQuest", complete_quest, None),
        ("SetQuestDelay", set_quest_delay, None),
        ("StopQuest", stop_quest, None),
        ("GetGlobalValue", get_global_value, Some(c_get_global_value)),
    ]
}

/// Names of the implemented commands, as the executable's table spells
/// them (compare without case).
pub fn implemented() -> impl Iterator<Item = &'static str> {
    table().into_iter().map(|(name, _, _)| name)
}

/// Register every implemented command (and condition function) whose name
/// the executable's table has.
pub(crate) fn register<'a>(
    registry: &mut Registry<Game<'a>>,
    conditions: &mut HashMap<u32, ConditionFn>,
    tables: &ExeTables,
) {
    for (name, run, condition) in table() {
        let Some(command) = tables
            .script
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        // Names are unique in the table, so this cannot conflict.
        if registry.register(PROVIDER, command.opcode, run).is_ok() {
            if let Some(f) = condition {
                conditions.insert(command.opcode as u32 - 0x1000, f);
            }
        }
    }
}

fn flag(v: bool) -> f64 {
    v as u8 as f64
}

/// First argument as a quest.
fn quest_arg(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<GlobalFormId> {
    g.arg_form(call.script, call.args.first())
}

/// A condition parameter as a form.
fn param_form(g: &Game<'_>, plugin: u8, raw: u32) -> GlobalFormId {
    g.resolve(plugin, FormId(raw))
}

fn get_stage(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    Some(g.quest(quest).map_or(0.0, |q| q.stage as f64))
}

fn c_get_stage(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let quest = param_form(g, on.plugin, p[0]);
    g.quest(quest).map_or(0.0, |q| q.stage as f64)
}

fn get_stage_done(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let stage = g.arg_number(call.script, call.args.get(1))? as i64 as u8;
    Some(flag(g.quest(quest).is_some_and(|q| q.stage_done(stage))))
}

fn c_get_stage_done(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let quest = param_form(g, on.plugin, p[0]);
    flag(g.quest(quest).is_some_and(|q| q.stage_done(p[1] as u8)))
}

fn set_stage(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let stage = g.arg_number(call.script, call.args.get(1))? as i64 as u8;
    g.set_stage(quest, stage);
    Some(0.0)
}

fn get_quest_running(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    Some(flag(g.quest(quest).is_some_and(|q| q.running)))
}

fn c_get_quest_running(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let quest = param_form(g, on.plugin, p[0]);
    flag(g.quest(quest).is_some_and(|q| q.running))
}

fn get_quest_completed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    Some(flag(g.quest(quest).is_some_and(|q| q.completed)))
}

fn c_get_quest_completed(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let quest = param_form(g, on.plugin, p[0]);
    flag(g.quest(quest).is_some_and(|q| q.completed))
}

fn start_quest(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    g.start_quest(quest);
    Some(0.0)
}

fn stop_quest(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    g.stop_quest(quest);
    Some(0.0)
}

fn get_global_value(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let global = g.arg_form(call.script, call.args.first())?;
    Some(g.global_value(global).unwrap_or(0.0) as f64)
}

fn c_get_global_value(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let global = param_form(g, on.plugin, p[0]);
    g.global_value(global).unwrap_or(0.0) as f64
}

/// Second and third arguments as an objective number and a flag.
fn objective_args(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<(i32, bool)> {
    let index = g.arg_number(call.script, call.args.get(1))? as i32;
    let on = g.arg_number(call.script, call.args.get(2))? != 0.0;
    Some((index, on))
}

fn set_objective_displayed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let (index, on) = objective_args(g, call)?;
    // A missing objective is a script warning in the original, not a failure.
    g.set_objective_displayed(quest, index, on);
    Some(0.0)
}

fn set_objective_completed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let (index, on) = objective_args(g, call)?;
    g.set_objective_completed(quest, index, on);
    Some(0.0)
}

fn objective(g: &Game<'_>, quest: GlobalFormId, index: i32) -> crate::ObjectiveState {
    g.quest(quest)
        .and_then(|q| q.objective(index))
        .unwrap_or_default()
}

fn get_objective_displayed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let index = g.arg_number(call.script, call.args.get(1))? as i32;
    Some(flag(objective(g, quest, index).displayed()))
}

fn c_get_objective_displayed(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let quest = param_form(g, on.plugin, p[0]);
    flag(objective(g, quest, p[1] as i32).displayed())
}

fn get_objective_completed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let index = g.arg_number(call.script, call.args.get(1))? as i32;
    Some(flag(objective(g, quest, index).completed()))
}

fn c_get_objective_completed(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let quest = param_form(g, on.plugin, p[0]);
    flag(objective(g, quest, p[1] as i32).completed())
}

fn complete_all_objectives(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    g.complete_all_objectives(quest);
    Some(0.0)
}

/// `GetQuestVariable` and `GetScriptVariable` exist for conditions; scripts
/// read `Owner.variable` directly. Called as commands they yield 0.
fn unused_as_command(_: &mut Game<'_>, _: &CallSite<'_>) -> Option<f64> {
    Some(0.0)
}

/// `GetQuestVariable` and `GetScriptVariable`: a variable of a quest's
/// script or of a reference's.
fn c_get_script_variable(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let owner = param_form(g, on.plugin, p[0]);
    g.script_locals(owner)
        .and_then(|l| l.get(p[1]))
        .unwrap_or(0.0)
}

fn is_win32(_: &mut Game<'_>, _: &CallSite<'_>) -> Option<f64> {
    Some(1.0)
}

fn not_this_platform(_: &mut Game<'_>, _: &CallSite<'_>) -> Option<f64> {
    Some(0.0)
}

fn enable(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    if let Some(id) = g.target(call.on) {
        g.set_enabled(id, true);
    }
    Some(0.0)
}

fn disable(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    if let Some(id) = g.target(call.on) {
        g.set_enabled(id, false);
    }
    Some(0.0)
}

fn disabled(g: &mut Game<'_>, id: Option<GlobalFormId>) -> f64 {
    flag(id.and_then(|id| g.is_disabled(id)).unwrap_or(false))
}

fn get_disabled(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(disabled(g, id))
}

fn c_get_disabled(g: &mut Game<'_>, on: Subject, _: [u32; 2]) -> f64 {
    disabled(g, on.reference)
}

fn set_destroyed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let on = g.arg_number(call.script, call.args.first())? != 0.0;
    if let Some(id) = g.target(call.on) {
        g.set_destroyed(id, on);
    }
    Some(0.0)
}

fn destroyed(g: &mut Game<'_>, id: Option<GlobalFormId>) -> f64 {
    flag(
        id.and_then(|id| g.reference(id))
            .is_some_and(|r| r.destroyed),
    )
}

fn get_destroyed(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(destroyed(g, id))
}

fn c_get_destroyed(g: &mut Game<'_>, on: Subject, _: [u32; 2]) -> f64 {
    destroyed(g, on.reference)
}

/// `Lock` and `UnLock` fail (stopping the script) without a reference.
fn get_dead(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(flag(id.is_some_and(|id| g.is_dead(id))))
}

fn c_get_dead(g: &mut Game<'_>, on: Subject, _: [u32; 2]) -> f64 {
    flag(on.reference.is_some_and(|id| g.is_dead(id)))
}

fn get_dead_count(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let base = g.arg_form(call.script, call.args.first())?;
    Some(g.dead_count(base) as f64)
}

fn c_get_dead_count(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let base = param_form(g, on.plugin, p[0]);
    g.dead_count(base) as f64
}

fn mark_for_delete(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on)?;
    g.mark_for_delete(id);
    Some(0.0)
}

fn add_script_package(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let package = g.arg_form(call.script, call.args.first())?;
    let id = g.target(call.on)?;
    g.add_script_package(id, package);
    Some(0.0)
}

fn remove_script_package(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on)?;
    g.remove_script_package(id);
    Some(0.0)
}

fn reward_xp(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let amount = g.arg_number(call.script, call.args.first())?;
    g.reward_xp(amount as i32);
    Some(0.0)
}

fn get_actor_value(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let index = g.arg_number(call.script, call.args.first())? as u16;
    let id = g.target(call.on);
    Some(id.and_then(|id| g.actor_value(id, index)).unwrap_or(0.0) as f64)
}

fn c_get_actor_value(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let value = on
        .reference
        .and_then(|id| g.actor_value(id, u16::try_from(p[0]).ok()?));
    value.unwrap_or(0.0) as f64
}

fn set_actor_value(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let index = g.arg_number(call.script, call.args.first())? as u16;
    // The command takes a whole number.
    let value = g.arg_number(call.script, call.args.get(1))?.trunc();
    if let Some(id) = g.target(call.on) {
        g.set_actor_value(id, index, value as f32);
    }
    Some(0.0)
}

fn kill_actor(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on)?;
    // The killer is optional; the limb arguments after it are not used yet.
    let killer = g.arg_form(call.script, call.args.first());
    g.kill(id, killer);
    Some(0.0)
}

fn resurrect_actor(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on)?;
    g.resurrect(id);
    Some(0.0)
}

fn activate(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let target = g.target(call.on)?;
    // Both arguments are optional: who activates, then whether the
    // target's own `OnActivate` block runs.
    let by = g.arg_form(call.script, call.args.first());
    let full = g
        .arg_number(call.script, call.args.get(1))
        .is_some_and(|flag| flag != 0.0);
    g.script_activate(target, by, full);
    Some(0.0)
}

fn is_action_ref(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let asked = g.arg_form(call.script, call.args.first());
    let actual = g.target(call.on).and_then(|id| g.action_ref(id));
    Some(flag(asked.is_some() && asked == actual))
}

fn get_action_ref(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let actual = g.target(call.on).and_then(|id| g.action_ref(id));
    Some(actual.map_or(0.0, |id| id.0 as f64))
}

fn lock(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on)?;
    // The level is optional; left out, the lock keeps its level.
    let level = match call.args.first() {
        Some(arg) => g.arg_number(call.script, Some(arg))? as i32,
        None => 0,
    };
    g.lock(id, level).then_some(0.0)
}

fn unlock(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on)?;
    g.unlock(id).then_some(0.0)
}

fn lock_of(g: &mut Game<'_>, id: Option<GlobalFormId>) -> Option<crate::references::Lock> {
    id.and_then(|id| g.reference(id)).and_then(|r| r.lock)
}

fn get_locked(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(flag(lock_of(g, id).is_some_and(|l| l.locked)))
}

fn c_get_locked(g: &mut Game<'_>, on: Subject, _: [u32; 2]) -> f64 {
    flag(lock_of(g, on.reference).is_some_and(|l| l.locked))
}

fn get_lock_level(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(lock_of(g, id).map_or(0.0, |l| l.level as f64))
}

fn c_get_lock_level(g: &mut Game<'_>, on: Subject, _: [u32; 2]) -> f64 {
    lock_of(g, on.reference).map_or(0.0, |l| l.level as f64)
}

/// Reputation, which value, and the third argument of a reputation
/// command. A type other than 0 or 1 fails the command.
fn reputation_args(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<(GlobalFormId, Standing, f64)> {
    let rep = g.arg_form(call.script, call.args.first())?;
    let which = Standing::from_script(g.arg_number(call.script, call.args.get(1))? as i32)?;
    let amount = g.arg_number(call.script, call.args.get(2))?;
    Some((rep, which, amount))
}

/// A bump by size; with the setting for that size unknown, the call is
/// counted as unimplemented.
fn bump_reputation(g: &mut Game<'_>, call: &CallSite<'_>, add: bool) -> Option<f64> {
    let (rep, which, size) = reputation_args(g, call)?;
    let size = size as i32;
    if (1..=5).contains(&size) {
        match g.reputation_bump(size) {
            Some(amount) if add => {
                g.add_reputation(rep, which, amount);
            }
            Some(amount) => {
                g.remove_reputation(rep, which, amount);
            }
            None => *g.missing.entry(call.opcode).or_default() += 1,
        }
    }
    Some(0.0)
}

fn add_reputation(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    bump_reputation(g, call, true)
}

fn remove_reputation(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    bump_reputation(g, call, false)
}

fn add_reputation_exact(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let (rep, which, amount) = reputation_args(g, call)?;
    g.add_reputation(rep, which, amount as f32);
    Some(0.0)
}

fn remove_reputation_exact(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let (rep, which, amount) = reputation_args(g, call)?;
    g.remove_reputation(rep, which, amount as f32);
    Some(0.0)
}

fn add_item(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let item = g.arg_form(call.script, call.args.first())?;
    let count = g.arg_number(call.script, call.args.get(1))? as i32;
    let Some(holder) = g.target(call.on) else {
        return Some(0.0);
    };
    match g.items(item) {
        Items::One(item) => {
            g.add_item(holder, item, count);
        }
        Items::List(items) => {
            for item in items {
                g.add_item(holder, item, count);
            }
        }
        Items::Leveled => *g.missing.entry(call.opcode).or_default() += 1,
    }
    Some(0.0)
}

fn remove_item(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let item = g.arg_form(call.script, call.args.first())?;
    let count = g.arg_number(call.script, call.args.get(1))? as i32;
    let Some(holder) = g.target(call.on) else {
        return Some(0.0);
    };
    match g.items(item) {
        Items::One(item) => {
            g.remove_item(holder, item, count);
        }
        Items::List(items) => {
            for item in items {
                g.remove_item(holder, item, count);
            }
        }
        Items::Leveled => *g.missing.entry(call.opcode).or_default() += 1,
    }
    Some(0.0)
}

/// How many of `item` (an object or a form list) `holder` has.
fn held(g: &mut Game<'_>, holder: Option<GlobalFormId>, item: GlobalFormId) -> f64 {
    let Some(holder) = holder else {
        return 0.0;
    };
    match g.items(item) {
        Items::One(item) => g.item_count(holder, item).unwrap_or(0) as f64,
        Items::List(items) => items
            .into_iter()
            .map(|item| g.item_count(holder, item).unwrap_or(0) as f64)
            .sum(),
        Items::Leveled => 0.0,
    }
}

fn get_item_count(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let item = g.arg_form(call.script, call.args.first())?;
    let holder = g.target(call.on);
    Some(held(g, holder, item))
}

fn c_get_item_count(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let item = param_form(g, on.plugin, p[0]);
    held(g, on.reference, item)
}

fn complete_quest(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    g.complete_quest(quest);
    Some(0.0)
}

fn set_quest_delay(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    let seconds = g.arg_number(call.script, call.args.get(1))? as f32;
    g.set_quest_delay(quest, seconds);
    Some(0.0)
}

fn add_to_faction(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let faction = g.arg_form(call.script, call.args.first())?;
    let rank = g.arg_number(call.script, call.args.get(1))? as i32;
    if let Some(actor) = g.target(call.on) {
        g.add_to_faction(actor, faction, rank as i8);
    }
    Some(0.0)
}

fn remove_from_faction(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let faction = g.arg_form(call.script, call.args.first())?;
    if let Some(actor) = g.target(call.on) {
        g.remove_from_faction(actor, faction);
    }
    Some(0.0)
}

/// The actor's rank in the faction, if it is a member.
fn rank_in(g: &mut Game<'_>, actor: Option<GlobalFormId>, faction: GlobalFormId) -> Option<i8> {
    g.actor(actor?)?.faction_rank(faction)
}

fn get_in_faction(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let faction = g.arg_form(call.script, call.args.first())?;
    let actor = g.target(call.on);
    Some(flag(rank_in(g, actor, faction).is_some()))
}

fn c_get_in_faction(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let faction = param_form(g, on.plugin, p[0]);
    flag(rank_in(g, on.reference, faction).is_some())
}

fn get_faction_rank(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let faction = g.arg_form(call.script, call.args.first())?;
    let actor = g.target(call.on);
    Some(rank_in(g, actor, faction).map_or(-1.0, f64::from))
}

fn c_get_faction_rank(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let faction = param_form(g, on.plugin, p[0]);
    rank_in(g, on.reference, faction).map_or(-1.0, f64::from)
}

fn get_seconds_passed(g: &mut Game<'_>, _: &CallSite<'_>) -> Option<f64> {
    Some(g.seconds_passed() as f64)
}

fn get_random_percent(g: &mut Game<'_>, _: &CallSite<'_>) -> Option<f64> {
    Some(g.random_below(100) as f64)
}

/// A reference as a script value (0 for none).
fn ref_value(id: Option<GlobalFormId>) -> f64 {
    id.map_or(0.0, |id| id.0 as f64)
}

fn get_self(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(ref_value(id.and_then(|id| g.self_reference(id))))
}

fn get_linked_ref(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(ref_value(
        id.and_then(|id| g.reference(id)).and_then(|r| r.linked),
    ))
}

fn add_form_to_form_list(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let list = g.arg_form(call.script, call.args.first())?;
    let form = g.arg_form(call.script, call.args.get(1))?;
    g.add_to_form_list(list, form);
    Some(0.0)
}

/// Whether the reference's base object is in the form list.
fn base_in_list(g: &mut Game<'_>, id: Option<GlobalFormId>, list: GlobalFormId) -> f64 {
    let base = id.and_then(|id| g.reference(id)).and_then(|r| r.base);
    flag(match (base, g.form_list(list)) {
        (Some(base), Some(forms)) => forms.contains(&base),
        _ => false,
    })
}

fn is_in_list(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let list = g.arg_form(call.script, call.args.first())?;
    let id = g.target(call.on);
    Some(base_in_list(g, id, list))
}

fn c_is_in_list(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let list = param_form(g, on.plugin, p[0]);
    base_in_list(g, on.reference, list)
}

fn show_message(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let message = g.arg_form(call.script, call.args.first())?;
    let (mut values, mut seconds) = (Vec::new(), None);
    for arg in call.args.iter().skip(1) {
        match arg {
            Arg::FormatVars(vars) => {
                for v in vars {
                    let value = g.arg_number(call.script, Some(&Arg::Value(v.clone())));
                    values.push(value.unwrap_or(0.0));
                }
            }
            Arg::Duration(s) => seconds = Some(*s),
            _ => {}
        }
    }
    g.emit(Event::Message {
        message,
        values,
        seconds,
    });
    Some(0.0)
}

fn play_sound(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let sound = g.arg_form(call.script, call.args.first())?;
    let system = match call.args.get(1) {
        Some(arg) => g.arg_number(call.script, Some(arg))? > 0.0,
        None => false,
    };
    g.emit(Event::Sound { sound, system });
    Some(0.0)
}

fn apply_image_space_modifier(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let modifier = g.arg_form(call.script, call.args.first())?;
    let strength = match call.args.get(1) {
        Some(arg) => g.arg_number(call.script, Some(arg))? as f32,
        None => 1.0,
    };
    g.emit(Event::ImageSpaceModifier { modifier, strength });
    Some(0.0)
}

fn remove_image_space_modifier(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let modifier = g.arg_form(call.script, call.args.first())?;
    g.emit(Event::ImageSpaceModifierRemoved { modifier });
    Some(0.0)
}

/// `GetDistance` leaves its result untouched (0 here) without both
/// references.
fn distance(g: &mut Game<'_>, from: Option<GlobalFormId>, to: GlobalFormId) -> f64 {
    from.and_then(|from| g.distance(from, to))
        .map_or(0.0, f64::from)
}

fn get_distance(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let to = g.arg_form(call.script, call.args.first())?;
    let from = g.target(call.on);
    Some(distance(g, from, to))
}

fn c_get_distance(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let to = param_form(g, on.plugin, p[0]);
    distance(g, on.reference, to)
}

fn get_in_same_cell(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let other = g.arg_form(call.script, call.args.first())?;
    let id = g.target(call.on);
    Some(flag(id.is_some_and(|id| g.in_same_cell(id, other))))
}

fn c_get_in_same_cell(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let other = param_form(g, on.plugin, p[0]);
    flag(on.reference.is_some_and(|id| g.in_same_cell(id, other)))
}

fn get_in_worldspace(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let world = g.arg_form(call.script, call.args.first())?;
    let id = g.target(call.on);
    Some(flag(id.is_some_and(|id| g.in_worldspace(id, world))))
}

/// The optional second parameter of the cell and worldspace conditions
/// names another reference to ask about.
fn asked_about(g: &Game<'_>, on: Subject, raw: u32) -> Option<GlobalFormId> {
    if raw != 0 {
        Some(param_form(g, on.plugin, raw))
    } else {
        on.reference
    }
}

fn c_get_in_worldspace(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let world = param_form(g, on.plugin, p[0]);
    let id = asked_about(g, on, p[1]);
    flag(id.is_some_and(|id| g.in_worldspace(id, world)))
}

fn get_in_cell(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let cell = g.arg_form(call.script, call.args.first())?;
    let id = g.target(call.on);
    Some(flag(id.is_some_and(|id| g.in_cell(id, cell))))
}

fn c_get_in_cell(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let cell = param_form(g, on.plugin, p[0]);
    let id = asked_about(g, on, p[1]);
    flag(id.is_some_and(|id| g.in_cell(id, cell)))
}

/// One coordinate of a reference's position; nothing (0) without a
/// reference or for an unknown axis.
fn position(g: &mut Game<'_>, id: Option<GlobalFormId>, axis: i32) -> f64 {
    match (id.and_then(|id| g.reference(id)), Axis::from_script(axis)) {
        (Some(r), Some(axis)) => r.position[axis as usize] as f64,
        _ => 0.0,
    }
}

/// Rotation around one axis in degrees.
fn angle(g: &mut Game<'_>, id: Option<GlobalFormId>, axis: i32) -> f64 {
    match (id.and_then(|id| g.reference(id)), Axis::from_script(axis)) {
        (Some(r), Some(axis)) => (r.rotation[axis as usize] as f64).to_degrees(),
        _ => 0.0,
    }
}

fn get_pos(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let axis = g.arg_number(call.script, call.args.first())? as i32;
    let id = g.target(call.on);
    Some(position(g, id, axis))
}

fn c_get_pos(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    position(g, on.reference, p[0] as i32)
}

fn get_angle(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let axis = g.arg_number(call.script, call.args.first())? as i32;
    let id = g.target(call.on);
    Some(angle(g, id, axis))
}

fn c_get_angle(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    angle(g, on.reference, p[0] as i32)
}

fn set_pos(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let axis = g.arg_number(call.script, call.args.first())? as i32;
    let value = g.arg_number(call.script, call.args.get(1))? as f32;
    if let (Some(id), Some(axis)) = (g.target(call.on), Axis::from_script(axis)) {
        g.set_position(id, axis, value);
    }
    Some(0.0)
}

fn set_angle(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let axis = g.arg_number(call.script, call.args.first())? as i32;
    let degrees = g.arg_number(call.script, call.args.get(1))? as f32;
    if let (Some(id), Some(axis)) = (g.target(call.on), Axis::from_script(axis)) {
        g.set_angle(id, axis, degrees);
    }
    Some(0.0)
}

/// Whether `id` places `object`.
fn is_id(g: &mut Game<'_>, id: Option<GlobalFormId>, object: GlobalFormId) -> f64 {
    flag(id.is_some_and(|id| g.reference(id).and_then(|r| r.base) == Some(object)))
}

fn get_is_id(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let object = g.arg_form(call.script, call.args.first())?;
    let id = g.target(call.on);
    Some(is_id(g, id, object))
}

fn c_get_is_id(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let object = param_form(g, on.plugin, p[0]);
    is_id(g, on.reference, object)
}

fn get_is_reference(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let other = g.arg_form(call.script, call.args.first())?;
    Some(flag(g.target(call.on) == Some(other)))
}

fn c_get_is_reference(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let other = param_form(g, on.plugin, p[0]);
    flag(on.reference == Some(other))
}

fn set_essential(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let base = g.arg_form(call.script, call.args.first())?;
    let on = g.arg_number(call.script, call.args.get(1))? > 0.0;
    g.set_essential(base, on);
    Some(0.0)
}

/// 1 if `id` is an actor whose state passes `test`.
fn actor_flag(
    g: &mut Game<'_>,
    id: Option<GlobalFormId>,
    test: fn(&crate::actors::ActorState) -> bool,
) -> f64 {
    flag(id.and_then(|id| g.actor(id)).is_some_and(|a| test(a)))
}

/// The first argument as a flag: any non-zero value.
fn flag_arg(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<bool> {
    Some(g.arg_number(call.script, call.args.first())? != 0.0)
}

fn set_restrained(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let on = flag_arg(g, call)?;
    if let Some(id) = g.target(call.on) {
        g.set_restrained(id, on);
    }
    Some(0.0)
}

fn get_restrained(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(actor_flag(g, id, |a| a.restrained))
}

fn set_unconscious(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let on = flag_arg(g, call)?;
    if let Some(id) = g.target(call.on) {
        g.set_unconscious(id, on);
    }
    Some(0.0)
}

fn get_unconscious(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(actor_flag(g, id, |a| a.unconscious))
}

fn get_open_state(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(id.map_or(0.0, |id| g.open_state(id) as u8 as f64))
}

fn set_open_state(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let open = flag_arg(g, call)?;
    if let Some(id) = g.target(call.on) {
        g.set_open_state(id, open);
    }
    Some(0.0)
}

fn reset_quest(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    g.reset_quest(quest);
    Some(0.0)
}

fn force_active_quest(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let quest = quest_arg(g, call)?;
    g.force_active_quest(quest);
    Some(0.0)
}

/// An actor value and an amount.
fn value_and_amount(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<(u16, f32)> {
    let index = g.arg_number(call.script, call.args.first())? as u16;
    let amount = g.arg_number(call.script, call.args.get(1))? as f32;
    Some((index, amount))
}

fn damage_actor_value(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let (index, amount) = value_and_amount(g, call)?;
    if let Some(id) = g.target(call.on) {
        g.damage_actor_value(id, index, amount);
    }
    Some(0.0)
}

fn restore_actor_value(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let (index, amount) = value_and_amount(g, call)?;
    if let Some(id) = g.target(call.on) {
        g.restore_actor_value(id, index, amount);
    }
    Some(0.0)
}

fn get_base_actor_value(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let index = g.arg_number(call.script, call.args.first())? as u16;
    let id = g.target(call.on);
    Some(
        id.and_then(|id| g.base_actor_value(id, index))
            .unwrap_or(0.0) as f64,
    )
}

fn get_health_percentage(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let id = g.target(call.on);
    Some(id.and_then(|id| g.health_percentage(id)).unwrap_or(0.0) as f64)
}

fn set_ghost(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let on = g.arg_number(call.script, call.args.first())? > 0.0;
    if let Some(id) = g.target(call.on) {
        g.set_ghost(id, on);
    }
    Some(0.0)
}

/// Two factions and two optional flags.
fn faction_pair(
    g: &mut Game<'_>,
    call: &CallSite<'_>,
) -> Option<(GlobalFormId, GlobalFormId, bool, bool)> {
    let a = g.arg_form(call.script, call.args.first())?;
    let b = g.arg_form(call.script, call.args.get(1))?;
    let mut flags = [false; 2];
    for (flag, arg) in flags.iter_mut().zip(call.args.iter().skip(2)) {
        *flag = g.arg_number(call.script, Some(arg))? != 0.0;
    }
    Some((a, b, flags[0], flags[1]))
}

fn set_ally(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let (a, b, a_friend, b_friend) = faction_pair(g, call)?;
    // Reactions: 2 ally, 3 friend.
    g.set_fight_reaction(a, b, if a_friend { 3 } else { 2 });
    g.set_fight_reaction(b, a, if b_friend { 3 } else { 2 });
    Some(0.0)
}

fn set_enemy(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let (a, b, a_neutral, b_neutral) = faction_pair(g, call)?;
    // Reactions: 1 enemy, 0 neutral.
    g.set_fight_reaction(a, b, if a_neutral { 0 } else { 1 });
    g.set_fight_reaction(b, a, if b_neutral { 0 } else { 1 });
    Some(0.0)
}

fn reward_karma(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let amount = g.arg_number(call.script, call.args.first())? as i32;
    g.reward_karma(amount);
    Some(0.0)
}

fn add_note(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let note = g.arg_form(call.script, call.args.first())?;
    g.add_note(note);
    Some(0.0)
}

fn get_has_note(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let note = g.arg_form(call.script, call.args.first())?;
    Some(flag(g.has_note(note)))
}

fn c_get_has_note(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let note = param_form(g, on.plugin, p[0]);
    flag(g.has_note(note))
}

fn move_to(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let target = g.arg_form(call.script, call.args.first())?;
    let mut offset = [0.0f32; 3];
    for (slot, arg) in offset.iter_mut().zip(call.args.iter().skip(1)) {
        *slot = g.arg_number(call.script, Some(arg))? as f32;
    }
    if let Some(id) = g.target(call.on) {
        g.move_to(id, target, offset);
    }
    Some(0.0)
}

/// The optional "alternate list" flag of the perk commands.
fn alternate_arg(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<bool> {
    Some(match call.args.get(1) {
        Some(arg) => g.arg_number(call.script, Some(arg))? != 0.0,
        None => false,
    })
}

fn add_perk(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let perk = g.arg_form(call.script, call.args.first())?;
    let alternate = alternate_arg(g, call)?;
    let rank = g
        .target(call.on)
        .and_then(|actor| g.add_perk(actor, perk, alternate));
    Some(rank.map_or(0.0, f64::from))
}

fn has_perk(g: &mut Game<'_>, call: &CallSite<'_>) -> Option<f64> {
    let perk = g.arg_form(call.script, call.args.first())?;
    let alternate = alternate_arg(g, call)?;
    let actor = g.target(call.on);
    Some(flag(
        actor.is_some_and(|a| g.perk_rank(a, perk, alternate) > 0),
    ))
}

fn c_has_perk(g: &mut Game<'_>, on: Subject, p: [u32; 2]) -> f64 {
    let perk = param_form(g, on.plugin, p[0]);
    flag(
        on.reference
            .is_some_and(|a| g.perk_rank(a, perk, p[1] != 0) > 0),
    )
}
