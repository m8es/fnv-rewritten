use super::*;
use fnv_esm::Plugin;
use fnv_script::program::block_type;
use fnv_script::{ParamKind, RawCommand, RawParam};

// Opcodes of the synthetic command table.
const GET_STAGE: u16 = 0x1001;
const GET_STAGE_DONE: u16 = 0x1002;
const SET_STAGE: u16 = 0x1003;
const GET_QUEST_RUNNING: u16 = 0x1004;
const STOP_QUEST: u16 = 0x1005;
const GET_GLOBAL_VALUE: u16 = 0x1006;
const UNKNOWN: u16 = 0x1007;
const SET_OBJECTIVE_DISPLAYED: u16 = 0x1008;
const SET_OBJECTIVE_COMPLETED: u16 = 0x1009;
const GET_QUEST_VARIABLE: u16 = 0x100A;
const ENABLE: u16 = 0x100B;
const DISABLE: u16 = 0x100C;
const UNLOCK: u16 = 0x100D;
const SET_DESTROYED: u16 = 0x100E;
const LOCK: u16 = 0x100F;
const ADD_REPUTATION: u16 = 0x1010;
const REMOVE_REPUTATION_EXACT: u16 = 0x1011;
const ADD_ITEM: u16 = 0x1012;
const REMOVE_ITEM: u16 = 0x1013;
const GET_ITEM_COUNT: u16 = 0x1014;
const GET_SCRIPT_VARIABLE: u16 = 0x1015;
const ADD_TO_FACTION: u16 = 0x1016;
const REMOVE_FROM_FACTION: u16 = 0x1017;
const GET_FACTION_RANK: u16 = 0x1018;
const ADD_FORM_TO_FORM_LIST: u16 = 0x1019;
const IS_IN_LIST: u16 = 0x101A;
const PLAY_SOUND: u16 = 0x101B;
const APPLY_IMAGE_SPACE_MODIFIER: u16 = 0x101C;
const MOVE_TO: u16 = 0x101D;
const SET_POS: u16 = 0x101E;
const ADD_PERK: u16 = 0x101F;
const HAS_PERK: u16 = 0x1020;
const ACTIVATE: u16 = 0x1021;
const IS_ACTION_REF: u16 = 0x1022;
const GET_ACTION_REF: u16 = 0x1023;
const GET_DEAD: u16 = 0x1024;
const GET_DEAD_COUNT: u16 = 0x1025;
const KILL_ACTOR: u16 = 0x1026;
const RESURRECT_ACTOR: u16 = 0x1027;
const GET_ACTOR_VALUE: u16 = 0x1028;
const SET_ACTOR_VALUE: u16 = 0x1029;
const GET_IS_ID: u16 = 0x102A;
const GET_IS_REFERENCE: u16 = 0x102B;

// Forms of the synthetic plugin.
const GLOBAL: u32 = 0x800;
const SCRIPT: u32 = 0x810;
const QUEST_A: u32 = 0x820;
const QUEST_B: u32 = 0x830;
const DOOR_REF: u32 = 0x840;
const PARENT_REF: u32 = 0x850;
const CHILD_REF: u32 = 0x860;
const CRATE_REF: u32 = 0x870;
const REPUTATION: u32 = 0x880;
const CHEST_BASE: u32 = 0x8A0;
const CAPS: u32 = 0x8B0;
const KEY: u32 = 0x8B1;
const ITEM_LIST: u32 = 0x8C0;
const CHEST_REF: u32 = 0x8D0;
const LOOSE_CAPS_REF: u32 = 0x8D8;
const SOUND: u32 = 0x910;
const TWO_RANK_PERK: u32 = 0x920;
const VAULT_A: u32 = 0xA00;
const IN_A1: u32 = 0xA01;
const IN_A2: u32 = 0xA02;
const VAULT_B: u32 = 0xA10;
const IN_B: u32 = 0xA11;
const VAULT: u32 = 0xA20;
const WORLD: u32 = 0xA30;
const FIELD_1: u32 = 0xA31;
const OUT_1: u32 = 0xA32;
const FIELD_2: u32 = 0xA33;
const OUT_2: u32 = 0xA34;
const BLUR: u32 = 0x911;
const GUARD_BASE: u32 = 0x8E0;
const GUARD_REF: u32 = 0x8E8;
const TOWN_FACTION: u32 = 0x8F0;
const GANG_FACTION: u32 = 0x8F1;

fn tables() -> ExeTables {
    let cmd = |opcode: u16, name: &str, types: &[u32]| RawCommand {
        opcode,
        name: name.into(),
        short_name: String::new(),
        needs_ref: false,
        params: types
            .iter()
            .map(|&type_id| RawParam {
                label: String::new(),
                type_id,
                optional: false,
            })
            .collect(),
        has_condition_eval: false,
        parse_fn: 0,
        flags: 0,
    };
    // Parameter type 0 is a form, type 1 a number.
    let named = [
        (GET_STAGE, "GetStage", &[0][..]),
        (GET_STAGE_DONE, "GetStageDone", &[0, 1]),
        (SET_STAGE, "SetStage", &[0, 1]),
        (GET_QUEST_RUNNING, "GetQuestRunning", &[0]),
        (STOP_QUEST, "StopQuest", &[0]),
        (GET_GLOBAL_VALUE, "GetGlobalValue", &[0]),
        (UNKNOWN, "NotImplementedYet", &[]),
        (SET_OBJECTIVE_DISPLAYED, "SetObjectiveDisplayed", &[0, 1, 1]),
        (SET_OBJECTIVE_COMPLETED, "SetObjectiveCompleted", &[0, 1, 1]),
        (GET_QUEST_VARIABLE, "GetQuestVariable", &[0, 1]),
        (ENABLE, "Enable", &[]),
        (DISABLE, "Disable", &[]),
        (UNLOCK, "UnLock", &[]),
        (SET_DESTROYED, "SetDestroyed", &[1]),
        (LOCK, "Lock", &[1]),
        (ADD_REPUTATION, "AddReputation", &[0, 1, 1]),
        (REMOVE_REPUTATION_EXACT, "RemoveReputationExact", &[0, 1, 1]),
        (ADD_ITEM, "AddItem", &[0, 1]),
        (REMOVE_ITEM, "RemoveItem", &[0, 1]),
        (GET_ITEM_COUNT, "GetItemCount", &[0]),
        (GET_SCRIPT_VARIABLE, "GetScriptVariable", &[0, 1]),
        (ADD_TO_FACTION, "AddToFaction", &[0, 1]),
        (REMOVE_FROM_FACTION, "RemoveFromFaction", &[0]),
        (GET_FACTION_RANK, "GetFactionRank", &[0]),
        (ADD_FORM_TO_FORM_LIST, "AddFormToFormList", &[0, 0]),
        (IS_IN_LIST, "IsInList", &[0]),
        (PLAY_SOUND, "PlaySound", &[0, 1]),
        (APPLY_IMAGE_SPACE_MODIFIER, "ApplyImageSpaceModifier", &[0]),
        (MOVE_TO, "MoveToMarker", &[0, 1, 1, 1]),
        (SET_POS, "SetPos", &[1, 1]),
        (ADD_PERK, "AddPerk", &[0, 1]),
        (HAS_PERK, "HasPerk", &[0, 1]),
        (ACTIVATE, "Activate", &[0, 1]),
        (IS_ACTION_REF, "IsActionRef", &[0]),
        (GET_ACTION_REF, "GetActionRef", &[]),
        (GET_DEAD, "GetDead", &[]),
        (GET_DEAD_COUNT, "GetDeadCount", &[0]),
        (KILL_ACTOR, "KillActor", &[0]),
        (RESURRECT_ACTOR, "ResurrectActor", &[1]),
        (GET_ACTOR_VALUE, "GetActorValue", &[1]),
        (SET_ACTOR_VALUE, "SetActorValue", &[1, 1]),
        (GET_IS_ID, "GetIsID", &[0]),
        (GET_IS_REFERENCE, "GetIsReference", &[0]),
    ];
    let mut script: Vec<RawCommand> = (0..0x280u16)
        .map(|i| cmd(0x1000 + i, "Unnamed", &[]))
        .collect();
    for (opcode, name, types) in named {
        script[(opcode - 0x1000) as usize] = cmd(opcode, name, types);
    }
    ExeTables {
        param_kinds: vec![
            ParamKind {
                numeric: false,
                is_reference: true,
            },
            ParamKind {
                numeric: true,
                is_reference: false,
            },
        ],
        blocks: vec![
            cmd(0, "GameMode", &[]),
            cmd(1, "OnActivate", &[]),
            cmd(2, "OnDeath", &[0]),
            cmd(3, "OnLoad", &[]),
        ],
        script,
        ..Default::default()
    }
}

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

fn record(sig: &[u8; 4], id: u32, body: &[u8]) -> Vec<u8> {
    flagged(sig, 0, id, body)
}

fn flagged(sig: &[u8; 4], flags: u32, id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&[0; 8]);
    v.extend_from_slice(body);
    v
}

fn group(label: u32, kind: i32, children: &[u8]) -> Vec<u8> {
    let mut v = b"GRUP".to_vec();
    v.extend_from_slice(&((children.len() + 24) as u32).to_le_bytes());
    v.extend_from_slice(&label.to_le_bytes());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(&[0; 8]);
    v.extend_from_slice(children);
    v
}

/// A placed reference at `position`.
fn placed(id: u32, position: [f32; 3]) -> Vec<u8> {
    let mut data = Vec::new();
    for v in position.into_iter().chain([0.0; 3]) {
        data.extend_from_slice(&v.to_le_bytes());
    }
    record(b"REFR", id, &sub(b"DATA", &data))
}

/// A cell record followed by its children group holding `refs`.
fn cell(id: u32, editor_id: &[u8], refs: &[u8]) -> Vec<u8> {
    let mut v = record(b"CELL", id, &sub(b"EDID", editor_id));
    v.extend(group(id, 6, &group(id, 9, refs)));
    v
}

fn stmt(op: u16, data: &[u8]) -> Vec<u8> {
    let mut v = op.to_le_bytes().to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// A command statement: reference-list arguments, then integer ones.
fn call(op: u16, refs: &[u16], ints: &[i32]) -> Vec<u8> {
    let mut d = ((refs.len() + ints.len()) as u16).to_le_bytes().to_vec();
    for r in refs {
        d.push(b'r');
        d.extend_from_slice(&r.to_le_bytes());
    }
    for i in ints {
        d.push(b'n');
        d.extend_from_slice(&i.to_le_bytes());
    }
    stmt(op, &d)
}

/// The same, called on entry `on` of the reference list (`Ref.Command`).
fn call_on(on: u16, op: u16, ints: &[i32]) -> Vec<u8> {
    let mut v = 0x1Cu16.to_le_bytes().to_vec();
    v.extend_from_slice(&on.to_le_bytes());
    v.extend(call(op, &[], ints));
    v
}

/// `Ref.Command form ints…`: called on reference-list entry `on`, with
/// entry `form` as the first argument.
fn call_on_with(on: u16, op: u16, form: u16, ints: &[i32]) -> Vec<u8> {
    let mut v = 0x1Cu16.to_le_bytes().to_vec();
    v.extend_from_slice(&on.to_le_bytes());
    v.extend(call(op, &[form], ints));
    v
}

fn expr(tokens: &[u8]) -> Vec<u8> {
    let mut v = (tokens.len() as u16).to_le_bytes().to_vec();
    v.extend_from_slice(tokens);
    v
}

/// Script subrecords: header, bytecode and the forms it refers to.
fn script_subs(code: &[u8], refs: &[u32]) -> Vec<u8> {
    let mut v = sub(b"SCHR", &[0; 20]);
    v.extend(sub(b"SCDA", code));
    for r in refs {
        v.extend(sub(b"SCRO", &r.to_le_bytes()));
    }
    v
}

/// `CTDA`: function result compared with `value` (`>=` or `==`).
fn condition(at_least: bool, value: f32, opcode: u16, params: [u32; 2], or_next: bool) -> Vec<u8> {
    let mut v = vec![if at_least { 0x60 } else { 0 } | or_next as u8, 0, 0, 0];
    v.extend_from_slice(&value.to_le_bytes());
    v.extend_from_slice(&(opcode as u32 - 0x1000).to_le_bytes());
    v.extend_from_slice(&params[0].to_le_bytes());
    v.extend_from_slice(&params[1].to_le_bytes());
    v.extend_from_slice(&[0; 8]);
    sub(b"CTDA", &v)
}

/// `CTDA`: `function == value`, run on the reference `on`.
fn condition_on(on: u32, value: f32, opcode: u16, param: u32) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 0];
    v.extend_from_slice(&value.to_le_bytes());
    v.extend_from_slice(&(opcode as u32 - 0x1000).to_le_bytes());
    v.extend_from_slice(&param.to_le_bytes());
    v.extend_from_slice(&[0; 4]);
    v.extend_from_slice(&2u32.to_le_bytes());
    v.extend_from_slice(&on.to_le_bytes());
    sub(b"CTDA", &v)
}

/// The test world:
///
/// * a global worth 5;
/// * quest A (start enabled) with a script: `float fTimer`, and a GameMode
///   block doing `set fTimer to fTimer + 1`, `SetStage A 10`;
///   - stage 10: one entry, result `set A.fTimer to 7`, `SetStage B 20`,
///     an unimplemented command;
///   - stage 20: entry 0 completes the quest if `GetStage B >= 20`; entry 1
///     needs `GetGlobalValue == 99 or GetQuestRunning B == 1`, result
///     `StopQuest A`; entry 2 needs `GetGlobalValue == 99`, result
///     `SetStage B 30`;
/// * quest B (not started): stage 20 with an entry whose result is
///   `SetStage A 20`; stage 30 without entries; stage 40 moving
///   objectives 10 and 20; stage 50 changing the references below; stage
///   60 failing the quest; stage 70 changing the reputation below;
/// * a door reference with a level-50 lock, a parent reference that starts
///   disabled, its "opposite" child, and a plain crate reference.
/// * a chest reference whose base container holds 5 caps, a key item, and
///   a form list of caps and key (stage 80 of quest B changes the chest);
/// * a guard: a placed NPC of rank 2 in the town faction (stage 100 of
///   quest B moves it to the gang faction);
/// * the chest is linked to the crate; loose caps lie in the world as a
///   non-persistent reference; stage 110 of quest B adds the chest's base
///   to the form list;
/// * interior cells `Vault21a` (two references 5 units apart) and
///   `Vault21b` (one), an empty cell `vault21`, and a worldspace with two
///   exterior cells holding one reference each, 500 units apart;
/// * a reputation with a maximum of 4, and the game setting
///   `fReputationBumpMinor` = 2.5.
fn load_order() -> LoadOrder {
    let mut slsd = 1u32.to_le_bytes().to_vec();
    slsd.extend_from_slice(&[0; 20]);
    let mut gamemode = stmt(0x10, &[0, 0, 0, 0, 0, 0]);
    let mut set = b"f\x01\x00".to_vec();
    set.extend(expr(b" f\x01\x00 1 +"));
    gamemode.extend(stmt(0x15, &set));
    gamemode.extend(call(SET_STAGE, &[1], &[10]));
    gamemode.extend(stmt(0x11, &[]));
    let mut scpt = sub(b"EDID", b"QuestAScript\0");
    // A quest-type script.
    let mut schr = [0u8; 20];
    schr[16] = 1;
    scpt.extend(sub(b"SCHR", &schr));
    scpt.extend(sub(b"SCDA", &gamemode));
    scpt.extend(sub(b"SLSD", &slsd));
    scpt.extend(sub(b"SCVR", b"fTimer\0"));
    scpt.extend(sub(b"SCRO", &QUEST_A.to_le_bytes()));

    let mut result10 = b"r\x01\x00f\x01\x00".to_vec();
    result10.extend(expr(b" 7"));
    let mut result10 = stmt(0x15, &result10);
    result10.extend(call(SET_STAGE, &[2], &[20]));
    result10.extend(call(UNKNOWN, &[], &[]));
    let mut a = sub(b"EDID", b"QuestA\0");
    a.extend(sub(b"SCRI", &SCRIPT.to_le_bytes()));
    a.extend(sub(b"DATA", &[1, 50, 0, 0, 0, 0, 0, 0]));
    a.extend(sub(b"INDX", &10i16.to_le_bytes()));
    a.extend(sub(b"QSDT", &[0]));
    a.extend(script_subs(&result10, &[QUEST_A, QUEST_B]));
    a.extend(sub(b"INDX", &20i16.to_le_bytes()));
    a.extend(sub(b"QSDT", &[1]));
    a.extend(condition(true, 20.0, GET_STAGE, [QUEST_B, 0], false));
    a.extend(sub(b"QSDT", &[0]));
    a.extend(condition(false, 99.0, GET_GLOBAL_VALUE, [GLOBAL, 0], true));
    a.extend(condition(
        false,
        1.0,
        GET_QUEST_RUNNING,
        [QUEST_B, 0],
        false,
    ));
    a.extend(script_subs(&call(STOP_QUEST, &[1], &[]), &[QUEST_A]));
    a.extend(sub(b"QSDT", &[0]));
    a.extend(condition(false, 99.0, GET_GLOBAL_VALUE, [GLOBAL, 0], false));
    a.extend(script_subs(&call(SET_STAGE, &[1], &[30]), &[QUEST_B]));

    a.extend(sub(b"QOBJ", &5i32.to_le_bytes()));
    a.extend(sub(b"NNAM", b"Finish up.\0"));

    let mut b = sub(b"EDID", b"QuestB\0");
    b.extend(sub(b"DATA", &[0, 50, 0, 0, 0, 0, 0, 0]));
    b.extend(sub(b"INDX", &20i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&call(SET_STAGE, &[1], &[20]), &[QUEST_A]));
    b.extend(sub(b"INDX", &30i16.to_le_bytes()));
    // Stage 40: shows objective 10 and completes objective 20.
    let mut result40 = call(SET_OBJECTIVE_DISPLAYED, &[1], &[10, 1]);
    result40.extend(call(SET_OBJECTIVE_COMPLETED, &[1], &[20, 1]));
    b.extend(sub(b"INDX", &40i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result40, &[QUEST_B]));
    // Stage 50: door.UnLock, parent.Enable, child.Disable (ignored),
    // crate.SetDestroyed 1, crate.Lock 25, crate.Disable.
    let mut result50 = call_on(1, UNLOCK, &[]);
    result50.extend(call_on(2, ENABLE, &[]));
    result50.extend(call_on(3, DISABLE, &[]));
    result50.extend(call_on(4, SET_DESTROYED, &[1]));
    result50.extend(call_on(4, LOCK, &[25]));
    result50.extend(call_on(4, DISABLE, &[]));
    b.extend(sub(b"INDX", &50i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(
        &result50,
        &[DOOR_REF, PARENT_REF, CHILD_REF, CRATE_REF],
    ));
    // Stage 70: fame bumps of sizes 1, 2 and 9, an infamy bump of size 2,
    // then 1 fame removed.
    let mut result70 = call(ADD_REPUTATION, &[1], &[1, 1]);
    result70.extend(call(ADD_REPUTATION, &[1], &[1, 2]));
    result70.extend(call(ADD_REPUTATION, &[1], &[1, 9]));
    result70.extend(call(ADD_REPUTATION, &[1], &[0, 2]));
    result70.extend(call(REMOVE_REPUTATION_EXACT, &[1], &[1, 1]));
    b.extend(sub(b"INDX", &70i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result70, &[REPUTATION]));
    // Stage 80: chest.AddItem caps 3, chest.AddItem list 2,
    // chest.RemoveItem key 5, chest.GetItemCount caps, crate.AddItem caps 1.
    let mut result80 = call_on_with(1, ADD_ITEM, 2, &[3]);
    result80.extend(call_on_with(1, ADD_ITEM, 4, &[2]));
    result80.extend(call_on_with(1, REMOVE_ITEM, 3, &[5]));
    result80.extend(call_on_with(1, GET_ITEM_COUNT, 2, &[]));
    result80.extend(call_on_with(5, ADD_ITEM, 2, &[1]));
    b.extend(sub(b"INDX", &80i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(
        &result80,
        &[CHEST_REF, CAPS, KEY, ITEM_LIST, CRATE_REF],
    ));
    // Stage 90: set chest.fTimer to 3, set crate.fTimer to 3 (the crate has
    // no script, which stops the result), chest.AddItem key 1 (not reached).
    let mut set_chest = b"r\x01\x00f\x01\x00".to_vec();
    set_chest.extend(expr(b" 3"));
    let mut set_crate = b"r\x02\x00f\x01\x00".to_vec();
    set_crate.extend(expr(b" 3"));
    let mut result90 = stmt(0x15, &set_chest);
    result90.extend(stmt(0x15, &set_crate));
    result90.extend(call_on_with(1, ADD_ITEM, 3, &[1]));
    b.extend(sub(b"INDX", &90i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result90, &[CHEST_REF, CRATE_REF, KEY]));
    // Stage 100: guard.RemoveFromFaction town, guard.AddToFaction gang 3,
    // chest.AddToFaction gang 1 (not an actor: nothing happens).
    let mut result100 = call_on_with(1, REMOVE_FROM_FACTION, 2, &[]);
    result100.extend(call_on_with(1, ADD_TO_FACTION, 3, &[3]));
    result100.extend(call_on_with(4, ADD_TO_FACTION, 3, &[1]));
    b.extend(sub(b"INDX", &100i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(
        &result100,
        &[GUARD_REF, TOWN_FACTION, GANG_FACTION, CHEST_REF],
    ));
    // Stage 110: AddFormToFormList list chestBase, twice.
    let mut result110 = call(ADD_FORM_TO_FORM_LIST, &[1, 2], &[]);
    result110.extend(call(ADD_FORM_TO_FORM_LIST, &[1, 2], &[]));
    b.extend(sub(b"INDX", &110i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result110, &[ITEM_LIST, CHEST_BASE]));
    // Stage 120: PlaySound sound 1, ApplyImageSpaceModifier blur.
    let mut result120 = call(PLAY_SOUND, &[1], &[1]);
    result120.extend(call(APPLY_IMAGE_SPACE_MODIFIER, &[2], &[]));
    b.extend(sub(b"INDX", &120i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result120, &[SOUND, BLUR]));
    // Stage 130: inB.MoveTo out2 1 2 3, then inB.SetPos 'Z' 50; and the
    // player moves to inA2.
    let mut result130 = call_on_with(1, MOVE_TO, 2, &[1, 2, 3]);
    result130.extend(call_on(1, SET_POS, &[b'Z' as i32, 50]));
    result130.extend(call(MOVE_TO, &[3], &[0, 0, 0]));
    b.extend(sub(b"INDX", &130i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result130, &[IN_B, OUT_2, IN_A2]));
    // Stage 140: guard.AddPerk perk 0, three times (the perk has two ranks).
    let mut result140 = call_on_with(1, ADD_PERK, 2, &[0]);
    result140.extend(call_on_with(1, ADD_PERK, 2, &[0]));
    result140.extend(call_on_with(1, ADD_PERK, 2, &[0]));
    b.extend(sub(b"INDX", &140i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[0]));
    b.extend(script_subs(&result140, &[GUARD_REF, TWO_RANK_PERK]));
    // Stage 60: its entry fails the quest.
    b.extend(sub(b"INDX", &60i16.to_le_bytes()));
    b.extend(sub(b"QSDT", &[2]));
    for objective in [10i32, 20] {
        b.extend(sub(b"QOBJ", &objective.to_le_bytes()));
        b.extend(sub(b"NNAM", b"Do the thing.\0"));
    }

    let mut glob = sub(b"EDID", b"SomeGlobal\0");
    glob.extend(sub(b"FNAM", b"f"));
    glob.extend(sub(b"FLTV", &5.0f32.to_le_bytes()));

    let mut hedr = 1.34f32.to_le_bytes().to_vec();
    hedr.extend_from_slice(&[0; 8]);
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    file.extend(record(b"GLOB", GLOBAL, &glob));
    file.extend(record(b"SCPT", SCRIPT, &scpt));
    file.extend(record(b"QUST", QUEST_A, &a));
    file.extend(record(b"QUST", QUEST_B, &b));
    let mut xloc = vec![50, 0, 0, 0];
    xloc.extend_from_slice(&[0; 16]);
    file.extend(record(b"REFR", DOOR_REF, &sub(b"XLOC", &xloc)));
    file.extend(flagged(
        b"REFR",
        fnv_esm::flags::INITIALLY_DISABLED,
        PARENT_REF,
        &[],
    ));
    let mut xesp = PARENT_REF.to_le_bytes().to_vec();
    xesp.extend_from_slice(&[1, 0, 0, 0]);
    file.extend(record(b"ACHR", CHILD_REF, &sub(b"XESP", &xesp)));
    file.extend(record(b"REFR", CRATE_REF, &[]));
    file.extend(record(
        b"REPU",
        REPUTATION,
        &sub(b"DATA", &4.0f32.to_le_bytes()),
    ));
    let mut cnto = CAPS.to_le_bytes().to_vec();
    cnto.extend_from_slice(&5i32.to_le_bytes());
    // The chest's base runs the script with `fTimer`.
    let mut cont = sub(b"SCRI", &SCRIPT.to_le_bytes());
    cont.extend(sub(b"CNTO", &cnto));
    file.extend(record(b"CONT", CHEST_BASE, &cont));
    file.extend(record(b"MISC", CAPS, &[]));
    file.extend(record(b"KEYM", KEY, &[]));
    let mut flst = sub(b"LNAM", &CAPS.to_le_bytes());
    flst.extend(sub(b"LNAM", &KEY.to_le_bytes()));
    file.extend(record(b"FLST", ITEM_LIST, &flst));
    // The chest is linked to the crate.
    let mut chest = sub(b"NAME", &CHEST_BASE.to_le_bytes());
    chest.extend(sub(b"XLKR", &CRATE_REF.to_le_bytes()));
    file.extend(record(b"REFR", CHEST_REF, &chest));
    // Caps lying in the world: a non-persistent reference to an item.
    file.extend(record(
        b"REFR",
        LOOSE_CAPS_REF,
        &sub(b"NAME", &CAPS.to_le_bytes()),
    ));
    // A guard: an NPC of rank 2 in the town faction, placed once.
    let mut snam = TOWN_FACTION.to_le_bytes().to_vec();
    snam.extend_from_slice(&[2, 0, 0, 0]);
    file.extend(record(b"NPC_", GUARD_BASE, &sub(b"SNAM", &snam)));
    file.extend(record(
        b"ACHR",
        GUARD_REF,
        &sub(b"NAME", &GUARD_BASE.to_le_bytes()),
    ));
    // A perk with two ranks (DATA: not a trait, level 2, 2 ranks, playable).
    file.extend(record(
        b"PERK",
        TWO_RANK_PERK,
        &sub(b"DATA", &[0, 2, 2, 1, 0]),
    ));
    file.extend(record(b"FACT", TOWN_FACTION, &[]));
    // The gang has a relation with the town: disposition -20, neutral
    // (XNAM: faction, modifier, combat reaction).
    let mut xnam = TOWN_FACTION.to_le_bytes().to_vec();
    xnam.extend_from_slice(&(-20i32).to_le_bytes());
    xnam.extend_from_slice(&0u32.to_le_bytes());
    file.extend(record(b"FACT", GANG_FACTION, &sub(b"XNAM", &xnam)));
    // The plugin sets the size-2 bump; the size-1 bump is the executable's.
    let mut gmst = sub(b"EDID", b"fReputationBumpMinor\0");
    gmst.extend(sub(b"DATA", &2.5f32.to_le_bytes()));
    file.extend(record(b"GMST", 0x890, &gmst));
    // Two vault interiors, an empty cell named with their common prefix,
    // and a worldspace with two exterior cells.
    let mut a_refs = placed(IN_A1, [0.0; 3]);
    a_refs.extend(placed(IN_A2, [3.0, 4.0, 0.0]));
    let mut interiors = cell(VAULT_A, b"Vault21a\0", &a_refs);
    interiors.extend(cell(VAULT_B, b"Vault21b\0", &placed(IN_B, [0.0; 3])));
    interiors.extend(cell(VAULT, b"vault21\0", &[]));
    file.extend(group(
        u32::from_le_bytes(*b"CELL"),
        0,
        &group(0, 2, &group(0, 3, &interiors)),
    ));
    let mut fields = cell(FIELD_1, b"Field1\0", &placed(OUT_1, [0.0; 3]));
    fields.extend(cell(
        FIELD_2,
        b"Field2\0",
        &placed(OUT_2, [0.0, 300.0, 400.0]),
    ));
    let mut world = record(b"WRLD", WORLD, &sub(b"EDID", b"Wasteland\0"));
    world.extend(group(WORLD, 1, &fields));
    file.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    let mut lo = LoadOrder::new();
    lo.add("Game.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    lo
}

const A: GlobalFormId = GlobalFormId(QUEST_A);
const B: GlobalFormId = GlobalFormId(QUEST_B);

#[test]
fn starts_from_the_authored_state() {
    let (lo, t) = (load_order(), tables());
    let g = Game::new(&lo, &t).unwrap();
    assert_eq!(g.quest_count(), 2);
    assert_eq!(g.command_count(), 42, "every named command the table has");
    assert_eq!(g.global_value(GlobalFormId(GLOBAL)), Some(5.0));
    let (a, b) = (g.quest(A).unwrap(), g.quest(B).unwrap());
    assert!(a.running && !b.running, "only A starts enabled");
    assert_eq!((a.stage, a.locals.get(1)), (0, Some(0.0)));
    assert!(!a.stage_done(10));
}

#[test]
fn a_quest_script_drives_a_chain_of_stages() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let game_mode = block_type(&t, "GameMode").unwrap();
    assert_eq!(g.run_quest_blocks(A, game_mode), Some(Outcome::Finished));
    assert_eq!(g.run_quest_blocks(B, game_mode), None, "B has no script");

    // GameMode: fTimer 0 -> 1, then SetStage A 10, whose result sets
    // A.fTimer to 7 (the running instance's own variable) and sets B 20,
    // whose result sets A 20.
    let a = g.quest(A).unwrap();
    assert_eq!(a.locals.get(1), Some(7.0));
    assert!(a.stage_done(10) && a.stage_done(20));
    assert_eq!(a.stage, 20);
    // A 20, entry 0: GetStage B >= 20 held, so the quest completed.
    assert!(a.completed && !a.failed);
    // Entry 1: (global == 99) or (B running): the second held, so its
    // result stopped A. Entry 2 (global == 99) did not hold.
    assert!(!a.running);
    let b = g.quest(B).unwrap();
    assert!(b.running, "setting a stage started B");
    assert_eq!((b.stage, b.stage_done(30)), (20, false));
    assert_eq!(g.missing, BTreeMap::from([(UNKNOWN, 1)]));
    assert!(g.missing_conditions.is_empty());
}

#[test]
fn stage_rules() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    assert!(!g.set_stage(A, 15), "undefined stage");
    assert!(!g.set_stage(GlobalFormId(0x999), 10), "unknown quest");
    assert_eq!(g.quest(A).unwrap().stage, 0);

    // With the global at 99, A 20's last entry also runs: SetStage B 30.
    assert!(g.set_global_value(GlobalFormId(GLOBAL), 99.0));
    assert!(g.set_stage(A, 20));
    let b = g.quest(B).unwrap();
    assert_eq!(
        (b.stage, b.stage_done(30), b.stage_done(20)),
        (30, true, false)
    );
    // GetStage B was 0 when entry 0 was checked: not completed.
    assert!(!g.quest(A).unwrap().completed);

    // The current stage never goes down, and a logged entry is not logged
    // again: B stays stopped after being stopped by hand.
    assert!(g.set_stage(A, 10));
    assert_eq!(g.quest(A).unwrap().stage, 20);
    assert!(g.stop_quest(B));
    assert!(g.set_stage(A, 20));
    // Entry 0 is logged now (B is at 30), completing A; entries 1 and 2
    // were logged before and do not run again (no second SetStage B 30,
    // which would have restarted B).
    assert!(g.quest(A).unwrap().completed);
    assert!(!g.quest(B).unwrap().running);
}

#[test]
fn condition_groups() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let parse = |bytes: Vec<u8>| -> Vec<Condition> {
        let mut hedr = 1.34f32.to_le_bytes().to_vec();
        hedr.extend_from_slice(&[0; 8]);
        let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
        file.extend(record(b"QUST", 0x900, &bytes));
        let mut lo = LoadOrder::new();
        lo.add("C.esm", Plugin::from_bytes(file).unwrap()).unwrap();
        let p = lo.plugin(0).unwrap();
        let mut out = Vec::new();
        p.plugin
            .for_each_record(|_, r| {
                out = Quest::parse(r, p)?.conditions;
                Ok(())
            })
            .unwrap();
        out
    };
    let global_is = |v: f32, or_next| condition(false, v, GET_GLOBAL_VALUE, [GLOBAL, 0], or_next);
    let mut check = |parts: Vec<Vec<u8>>| g.conditions_hold(0, None, &parse(parts.concat()));
    assert!(check(vec![]));
    assert!(check(vec![global_is(5.0, false)]));
    assert!(!check(vec![global_is(5.0, false), global_is(6.0, false)]));
    // (false or true) and true
    assert!(check(vec![
        global_is(6.0, true),
        global_is(5.0, false),
        global_is(5.0, false)
    ]));
    // true and (false or false)
    assert!(!check(vec![
        global_is(5.0, false),
        global_is(6.0, true),
        global_is(7.0, false)
    ]));
    // A trailing "or" closes its group at the end of the list.
    assert!(check(vec![global_is(6.0, true), global_is(5.0, true)]));
    // An unimplemented function reads 0 and is counted.
    assert!(check(vec![condition(false, 0.0, UNKNOWN, [0, 0], false)]));
    assert_eq!(g.missing_conditions, BTreeMap::from([(7, 1)]));
}

#[test]
fn objectives() {
    use ObjectiveState::*;
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let state = |g: &Game<'_>, i| g.quest(B).unwrap().objective(i);
    assert_eq!(
        (state(&g, 10), state(&g, 20), state(&g, 30)),
        (Some(Dormant), Some(Dormant), None)
    );

    // Through scripts: B 40 shows objective 10 (starting B) and completes 20.
    assert!(g.stop_quest(B) && g.set_stage(B, 40));
    assert_eq!(
        (state(&g, 10), state(&g, 20)),
        (Some(Displayed), Some(Completed))
    );
    assert!(g.quest(B).unwrap().running);

    // Completing a displayed objective keeps it displayed.
    assert!(g.set_objective_completed(B, 10, true));
    assert_eq!(state(&g, 10), Some(CompletedDisplayed));
    // "Displaying" a completed, hidden objective makes it plain displayed.
    assert!(g.set_objective_displayed(B, 20, true));
    assert_eq!(state(&g, 20), Some(Displayed));
    // Un-setting completion (or display) makes it dormant.
    assert!(g.set_objective_completed(B, 10, false));
    assert_eq!(state(&g, 10), Some(Dormant));
    assert!(!g.set_objective_displayed(B, 30, true), "no such objective");

    assert!(g.complete_all_objectives(B));
    assert_eq!(
        (state(&g, 10), state(&g, 20)),
        (Some(Completed), Some(CompletedDisplayed))
    );

    // Once the quest is completed, scripts cannot change objectives.
    let mut g = Game::new(&lo, &t).unwrap();
    assert!(
        g.set_stage(B, 20),
        "B 20 sets A 20, completing A (B is at 20)"
    );
    assert!(g.quest(A).unwrap().completed);
    assert!(g.set_objective_displayed(A, 5, true));
    assert_eq!(g.quest(A).unwrap().objective(5), Some(Dormant));
    // ...except by completing all of them.
    assert!(g.complete_all_objectives(A));
    assert_eq!(g.quest(A).unwrap().objective(5), Some(Completed));

    // The quest-variable condition reads a quest script's variable.
    assert!(g.set_stage(A, 10), "its result sets A.fTimer to 7");
    let hedr = {
        let mut h = 1.34f32.to_le_bytes().to_vec();
        h.extend_from_slice(&[0; 8]);
        h
    };
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    file.extend(record(
        b"QUST",
        0x900,
        &condition(false, 7.0, GET_QUEST_VARIABLE, [QUEST_A, 1], false),
    ));
    let mut other = LoadOrder::new();
    other
        .add("C.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    let p = other.plugin(0).unwrap();
    let mut conditions = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            conditions = Quest::parse(r, p)?.conditions;
            Ok(())
        })
        .unwrap();
    assert!(g.conditions_hold(0, None, &conditions));
    assert!(g.missing_conditions.is_empty());
}

#[test]
fn references() {
    use crate::references::Lock;
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (door, parent, child, crate_) = (
        GlobalFormId(DOOR_REF),
        GlobalFormId(PARENT_REF),
        GlobalFormId(CHILD_REF),
        GlobalFormId(CRATE_REF),
    );
    let lock = |g: &mut Game<'_>, id| g.reference(id).unwrap().lock;
    let locked = |level| Lock {
        level,
        locked: true,
        key: None,
        leveled: false,
    };

    // From the records: a lock starts locked; the opposite child of a
    // disabled parent is enabled.
    assert_eq!(lock(&mut g, door), Some(locked(50)));
    assert_eq!(g.is_disabled(parent), Some(true));
    assert_eq!(g.is_disabled(child), Some(false));
    assert_eq!(
        (g.is_disabled(crate_), lock(&mut g, crate_)),
        (Some(false), None)
    );
    assert!(g.reference(A).is_none(), "a quest is not a reference");
    assert_eq!(g.is_disabled(GlobalFormId(0xDEAD)), None);

    assert!(g.set_stage(B, 50));
    assert_eq!(
        lock(&mut g, door),
        Some(Lock {
            locked: false,
            ..locked(50)
        }),
        "unlocked, level kept"
    );
    // The child follows its parent; Disable on the child itself was ignored.
    assert_eq!(g.is_disabled(parent), Some(false));
    assert_eq!(g.is_disabled(child), Some(true));
    assert!(!g.set_enabled(child, true));
    // Lock creates a lock; level 0 keeps the level and locks again.
    assert_eq!(lock(&mut g, crate_), Some(locked(25)));
    assert!(g.unlock(crate_) && g.lock(crate_, 0));
    assert_eq!(lock(&mut g, crate_), Some(locked(25)));
    assert!(g.reference(crate_).unwrap().destroyed);
    assert_eq!(g.is_disabled(crate_), Some(true));
    // Unlock does not give a lock to a reference without one.
    assert!(g.unlock(parent));
    assert_eq!(lock(&mut g, parent), None);
    assert!(g.missing.is_empty());
}

#[test]
fn resetting_and_choosing_the_active_quest() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    // B does not start enabled; its stage 130 runs a script and leaves it
    // with a stage done.
    assert!(g.set_stage(B, 130));
    assert!(g.quest(B).unwrap().stage_done(130));
    g.complete_quest(B);
    assert!(g.reset_quest(B));
    let b = g.quest(B).unwrap();
    assert!(!b.stage_done(130) && b.stage == 0);
    assert!(!b.running && !b.completed && !b.failed);
    // A starts enabled, so it runs again after a reset.
    g.stop_quest(A);
    assert!(g.reset_quest(A) && g.quest(A).unwrap().running);
    assert!(!g.reset_quest(GlobalFormId(0xFFFF)));

    assert_eq!(g.active_quest(), None);
    g.force_active_quest(B);
    assert_eq!(g.active_quest(), Some(B));
}

#[test]
fn faction_relations_change_as_scripts_say() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (town, gang) = (GlobalFormId(TOWN_FACTION), GlobalFormId(GANG_FACTION));
    assert_eq!(
        (g.fight_reaction(town, gang), g.fight_reaction(gang, town)),
        (0, 0)
    );
    // Allies, the town a friend.
    g.set_fight_reaction(town, gang, 3);
    g.set_fight_reaction(gang, town, 2);
    assert_eq!(
        (g.fight_reaction(town, gang), g.fight_reaction(gang, town)),
        (3, 2)
    );
    // Neutral again: the gang's own relation stays (with its modifier);
    // the town's added one is set to neutral.
    g.set_fight_reaction(gang, town, 0);
    g.set_fight_reaction(town, gang, 0);
    assert_eq!(g.fight_reaction(gang, town), 0);
    assert_eq!(g.faction_relations[&gang], [(town, -20, 0)]);
    assert_eq!(g.faction_relations[&town], [(gang, 0, 0)]);
    // A neutral reaction is not added where there was none.
    g.set_fight_reaction(town, GlobalFormId(0x1234), 0);
    assert_eq!(g.faction_relations[&town].len(), 1);
}

#[test]
fn completing_and_failing() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    assert!(g.set_stage(B, 60));
    let b = g.quest(B).unwrap();
    assert!(b.failed && b.completed, "a failed quest is also completed");

    let mut g = Game::new(&lo, &t).unwrap();
    assert!(g.complete_quest(B) && g.set_stage(B, 60));
    let b = g.quest(B).unwrap();
    assert!(b.completed && !b.failed, "a completed quest cannot fail");

    assert_eq!(g.quest(A).unwrap().delay, Some(0.0), "from the record");
    assert!(g.set_quest_delay(A, 0.5));
    assert_eq!(g.quest(A).unwrap().delay, Some(0.5));
    assert!(!g.complete_quest(GlobalFormId(0xDEAD)));
}

#[test]
fn reputation() {
    use crate::reputation::Standing;
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let rep = GlobalFormId(REPUTATION);
    let values = |g: &Game<'_>| {
        let r = g.reputation(rep).unwrap();
        (r.fame, r.infamy)
    };
    assert_eq!(
        (g.reputation(rep).unwrap().max, values(&g)),
        (4.0, (0.0, 0.0))
    );
    assert_eq!(g.reputation_bump(1), Some(1.0));
    assert_eq!(g.reputation_bump(2), Some(2.5), "from the plugin's setting");
    assert_eq!((g.reputation_bump(3), g.reputation_bump(0)), (None, None));

    // Fame +1 +2.5, size 9 ignored; infamy +2.5; fame -1.
    assert!(g.set_stage(B, 70));
    assert_eq!(values(&g), (2.5, 2.5));
    assert!(g.missing.is_empty());

    // Adding stops at the maximum and removing at zero.
    assert!(g.add_reputation(rep, Standing::Fame, 10.0));
    assert!(g.remove_reputation(rep, Standing::Infamy, 10.0));
    assert_eq!(values(&g), (4.0, 0.0));
    // Each only checks its own limit.
    assert!(g.add_reputation(rep, Standing::Infamy, -1.0));
    assert_eq!(values(&g), (4.0, -1.0));
    assert!(!g.add_reputation(GlobalFormId(0xDEAD), Standing::Fame, 1.0));
}

#[test]
fn inventories() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (chest, caps, key) = (
        GlobalFormId(CHEST_REF),
        GlobalFormId(CAPS),
        GlobalFormId(KEY),
    );
    assert_eq!(
        g.item_count(chest, caps),
        Some(5),
        "from the base container"
    );
    assert_eq!(g.item_count(chest, key), Some(0));
    assert_eq!(
        g.item_count(GlobalFormId(CRATE_REF), caps),
        None,
        "a reference without a container base holds nothing"
    );

    // Caps 5 + 3 + 2 (list); key 0 + 2 (list) - 5, stopping at what is held.
    assert!(g.set_stage(B, 80));
    assert_eq!(g.item_count(chest, caps), Some(10));
    assert_eq!(g.item_count(chest, key), Some(0));
    assert!(g.missing.is_empty() && g.halts.is_empty());

    assert_eq!(g.remove_item(chest, caps, 4), 4);
    assert_eq!(g.remove_item(chest, caps, 100), 6);
    assert_eq!(g.remove_item(chest, caps, -3), 0);
    assert!(g.add_item(chest, key, 0) && g.add_item(chest, key, -2));
    assert_eq!(g.item_count(chest, key), Some(0));
    assert!(!g.add_item(GlobalFormId(CRATE_REF), caps, 1));
    // The player's reference exists without a record; here its base NPC
    // is not in the plugin, so it holds nothing.
    assert_eq!(g.is_disabled(PLAYER_REF), Some(false));
    assert_eq!(g.item_count(PLAYER_REF, caps), None);
}

#[test]
fn conditions_run_on_references() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let parse = |bytes: Vec<u8>| {
        let hedr = {
            let mut h = 1.34f32.to_le_bytes().to_vec();
            h.extend_from_slice(&[0; 8]);
            h
        };
        let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
        file.extend(record(b"QUST", 0x900, &bytes));
        let mut lo = LoadOrder::new();
        lo.add("C.esm", Plugin::from_bytes(file).unwrap()).unwrap();
        let p = lo.plugin(0).unwrap();
        let mut out = Vec::new();
        p.plugin
            .for_each_record(|_, r| {
                out = Quest::parse(r, p)?.conditions;
                Ok(())
            })
            .unwrap();
        out
    };
    // On the named reference: the chest holds 5 caps.
    let named = parse(condition_on(CHEST_REF, 5.0, GET_ITEM_COUNT, CAPS));
    assert!(g.conditions_hold(0, None, &named));
    assert!(g.conditions_hold(0, Some(GlobalFormId(CRATE_REF)), &named));
    // On the subject: only the chest passes.
    let on_subject = parse(condition(false, 5.0, GET_ITEM_COUNT, [CAPS, 0], false));
    assert!(g.conditions_hold(0, Some(GlobalFormId(CHEST_REF)), &on_subject));
    assert!(!g.conditions_hold(0, Some(GlobalFormId(CRATE_REF)), &on_subject));
    assert!(!g.conditions_hold(0, None, &on_subject));
    // Identity: the chest places the chest object and is itself.
    let is_chest = parse(condition(false, 1.0, GET_IS_ID, [CHEST_BASE, 0], false));
    assert!(g.conditions_hold(0, Some(GlobalFormId(CHEST_REF)), &is_chest));
    assert!(!g.conditions_hold(0, Some(GlobalFormId(CRATE_REF)), &is_chest));
    let is_self = parse(condition(
        false,
        1.0,
        GET_IS_REFERENCE,
        [CHEST_REF, 0],
        false,
    ));
    assert!(g.conditions_hold(0, Some(GlobalFormId(CHEST_REF)), &is_self));
    assert!(!g.conditions_hold(0, Some(GlobalFormId(CRATE_REF)), &is_self));
    assert!(g.missing_conditions.is_empty());
}

#[test]
fn reference_script_variables() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (chest, crate_) = (GlobalFormId(CHEST_REF), GlobalFormId(CRATE_REF));
    assert_eq!(g.script_locals(chest).unwrap().get(1), Some(0.0));
    assert!(g.script_locals(crate_).is_none(), "its base has no script");

    assert!(g.set_stage(B, 90));
    assert_eq!(g.script_locals(chest).unwrap().get(1), Some(3.0));
    assert_eq!(g.halts.len(), 1, "writing a variable the crate lacks");
    assert_eq!(g.item_count(chest, GlobalFormId(KEY)), Some(0));

    // The condition function reads references' and quests' variables.
    let hedr = {
        let mut h = 1.34f32.to_le_bytes().to_vec();
        h.extend_from_slice(&[0; 8]);
        h
    };
    let mut ctda = condition(false, 3.0, GET_SCRIPT_VARIABLE, [CHEST_REF, 1], false);
    ctda.extend(condition(
        false,
        0.0,
        GET_SCRIPT_VARIABLE,
        [QUEST_A, 1],
        false,
    ));
    ctda.extend(condition(
        false,
        0.0,
        GET_SCRIPT_VARIABLE,
        [CRATE_REF, 1],
        false,
    ));
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    file.extend(record(b"QUST", 0x900, &ctda));
    let mut other = LoadOrder::new();
    other
        .add("C.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    let p = other.plugin(0).unwrap();
    let mut conditions = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            conditions = Quest::parse(r, p)?.conditions;
            Ok(())
        })
        .unwrap();
    assert_eq!(conditions.len(), 3);
    assert!(g.conditions_hold(0, None, &conditions));
    assert!(g.missing_conditions.is_empty());
}

#[test]
fn factions() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (guard, town, gang) = (
        GlobalFormId(GUARD_REF),
        GlobalFormId(TOWN_FACTION),
        GlobalFormId(GANG_FACTION),
    );
    let rank = |g: &mut Game<'_>, f| g.actor(guard).unwrap().faction_rank(f);
    assert_eq!((rank(&mut g, town), rank(&mut g, gang)), (Some(2), None));
    assert!(g.actor(GlobalFormId(CHEST_REF)).is_none(), "not an actor");

    assert!(g.set_stage(B, 100));
    assert_eq!((rank(&mut g, town), rank(&mut g, gang)), (None, Some(3)));
    assert!(g.missing.is_empty() && g.halts.is_empty());
    // Adding again changes the rank.
    assert!(g.add_to_faction(guard, gang, 0));
    assert_eq!(g.actor(guard).unwrap().factions, [(gang, 0)]);

    // As conditions on the guard: rank 0 in the gang, -1 in the town; and
    // -1 for a reference that is not an actor.
    let hedr = {
        let mut h = 1.34f32.to_le_bytes().to_vec();
        h.extend_from_slice(&[0; 8]);
        h
    };
    let mut ctda = condition(false, 0.0, GET_FACTION_RANK, [GANG_FACTION, 0], false);
    ctda.extend(condition(
        false,
        -1.0,
        GET_FACTION_RANK,
        [TOWN_FACTION, 0],
        false,
    ));
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    file.extend(record(b"QUST", 0x900, &ctda));
    let mut other = LoadOrder::new();
    other
        .add("C.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    let p = other.plugin(0).unwrap();
    let mut conditions = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            conditions = Quest::parse(r, p)?.conditions;
            Ok(())
        })
        .unwrap();
    assert!(g.conditions_hold(0, Some(guard), &conditions));
    assert!(!g.conditions_hold(0, Some(GlobalFormId(CHEST_REF)), &conditions));
    assert!(g.conditions_hold(0, Some(GlobalFormId(CHEST_REF)), &conditions[1..]));
}

#[test]
fn quest_scripts_run_on_their_delay() {
    use crate::schedule::initial_countdown;
    assert_eq!(initial_countdown(0, 5.0), 5.0);
    assert_eq!(initial_countdown(1, 5.0), 2.5);
    assert_eq!(initial_countdown(2, 5.0), 1.25);
    assert_eq!(initial_countdown(3, 5.0), 3.75);
    assert_eq!(
        initial_countdown(256, 5.0),
        5.0,
        "only the low 8 bits count"
    );

    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let timer = |g: &Game<'_>| g.quest(A).unwrap().locals.get(1).unwrap();
    assert_eq!(g.default_quest_delay(), 5.0);
    assert_eq!(g.quest(A).unwrap().countdown, 5.0, "the first quest script");

    // Four seconds pass without a run; the fifth brings one.
    for _ in 0..4 {
        assert_eq!(g.tick(1.0), 0);
    }
    assert_eq!((timer(&g), g.quest(A).unwrap().seconds_passed), (0.0, 4.0));
    assert_eq!(g.seconds_passed(), 1.0, "outside quest scripts: the frame");
    assert_eq!(g.tick(1.0), 1);
    let a = g.quest(A).unwrap();
    // The run added 1, then its `SetStage A 10` result set the timer to 7.
    assert_eq!((timer(&g), a.countdown, a.seconds_passed), (7.0, 5.0, 0.0));

    // The chain of stage results also stopped quest A; start it again.
    assert!(!a.running && g.start_quest(A));

    // A quest delay replaces the default from the next run on.
    assert!(g.set_quest_delay(A, 0.5));
    assert_eq!(g.tick(5.0), 1);
    assert_eq!(g.quest(A).unwrap().countdown, 0.5);
    assert_eq!((g.tick(0.25), g.tick(0.25)), (0, 1));
    assert_eq!(timer(&g), 9.0);

    // A stopped quest's script does not run, and its countdown waits.
    assert!(g.stop_quest(A));
    assert_eq!(g.tick(10.0), 0);
    assert_eq!((timer(&g), g.quest(A).unwrap().countdown), (9.0, 0.5));
}

#[test]
fn form_lists_links_and_random_numbers() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (list, chest, loose) = (
        GlobalFormId(ITEM_LIST),
        GlobalFormId(CHEST_REF),
        GlobalFormId(LOOSE_CAPS_REF),
    );
    let (caps, key, chest_base) = (
        GlobalFormId(CAPS),
        GlobalFormId(KEY),
        GlobalFormId(CHEST_BASE),
    );
    assert_eq!(g.form_list(list).unwrap(), &[caps, key]);
    assert!(g.form_list(caps).is_none(), "not a form list");

    // Added once, at the head.
    assert!(g.set_stage(B, 110));
    assert_eq!(g.form_list(list).unwrap(), &[chest_base, caps, key]);
    assert!(g.missing.is_empty() && g.halts.is_empty());
    // List arguments of the item commands see the list as it is now.
    assert!(matches!(g.items(list), crate::inventory::Items::List(l) if l.len() == 3));

    // IsInList as a condition: the chest's base is in the list now, the
    // crate (no base) is not; the loose caps' base is.
    let hedr = {
        let mut h = 1.34f32.to_le_bytes().to_vec();
        h.extend_from_slice(&[0; 8]);
        h
    };
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    file.extend(record(
        b"QUST",
        0x900,
        &condition(false, 1.0, IS_IN_LIST, [ITEM_LIST, 0], false),
    ));
    let mut other = LoadOrder::new();
    other
        .add("C.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    let p = other.plugin(0).unwrap();
    let mut conditions = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            conditions = Quest::parse(r, p)?.conditions;
            Ok(())
        })
        .unwrap();
    assert!(g.conditions_hold(0, Some(chest), &conditions));
    assert!(g.conditions_hold(0, Some(loose), &conditions));
    assert!(!g.conditions_hold(0, Some(GlobalFormId(CRATE_REF)), &conditions));

    // Links, and GetSelf's quirk for loose items.
    assert_eq!(
        g.reference(chest).unwrap().linked,
        Some(GlobalFormId(CRATE_REF))
    );
    assert_eq!(g.reference(loose).unwrap().linked, None);
    assert_eq!(
        g.self_reference(chest),
        Some(chest),
        "a container is not an item"
    );
    assert_eq!(g.self_reference(loose), None, "a non-persistent item");
    assert_eq!(g.self_reference(PLAYER_REF), Some(PLAYER_REF));

    // Random percentages stay in range, vary, and repeat for a seed.
    g.seed_random(7);
    let rolls: Vec<u32> = (0..1000).map(|_| g.random_below(100)).collect();
    assert!(rolls.iter().all(|r| *r < 100));
    assert!(rolls.iter().any(|r| *r < 10) && rolls.iter().any(|r| *r >= 90));
    g.seed_random(7);
    assert!((0..1000).map(|_| g.random_below(100)).eq(rolls));
    assert_eq!(g.random_below(0), 0);
}

#[test]
fn presentation_requests_become_events() {
    use crate::events::{Event, MAX_PENDING_EVENTS};
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    assert!(g.set_stage(B, 120));
    assert_eq!(
        g.pending_events(),
        [
            Event::Sound {
                sound: GlobalFormId(SOUND),
                system: true
            },
            Event::ImageSpaceModifier {
                modifier: GlobalFormId(BLUR),
                strength: 1.0
            },
        ]
    );
    assert_eq!(g.drain_events().count(), 2);
    assert!(g.pending_events().is_empty());

    // Left untaken, the queue stops at its limit and counts the rest.
    for _ in 0..MAX_PENDING_EVENTS + 3 {
        g.emit(Event::ImageSpaceModifierRemoved {
            modifier: GlobalFormId(BLUR),
        });
    }
    assert_eq!(
        (g.pending_events().len(), g.dropped_events()),
        (MAX_PENDING_EVENTS, 3)
    );
}

#[test]
fn locations() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    assert_eq!(g.cell_of(id(IN_A1)), Some(id(VAULT_A)));
    assert_eq!(g.cell_of(id(CHEST_REF)), None, "not in any cell group");
    assert_eq!(g.worldspace_of(id(FIELD_2)), Some(id(WORLD)));
    assert_eq!(g.worldspace_of(id(VAULT_A)), None);

    // Same interior; different interiors; across exterior cells of one
    // worldspace; interior to exterior; no cell at all.
    assert_eq!(g.distance(id(IN_A1), id(IN_A2)), Some(5.0));
    assert_eq!(g.distance(id(IN_A1), id(IN_B)), Some(f32::MAX));
    assert_eq!(g.distance(id(OUT_1), id(OUT_2)), Some(500.0));
    assert_eq!(g.distance(id(OUT_1), id(IN_A1)), Some(f32::MAX));
    assert_eq!(g.distance(id(CHEST_REF), id(CRATE_REF)), Some(f32::MAX));
    assert_eq!(g.distance(id(IN_A1), id(QUEST_A)), None, "not a reference");
    // A disabled target is still measured.
    assert!(g.set_enabled(id(IN_A2), false));
    assert_eq!(g.distance(id(IN_A1), id(IN_A2)), Some(5.0));

    assert!(g.in_same_cell(id(IN_A1), id(IN_A2)));
    assert!(!g.in_same_cell(id(IN_A1), id(IN_B)));
    assert!(!g.in_same_cell(id(CHEST_REF), id(CRATE_REF)), "no cells");
    assert!(g.in_worldspace(id(OUT_2), id(WORLD)));
    assert!(!g.in_worldspace(id(IN_A1), id(WORLD)));

    // GetInCell compares EditorID prefixes, ignoring case.
    assert!(g.in_cell(id(IN_A1), id(VAULT)) && g.in_cell(id(IN_B), id(VAULT)));
    assert!(g.in_cell(id(IN_A1), id(VAULT_A)) && !g.in_cell(id(IN_A1), id(VAULT_B)));
    assert!(!g.in_cell(id(OUT_1), id(VAULT)) && !g.in_cell(id(CHEST_REF), id(VAULT)));
}

#[test]
fn moving_references() {
    use crate::location::Axis;
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    assert_eq!(g.distance(id(IN_B), id(OUT_2)), Some(f32::MAX));
    assert!(g.set_stage(B, 130));
    assert!(g.missing.is_empty() && g.halts.is_empty());

    // Moved next to the target, into its cell; then lifted to Z 50.
    let moved = g.reference(id(IN_B)).unwrap().clone();
    assert_eq!(moved.position, [1.0, 302.0, 50.0]);
    assert_eq!(moved.cell, Some(id(FIELD_2)));
    assert!(g.in_worldspace(id(IN_B), id(WORLD)));
    assert_eq!(
        g.distance(id(IN_B), id(OUT_2)),
        Some((1.0f32 + 4.0 + 350.0 * 350.0).sqrt())
    );

    // The result script ran on the player, who is now in the vault.
    assert_eq!(g.cell_of(PLAYER_REF), Some(id(VAULT_A)));
    assert_eq!(g.distance(PLAYER_REF, id(IN_A1)), Some(5.0));

    assert_eq!(Axis::from_script(b'y' as i32), Some(Axis::Y));
    assert_eq!(Axis::from_script(b'W' as i32), None);
    assert!(g.set_position(id(IN_A1), Axis::X, -2.0));
    assert_eq!(g.reference(id(IN_A1)).unwrap().position, [-2.0, 0.0, 0.0]);
    assert!(
        !g.move_to(id(IN_A1), id(QUEST_A), [0.0; 3]),
        "not a reference"
    );
}

#[test]
fn perks() {
    let (lo, t) = (load_order(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let (guard, perk) = (GlobalFormId(GUARD_REF), GlobalFormId(TWO_RANK_PERK));
    assert_eq!(g.perk_rank(guard, perk, false), 0);

    // Three AddPerk calls stop at the perk's two ranks.
    assert!(g.set_stage(B, 140));
    assert_eq!(g.perk_rank(guard, perk, false), 2);
    assert_eq!(g.add_perk(guard, perk, false), Some(2));
    assert!(g.missing.is_empty() && g.halts.is_empty());

    // The alternate list is separate.
    assert_eq!(g.perk_rank(guard, perk, true), 0);
    assert_eq!(g.add_perk(guard, perk, true), Some(1));
    assert_eq!(
        (
            g.perk_rank(guard, perk, true),
            g.perk_rank(guard, perk, false)
        ),
        (1, 2)
    );

    assert_eq!(
        g.add_perk(GlobalFormId(CHEST_REF), perk, false),
        None,
        "not an actor"
    );
    assert_eq!(
        g.add_perk(guard, GlobalFormId(CAPS), false),
        None,
        "not a perk"
    );
    assert_eq!(g.perk_rank(GlobalFormId(CHEST_REF), perk, false), 0);

    // HasPerk as a condition on the guard.
    let hedr = {
        let mut h = 1.34f32.to_le_bytes().to_vec();
        h.extend_from_slice(&[0; 8]);
        h
    };
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    file.extend(record(
        b"QUST",
        0x900,
        &condition(false, 1.0, HAS_PERK, [TWO_RANK_PERK, 0], false),
    ));
    let mut other = LoadOrder::new();
    other
        .add("C.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    let p = other.plugin(0).unwrap();
    let mut conditions = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            conditions = Quest::parse(r, p)?.conditions;
            Ok(())
        })
        .unwrap();
    assert!(g.conditions_hold(0, Some(guard), &conditions));
    assert!(!g.conditions_hold(0, Some(GlobalFormId(CHEST_REF)), &conditions));
}

// Forms of the activation world.
const SWITCH: u32 = 0xB10;
const POLITE: u32 = 0xB11;
const RELAY: u32 = 0xB12;
const LOOPER: u32 = 0xB13;
const BOX: u32 = 0xB14;
const HATCH: u32 = 0xBE1;
const PORTAL: u32 = 0xBE2;
const GATE: u32 = 0xB15;
const GATE_KEY: u32 = 0xB16;
const OFF_SWITCH: u32 = 0xB17;
const TICKER: u32 = 0xB18;
const OFF_TICKER: u32 = 0xB19;
const VICTIM: u32 = 0xB40;
const CORPSE: u32 = 0xB41;
const ESSENTIAL: u32 = 0xB42;
const MORTAL_BASE: u32 = 0xB30;
const ASSASSIN: u32 = 0xB43;
const STAT_MAN: u32 = 0xB44;
const AUTO_MAN: u32 = 0xB45;
const TRAINER: u32 = 0xB46;

/// A world for activation: scripted activators whose scripts have the
/// variables `count`, `byPlayer` and `who`, each with one `OnActivate`
/// block that first counts (`set count to count + 1`), then:
///
/// * the switch: `set byPlayer to IsActionRef player`,
///   `set who to GetActionRef`;
/// * the polite one: `Activate` (lets the default activation happen);
/// * the relay: `Polite.Activate player 1` (a full activation of the
///   polite one);
/// * the looper: `Activate player 1` on itself, forever if allowed.
///
/// Also a box without a script, a gate locked with a key, a switch that
/// starts disabled, and two tickers (one disabled) whose script counts in
/// a `GameMode` block. All are in the cell `Lab`.
fn activation_world() -> LoadOrder {
    let hedr = {
        let mut h = 1.34f32.to_le_bytes().to_vec();
        h.extend_from_slice(&[0; 8]);
        h
    };
    let mut file = record(b"TES4", 0, &sub(b"HEDR", &hedr));
    let count = {
        let mut set = b"f\x01\x00".to_vec();
        set.extend(expr(b" f\x01\x00 1 +"));
        stmt(0x15, &set)
    };
    let block_of = |kind: u8, body: &[u8]| {
        let mut code = stmt(0x10, &[kind, 0, 0, 0, 0, 0]);
        code.extend(&count);
        code.extend_from_slice(body);
        code.extend(stmt(0x11, &[]));
        code
    };
    let block = |body: &[u8]| block_of(1, body);
    let switch = {
        let mut by_player = b"f\x02\x00".to_vec();
        let mut call = b" X".to_vec();
        call.extend_from_slice(&IS_ACTION_REF.to_le_bytes());
        call.extend_from_slice(&5u16.to_le_bytes());
        call.extend_from_slice(&1u16.to_le_bytes());
        call.extend_from_slice(b"r\x01\x00");
        by_player.extend(expr(&call));
        let mut who = b"f\x03\x00".to_vec();
        let mut call = b" X".to_vec();
        call.extend_from_slice(&GET_ACTION_REF.to_le_bytes());
        call.extend_from_slice(&0u16.to_le_bytes());
        who.extend(expr(&call));
        let mut body = stmt(0x15, &by_player);
        body.extend(stmt(0x15, &who));
        block(&body)
    };
    // The mortal's script: `begin OnDeath` counts, `begin OnDeath player`
    // sets byPlayer, `begin OnLoad` sets who to 7.
    let mortal = {
        let set_to = |var: u8, value: &[u8]| {
            let mut set = vec![b'f', var, 0];
            set.extend(expr(value));
            stmt(0x15, &set)
        };
        let mut code = block_of(2, &[]);
        code.extend(stmt(0x10, &[2, 0, 0, 0, 0, 0, 1, 0, b'r', 1, 0]));
        code.extend(set_to(2, b" 1"));
        code.extend(stmt(0x11, &[]));
        code.extend(stmt(0x10, &[3, 0, 0, 0, 0, 0]));
        code.extend(set_to(3, b" 7"));
        code.extend(stmt(0x11, &[]));
        code
    };
    // The assassin's GameMode block: `Victim.KillActor player`, counted.
    let assassin = block_of(0, &call_on_with(1, KILL_ACTOR, 2, &[]));
    // The trainer's GameMode block: `StatMan.SetActorValue Variable01 42`,
    // `set count to StatMan.GetActorValue Variable01` (no counting first).
    let trainer = {
        let mut code = stmt(0x10, &[0, 0, 0, 0, 0, 0]);
        code.extend(call_on(1, SET_ACTOR_VALUE, &[62, 42]));
        let mut read = b" r\x01\x00X".to_vec();
        read.extend_from_slice(&GET_ACTOR_VALUE.to_le_bytes());
        read.extend_from_slice(&[0, 0, 1, 0, b'n']);
        read.extend_from_slice(&62i32.to_le_bytes());
        let mut set = b"f\x01\x00".to_vec();
        set.extend(expr(&read));
        code.extend(stmt(0x15, &set));
        code.extend(stmt(0x11, &[]));
        code
    };
    let scripts: [(u32, Vec<u8>, Vec<u32>); 8] = [
        (0xB60, trainer, vec![STAT_MAN]),
        (0xB05, mortal, vec![PLAYER_REF.0]),
        (0xB06, assassin, vec![VICTIM, PLAYER_REF.0]),
        // The ticker: a GameMode block that only counts.
        (0xB04, block_of(0, &[]), vec![]),
        (0xB00, switch, vec![PLAYER_REF.0]),
        (0xB01, block(&call(ACTIVATE, &[], &[])), vec![]),
        (
            0xB02,
            block(&call_on_with(1, ACTIVATE, 2, &[1])),
            vec![POLITE, PLAYER_REF.0],
        ),
        (
            0xB03,
            block(&call(ACTIVATE, &[1], &[1])),
            vec![PLAYER_REF.0],
        ),
    ];
    for (id, code, refs) in &scripts {
        let mut scpt = sub(b"SCHR", &[0; 20]);
        scpt.extend(sub(b"SCDA", code));
        for (index, name) in [(1u32, "count"), (2, "byPlayer"), (3, "who")] {
            let mut slsd = index.to_le_bytes().to_vec();
            slsd.extend_from_slice(&[0; 20]);
            scpt.extend(sub(b"SLSD", &slsd));
            scpt.extend(sub(b"SCVR", format!("{name}\0").as_bytes()));
        }
        for r in refs {
            scpt.extend(sub(b"SCRO", &r.to_le_bytes()));
        }
        file.extend(record(b"SCPT", *id, &scpt));
        // The activator that carries the script.
        file.extend(record(b"ACTI", id + 0x8, &sub(b"SCRI", &id.to_le_bytes())));
    }
    file.extend(record(b"ACTI", 0xB0F, &[]));
    file.extend(record(b"KEYM", GATE_KEY, &[]));
    file.extend(record(b"DOOR", 0xBE0, &[]));
    // The player's base, so the player can carry things.
    file.extend(record(b"NPC_", PLAYER_BASE.0, &[]));
    let place = |id: u32, base: u32, extra: &[u8]| {
        let mut body = sub(b"NAME", &base.to_le_bytes());
        body.extend_from_slice(extra);
        record(b"REFR", id, &body)
    };
    let mut xloc = vec![50, 0, 0, 0];
    xloc.extend_from_slice(&GATE_KEY.to_le_bytes());
    xloc.extend_from_slice(&[0; 12]);
    let mut refs = place(SWITCH, 0xB08, &[]);
    refs.extend(place(POLITE, 0xB09, &[]));
    refs.extend(place(RELAY, 0xB0A, &[]));
    refs.extend(place(LOOPER, 0xB0B, &[]));
    refs.extend(place(BOX, 0xB0F, &[]));
    // Doors: one that only swings, one that leads to it.
    refs.extend(place(HATCH, 0xBE0, &[]));
    let mut xtel = HATCH.to_le_bytes().to_vec();
    xtel.extend_from_slice(&[0; 28]);
    refs.extend(place(PORTAL, 0xBE0, &sub(b"XTEL", &xtel)));
    refs.extend(place(TICKER, 0xB0C, &[]));
    let mut off_ticker = sub(b"NAME", &0xB0Cu32.to_le_bytes());
    off_ticker.extend(sub(b"DATA", &[0; 24]));
    refs.extend(flagged(
        b"REFR",
        fnv_esm::flags::INITIALLY_DISABLED,
        OFF_TICKER,
        &off_ticker,
    ));
    let mut gate = sub(b"XLOC", &xloc);
    // Placed open (`XACT` open flag).
    gate.extend(sub(b"XACT", &4u32.to_le_bytes()));
    refs.extend(place(GATE, 0xB0F, &gate));
    let mut off = sub(b"NAME", &0xB08u32.to_le_bytes());
    off.extend(sub(b"DATA", &[0; 24]));
    refs.extend(flagged(
        b"REFR",
        fnv_esm::flags::INITIALLY_DISABLED,
        OFF_SWITCH,
        &off,
    ));
    // People: a mortal base with the script above (placed twice), and an
    // essential base.
    file.extend(record(
        b"NPC_",
        MORTAL_BASE,
        &sub(b"SCRI", &0xB05u32.to_le_bytes()),
    ));
    let mut acbs = 2u32.to_le_bytes().to_vec();
    acbs.extend_from_slice(&[0; 20]);
    file.extend(record(b"NPC_", 0xB31, &sub(b"ACBS", &acbs)));
    let person = |id: u32, base: u32, flags: u32| {
        flagged(b"ACHR", flags, id, &sub(b"NAME", &base.to_le_bytes()))
    };
    let mut people = person(VICTIM, MORTAL_BASE, 0);
    people.extend(person(CORPSE, MORTAL_BASE, 0));
    people.extend(person(ESSENTIAL, 0xB31, 0));
    people.extend(place(ASSASSIN, 0xB0E, &[]));
    // Two characters with written statistics: fatigue 50, speed 100,
    // karma 12.9; health 80 and S.P.E.C.I.A.L. 1 to 7; skills 10, 11, ...
    // with offsets of 5 each; aggression 1, confidence 2, energy 50,
    // responsibility 60, mood 3, assistance 2. The second one is flagged
    // as calculated automatically.
    for (base, reference, flags) in [(0xB32u32, STAT_MAN, 0u32), (0xB33, AUTO_MAN, 0x10)] {
        let mut acbs = flags.to_le_bytes().to_vec();
        acbs.extend_from_slice(&50u16.to_le_bytes());
        acbs.extend_from_slice(&[0; 8]);
        acbs.extend_from_slice(&100u16.to_le_bytes());
        acbs.extend_from_slice(&12.9f32.to_le_bytes());
        acbs.extend_from_slice(&[0; 4]);
        let mut data = 80i32.to_le_bytes().to_vec();
        data.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7]);
        let mut dnam: Vec<u8> = (10..24).collect();
        dnam.extend_from_slice(&[5; 14]);
        let mut aidt = vec![1, 2, 50, 60, 3, 0, 0, 0];
        aidt.extend_from_slice(&[0; 4]);
        aidt.extend_from_slice(&[0, 0, 2, 0]);
        aidt.extend_from_slice(&[0; 4]);
        let mut npc = sub(b"ACBS", &acbs);
        npc.extend(sub(b"AIDT", &aidt));
        npc.extend(sub(b"DATA", &data));
        npc.extend(sub(b"DNAM", &dnam));
        file.extend(record(b"NPC_", base, &npc));
        people.extend(person(reference, base, 0));
    }
    file.extend(cell(0xB21, b"Arena\0", &people));
    file.extend(cell(0xB22, b"Gym\0", &place(TRAINER, 0xB68, &[])));
    file.extend(cell(0xB20, b"Lab\0", &refs));
    let mut lo = LoadOrder::new();
    lo.add("Act.esm", Plugin::from_bytes(file).unwrap())
        .unwrap();
    lo
}

#[test]
fn activation_runs_the_script_or_the_default() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    let count = |g: &mut Game<'_>, r: u32| g.script_locals(id(r)).unwrap().get(1).unwrap();
    let activated = |g: &mut Game<'_>| -> Vec<events::Event> { g.drain_events().collect() };

    // No script: the object does its own thing, and remembers who did it.
    assert!(g.activate(id(BOX), PLAYER_REF));
    assert_eq!(g.action_ref(id(BOX)), Some(PLAYER_REF));
    assert_eq!(
        activated(&mut g),
        [events::Event::Activated {
            target: id(BOX),
            by: PLAYER_REF
        }]
    );

    // An OnActivate block replaces the default activation, and sees who
    // activated the object.
    assert!(!g.activate(id(SWITCH), PLAYER_REF));
    assert!(activated(&mut g).is_empty());
    let vars = g.script_locals(id(SWITCH)).unwrap();
    assert_eq!(
        [vars.get(1), vars.get(2), vars.get(3)],
        [Some(1.0), Some(1.0), Some(PLAYER_REF.0 as f64)]
    );
    // Activated by something else, it is not the player's doing.
    assert!(!g.activate(id(SWITCH), id(BOX)));
    let vars = g.script_locals(id(SWITCH)).unwrap();
    assert_eq!(
        [vars.get(1), vars.get(2), vars.get(3)],
        [Some(2.0), Some(0.0), Some(BOX as f64)]
    );

    // A block that calls `Activate` lets the default happen, once.
    assert!(g.activate(id(POLITE), PLAYER_REF));
    assert_eq!(count(&mut g, POLITE), 1.0);
    assert_eq!(
        activated(&mut g),
        [events::Event::Activated {
            target: id(POLITE),
            by: PLAYER_REF
        }]
    );

    // `Ref.Activate actor 1` is a full activation of another object: its
    // block runs, and here that leads to its default activation. The
    // relay itself did nothing by default.
    g.activate(id(RELAY), id(BOX));
    assert_eq!((count(&mut g, RELAY), count(&mut g, POLITE)), (1.0, 2.0));
    assert_eq!(
        activated(&mut g),
        [events::Event::Activated {
            target: id(POLITE),
            by: PLAYER_REF
        }]
    );

    // An object that activates itself in full stops after a few levels.
    assert!(!g.activate(id(LOOPER), PLAYER_REF));
    assert_eq!(count(&mut g, LOOPER), activation::MAX_NESTING as f64);
    assert!(g.halts.is_empty() && g.missing.is_empty());
}

#[test]
fn locked_disabled_and_the_player_are_not_activated() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;

    // Locked: the player is told; another actor just fails.
    assert!(!g.activate(id(GATE), PLAYER_REF));
    assert!(!g.activate(id(GATE), id(BOX)));
    assert_eq!(
        g.drain_events().collect::<Vec<_>>(),
        [events::Event::Locked { target: id(GATE) }]
    );
    assert_eq!(g.action_ref(id(GATE)), None);
    // With the key, or unlocked, it opens.
    assert!(g.add_item(PLAYER_REF, id(GATE_KEY), 1));
    assert!(g.activate(id(GATE), PLAYER_REF));
    assert!(g.unlock(id(GATE)));
    assert!(g.activate(id(GATE), id(BOX)));
    assert_eq!(g.action_ref(id(GATE)), Some(id(BOX)));
    g.drain_events();

    // A disabled object, the player, and something that does not exist.
    assert!(!g.activate(id(OFF_SWITCH), PLAYER_REF));
    assert_eq!(g.script_locals(id(OFF_SWITCH)).unwrap().get(1), Some(0.0));
    assert!(!g.activate(PLAYER_REF, id(BOX)));
    assert!(!g.activate(id(0xBFF), PLAYER_REF));
    assert!(g.pending_events().is_empty());
}

#[test]
fn reference_scripts_run_every_frame_in_loaded_cells() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    let count = |g: &mut Game<'_>, r: u32| g.script_locals(id(r)).unwrap().get(1).unwrap();

    // Nothing is loaded: no reference script runs.
    assert_eq!(g.tick(0.016), 0);
    assert_eq!(count(&mut g, TICKER), 0.0);

    // With the cell loaded, the scripts with a GameMode block run each
    // frame, the disabled reference's too; OnActivate-only scripts do not.
    g.set_loaded_cells(&[id(0xB20)]);
    assert_eq!(g.active_reference_count(), 7, "every scripted reference");
    for _ in 0..3 {
        assert_eq!(g.tick(0.016), 2);
    }
    assert_eq!(
        (count(&mut g, TICKER), count(&mut g, OFF_TICKER)),
        (3.0, 3.0)
    );
    assert_eq!(count(&mut g, SWITCH), 0.0);

    // Unloaded again, they stop where they were.
    g.set_loaded_cells(&[]);
    assert_eq!(g.tick(0.016), 0);
    assert_eq!(count(&mut g, TICKER), 3.0);
    assert!(g.halts.is_empty());
}

#[test]
fn actors_die_once_and_their_scripts_hear_of_it() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    let vars = |g: &mut Game<'_>, r: u32| {
        let l = g.script_locals(id(r)).unwrap();
        [l.get(1).unwrap(), l.get(2).unwrap(), l.get(3).unwrap()]
    };

    // Nobody is dead at the start; what is not an actor cannot die, and
    // the dead cannot die again.
    assert!(!g.is_dead(id(VICTIM)) && !g.is_dead(id(CORPSE)));
    assert!(!g.is_dead(id(BOX)) && !g.kill(id(BOX), None));
    assert!(g.kill(id(CORPSE), None) && g.is_dead(id(CORPSE)));
    assert!(!g.kill(id(CORPSE), None), "already dead");
    g.drain_events();
    assert!(!g.kill(id(ESSENTIAL), Some(PLAYER_REF)), "essential");
    assert!(!g.is_dead(id(ESSENTIAL)));
    assert_eq!(g.dead_count(id(MORTAL_BASE)), 1);

    // Entering the arena: the scripts hear they were loaded, once.
    g.set_loaded_cells(&[id(0xB21)]);
    assert_eq!(g.active_reference_count(), 3);
    // The assassin's script kills the victim in the player's name in the
    // same frame; the victim's script ran before it and hears next frame.
    g.tick(0.016);
    assert_eq!(vars(&mut g, VICTIM), [0.0, 0.0, 7.0]);
    assert!(g.is_dead(id(VICTIM)));
    assert_eq!(g.dead_count(id(MORTAL_BASE)), 2);
    assert!(g.event_pending(
        id(VICTIM),
        script_events::ScriptEvent::Death,
        Some(PLAYER_REF)
    ));
    assert_eq!(
        g.drain_events().collect::<Vec<_>>(),
        [events::Event::Died {
            actor: id(VICTIM),
            killer: Some(PLAYER_REF)
        }]
    );
    g.tick(0.016);
    assert_eq!(vars(&mut g, VICTIM), [1.0, 1.0, 7.0], "both OnDeath blocks");
    // Later frames: the death is not reported again, and killing the dead
    // changes nothing.
    g.script_locals(id(VICTIM)).unwrap().set(3, 0.0);
    g.tick(0.016);
    assert_eq!(vars(&mut g, VICTIM), [1.0, 1.0, 0.0]);
    assert_eq!(g.dead_count(id(MORTAL_BASE)), 2);
    assert!(g.pending_events().is_empty());

    // Killed by nobody in particular: only the plain OnDeath block runs.
    assert!(g.resurrect(id(CORPSE)) && !g.resurrect(id(CORPSE)));
    assert!(g.kill(id(CORPSE), None));
    g.tick(0.016);
    // (Its first death, before the cell was loaded, was heard when its
    // script first ran.)
    assert_eq!(vars(&mut g, CORPSE)[..2], [2.0, 0.0]);
    assert_eq!(g.dead_count(id(MORTAL_BASE)), 3);
    assert!(g.halts.is_empty() && g.missing.is_empty());
}

#[test]
fn packages_experience_and_marking_for_deletion() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    let (first, second) = (id(0xB50), id(0xB51));
    use script_events::ScriptEvent::{PackageChange, PackageStart};

    // A scripted package replaces the one before it; the actor's script
    // hears of both. A box is not an actor.
    assert!(g.add_script_package(id(VICTIM), first));
    assert!(g.event_pending(id(VICTIM), PackageStart, Some(first)));
    assert!(!g.event_pending(id(VICTIM), PackageChange, None));
    assert!(g.add_script_package(id(VICTIM), second));
    assert!(g.event_pending(id(VICTIM), PackageChange, Some(first)));
    assert!(g.event_pending(id(VICTIM), PackageStart, Some(second)));
    assert_eq!(g.actor(id(VICTIM)).unwrap().script_package, Some(second));
    assert!(g.remove_script_package(id(VICTIM)));
    assert_eq!(g.actor(id(VICTIM)).unwrap().script_package, None);
    assert!(!g.add_script_package(id(BOX), first));

    // Experience adds up and is reported.
    g.reward_xp(50);
    g.reward_xp(25);
    assert_eq!(g.player_xp(), 75);
    assert_eq!(
        g.drain_events().collect::<Vec<_>>(),
        [
            events::Event::ExperienceGained { amount: 50 },
            events::Event::ExperienceGained { amount: 25 }
        ]
    );

    // Anything but the player can be marked for deletion.
    assert!(g.mark_for_delete(id(BOX)) && !g.mark_for_delete(PLAYER_REF));
    assert!(g.reference(id(BOX)).unwrap().marked_for_delete);
    assert!(!g.reference(PLAYER_REF).unwrap().marked_for_delete);
    assert!(!g.mark_for_delete(id(0xBFF)));
}

#[test]
fn damage_restores_and_kills() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    let av = |name: &str| actor_values::index_of(name).unwrap();
    let health = av("Health");
    // 80 health: damage takes the amount's size, whatever its sign.
    assert!(g.damage_actor_value(id(STAT_MAN), health, -30.0));
    assert_eq!(g.actor_value(id(STAT_MAN), health), Some(50.0));
    assert_eq!(g.base_actor_value(id(STAT_MAN), health), Some(80.0));
    assert_eq!(g.health_percentage(id(STAT_MAN)), Some(0.625));
    // Restoring stops at the base.
    assert!(g.restore_actor_value(id(STAT_MAN), health, 100.0));
    assert_eq!(g.actor_value(id(STAT_MAN), health), Some(80.0));
    assert!(
        !g.restore_actor_value(id(STAT_MAN), health, 5.0),
        "nothing to restore"
    );
    // The AI attributes are not damaged; karma is not for scripts.
    assert!(!g.damage_actor_value(id(STAT_MAN), av("Aggression"), 1.0));
    assert!(!g.damage_actor_value(id(STAT_MAN), av("Karma"), 1.0));
    // Radiation keeps the amount's sign both ways.
    let rads = av("RadiationRads");
    assert!(g.damage_actor_value(id(STAT_MAN), rads, 25.0));
    assert_eq!(g.actor_value(id(STAT_MAN), rads), Some(25.0));
    assert!(g.restore_actor_value(id(STAT_MAN), rads, 10.0));
    assert_eq!(g.actor_value(id(STAT_MAN), rads), Some(15.0));
    // Health at zero kills.
    assert!(!g.is_dead(id(STAT_MAN)));
    assert!(g.damage_actor_value(id(STAT_MAN), health, 80.0));
    assert!(g.is_dead(id(STAT_MAN)));
    assert!(!g.damage_actor_value(id(BOX), health, 1.0));
}

#[test]
fn actor_values_come_from_the_base_record_until_set() {
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;
    let av = |name: &str| actor_values::index_of(name).unwrap();
    let value = |g: &mut Game<'_>, r: u32, name: &str| g.actor_value(id(r), av(name)).unwrap();

    // What the record says.
    for (name, expected) in [
        ("Strength", 1.0),
        ("Luck", 7.0),
        ("Health", 80.0),
        ("Fatigue", 50.0),
        ("SpeedMult", 100.0),
        ("Karma", 12.0),
        ("Aggression", 1.0),
        ("Confidence", 2.0),
        ("Energy", 50.0),
        ("Responsibility", 60.0),
        ("Mood", 3.0),
        ("Assistance", 2.0),
        ("Barter", 15.0),
        ("Unarmed", 28.0),
        ("CarryWeight", 0.0),
    ] {
        assert_eq!(value(&mut g, STAT_MAN, name), expected, "{name}");
    }
    // Calculated automatically: the skill offsets do not count.
    assert_eq!(value(&mut g, AUTO_MAN, "Barter"), 10.0);
    assert_eq!(value(&mut g, AUTO_MAN, "Strength"), 1.0);
    // Not an actor, not an actor value.
    assert_eq!(g.actor_value(id(BOX), av("Health")), None);
    assert_eq!(g.actor_value(id(STAT_MAN), 77), None);

    // Setting changes that one actor only.
    assert!(g.set_actor_value(id(STAT_MAN), av("Health"), 5.0));
    assert_eq!(value(&mut g, STAT_MAN, "Health"), 5.0);
    assert_eq!(value(&mut g, AUTO_MAN, "Health"), 80.0);
    // A choice from a list stays inside the list.
    assert!(g.set_actor_value(id(STAT_MAN), av("Aggression"), 9.0));
    assert!(g.set_actor_value(id(STAT_MAN), av("Mood"), -2.0));
    assert_eq!(value(&mut g, STAT_MAN, "Aggression"), 3.0);
    assert_eq!(value(&mut g, STAT_MAN, "Mood"), 0.0);
    // Karma and experience are not for scripts; a box has no values.
    assert!(!g.set_actor_value(id(STAT_MAN), av("Karma"), 500.0));
    assert!(!g.set_actor_value(id(STAT_MAN), av("XP"), 500.0));
    assert_eq!(value(&mut g, STAT_MAN, "Karma"), 12.0);
    assert!(!g.set_actor_value(id(BOX), av("Health"), 1.0));

    // Through a script: the trainer's GameMode block runs
    // `StatMan.SetActorValue Variable01 42`, then
    // `set count to StatMan.GetActorValue Variable01`.
    g.set_loaded_cells(&[id(0xB22)]);
    g.tick(0.016);
    assert_eq!(value(&mut g, STAT_MAN, "Variable01"), 42.0);
    assert_eq!(g.script_locals(id(TRAINER)).unwrap().get(1), Some(42.0));
    assert!(g.halts.is_empty() && g.missing.is_empty());
}

#[test]
fn identity_angles_and_essential_bases() {
    use crate::location::Axis;
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;

    // An essential base made mortal: the actor already met and later ones
    // follow the base.
    assert!(g.actor(id(ESSENTIAL)).unwrap().essential);
    g.set_essential(id(0xB31), false);
    assert!(!g.actor(id(ESSENTIAL)).unwrap().essential);
    assert!(g.kill(id(ESSENTIAL), None));
    // Made essential again before a mortal actor is first met.
    g.set_essential(id(MORTAL_BASE), true);
    assert!(g.actor(id(VICTIM)).unwrap().essential);
    assert!(!g.kill(id(VICTIM), None));

    // Angles are given in degrees and kept in radians.
    assert!(g.set_angle(id(VICTIM), Axis::Z, 90.0));
    let z = g.reference(id(VICTIM)).unwrap().rotation[2];
    assert!((z - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(
        !g.set_angle(id(0xFFFFFF), Axis::X, 1.0),
        "no such reference"
    );
}

#[test]
fn actor_states_notes_doors_and_karma() {
    use crate::references::OpenState;
    let (lo, t) = (activation_world(), tables());
    let mut g = Game::new(&lo, &t).unwrap();
    let id = GlobalFormId;

    // Restrained and unconscious are actor states; a box is neither.
    assert!(g.set_restrained(id(VICTIM), true) && g.set_unconscious(id(CORPSE), true));
    assert!(g.actor(id(VICTIM)).unwrap().restrained);
    assert!(!g.actor(id(VICTIM)).unwrap().unconscious);
    assert!(g.actor(id(CORPSE)).unwrap().unconscious);
    assert!(!g.set_restrained(id(BOX), true));
    assert!(g.set_ghost(id(VICTIM), true) && g.actor(id(VICTIM)).unwrap().ghost);
    assert!(!g.set_ghost(id(BOX), true));

    // A note is given once.
    g.drain_events();
    assert!(!g.has_note(id(0xB99)));
    assert!(g.add_note(id(0xB99)) && !g.add_note(id(0xB99)));
    assert!(g.has_note(id(0xB99)));
    assert_eq!(
        g.drain_events().collect::<Vec<_>>(),
        [events::Event::NoteAdded { note: id(0xB99) }]
    );

    // Open state: the gate is placed open, the box closed; people do not
    // open. Opening what is open already swings nothing.
    assert_eq!(g.open_state(id(GATE)), OpenState::Open);
    assert_eq!(g.open_state(id(BOX)), OpenState::Closed);
    assert_eq!(g.open_state(id(VICTIM)), OpenState::None);
    assert!(g.set_open_state(id(BOX), true) && !g.set_open_state(id(VICTIM), true));
    assert_eq!(g.open_state(id(BOX)), OpenState::Open);
    assert!(g.set_open_state(id(BOX), true));
    assert_eq!(
        g.drain_events().collect::<Vec<_>>(),
        [events::Event::OpenStateChanged {
            target: id(BOX),
            open: true
        }]
    );
    // Using a door that leads nowhere swings it; one that leads somewhere
    // stays as it is.
    assert!(g.activate(id(HATCH), PLAYER_REF));
    assert_eq!(g.open_state(id(HATCH)), OpenState::Open);
    assert!(g.activate(id(HATCH), PLAYER_REF));
    assert_eq!(g.open_state(id(HATCH)), OpenState::Closed);
    assert!(g.activate(id(PORTAL), PLAYER_REF));
    assert_eq!(g.open_state(id(PORTAL)), OpenState::Closed);
    let swings: Vec<_> = g
        .drain_events()
        .filter(|e| matches!(e, events::Event::OpenStateChanged { .. }))
        .collect();
    assert_eq!(swings.len(), 2);

    // Karma moves within -1000..1000 and is reported even at the limit.
    let karma = crate::actor_values::index_of("Karma").unwrap();
    assert!(g.reward_karma(50));
    assert!(g.reward_karma(5000));
    assert_eq!(g.actor_value(PLAYER_REF, karma), Some(1000.0));
    assert!(g.reward_karma(10));
    assert!(g.reward_karma(-2500));
    assert_eq!(g.actor_value(PLAYER_REF, karma), Some(-1000.0));
    assert_eq!(
        g.drain_events().collect::<Vec<_>>(),
        [50, 950, 0, -2000].map(|amount| events::Event::KarmaChanged { amount })
    );
}
