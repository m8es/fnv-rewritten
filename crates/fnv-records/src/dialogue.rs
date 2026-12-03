//! Dialogue: topics (`DIAL`), their responses (`INFO`), perks (`PERK`) and
//! actor value descriptions (`AVIF`).
//!
//! * `DIAL`: `QSTI` quests using the topic (repeated), `FULL` the player's
//!   line, `PNAM` priority (f32), `DATA` type and flags (u8 each; flags
//!   missing in a few records). Its `INFO` records follow in a child group.
//! * `INFO`: `DATA` (4 bytes: type, next speaker, flags, more flags), `QSTI`
//!   quest, `PNAM` previous info, `CTDA` conditions, then per response a
//!   `TRDT` (24 bytes: emotion type u32, emotion value i32, 4 unused,
//!   response number u8, 3 padding, sound form, flags u8, 3 padding) with
//!   `NAM1` its text. `TCLT` choices, `TCLF` link-from topics, `TCFU`
//!   follow-ups and `NAME` topics added (forms, repeated); `RNAM` prompt;
//!   `ANAM` speaker; two embedded scripts (begin, then end after `NEXT`).
//! * `PERK`: header `DATA` (trait, minimum level, ranks, playable, hidden;
//!   u8 each, hidden missing in older records), `CTDA` requirements, then
//!   effects, each `PRKE` (type, rank, priority; u8 each) ... `PRKF`. The
//!   effect's own `DATA` depends on its type: 0 quest (form, stage i8, 3
//!   padding), 1 ability (form), 2 entry point (entry point, function,
//!   condition tab count; u8 each).
//! * `AVIF`: `FULL` name, `DESC` description, `ICON`, `ANAM` short name.

use super::condition::Condition;
use super::{form, resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::script::EmbeddedScript;
use fnv_esm::{Error, GlobalFormId, Record, Result};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Topic {
    pub editor_id: Option<String>,
    /// The player's line.
    pub text: Option<String>,
    pub quests: Vec<GlobalFormId>,
    pub priority: f32,
    pub kind: u8,
    pub flags: u8,
}

impl Topic {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut t = Topic::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => t.editor_id = Some(s.as_zstring()),
                b"FULL" => t.text = Some(s.as_zstring()),
                b"QSTI" => t.quests.extend(form(owner, &s, "DIAL/QSTI")?),
                b"PNAM" => t.priority = sized(&s, "DIAL/PNAM", 4)?.f32()?,
                b"DATA" => match *s.data {
                    [kind] => t.kind = kind,
                    [kind, flags] => (t.kind, t.flags) = (kind, flags),
                    _ => {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "DIAL/DATA",
                        })
                    }
                },
                _ => {}
            }
        }
        Ok(t)
    }
}

/// One spoken line of a response.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResponseLine {
    pub emotion: u32,
    pub emotion_value: i32,
    pub number: u8,
    pub sound: Option<GlobalFormId>,
    pub flags: u8,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Response {
    pub kind: u8,
    pub next_speaker: u8,
    pub flags: [u8; 2],
    pub quest: Option<GlobalFormId>,
    pub previous: Option<GlobalFormId>,
    pub speaker: Option<GlobalFormId>,
    pub prompt: Option<String>,
    pub conditions: Vec<Condition>,
    pub lines: Vec<ResponseLine>,
    pub choices: Vec<GlobalFormId>,
    pub link_from: Vec<GlobalFormId>,
    pub follow_ups: Vec<GlobalFormId>,
    pub add_topics: Vec<GlobalFormId>,
    /// Result scripts: when the response starts and when it ends. Their
    /// form references are local to the plugin the record came from.
    pub begin: Option<EmbeddedScript>,
    pub end: Option<EmbeddedScript>,
}

impl Response {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut i = Response::default();
        let subs = rec.subrecords()?;
        let mut scripts = EmbeddedScript::all_in(&subs)?.into_iter();
        (i.begin, i.end) = (scripts.next(), scripts.next());
        for s in &subs {
            match &s.sig.0 {
                b"DATA" => {
                    let [kind, next, f0, f1] = sized(s, "INFO/DATA", 4)?.array::<4>()?;
                    (i.kind, i.next_speaker, i.flags) = (kind, next, [f0, f1]);
                }
                b"QSTI" => i.quest = form(owner, s, "INFO/QSTI")?,
                b"PNAM" => i.previous = form(owner, s, "INFO/PNAM")?,
                b"ANAM" => i.speaker = form(owner, s, "INFO/ANAM")?,
                b"RNAM" => i.prompt = Some(s.as_zstring()),
                b"CTDA" => i.conditions.push(Condition::parse(owner, s)?),
                b"TRDT" => {
                    let mut r = sized(s, "INFO/TRDT", 24)?;
                    let (emotion, emotion_value) = (r.u32()?, r.i32()?);
                    r.skip(4)?;
                    let number = r.u8()?;
                    r.skip(3)?;
                    let sound = resolve(owner, r.u32()?);
                    i.lines.push(ResponseLine {
                        emotion,
                        emotion_value,
                        number,
                        sound,
                        flags: r.u8()?,
                        text: String::new(),
                    });
                }
                b"NAM1" => {
                    i.lines
                        .last_mut()
                        .ok_or(Error::BadSize {
                            offset: 0,
                            what: "INFO/NAM1 without TRDT",
                        })?
                        .text = s.as_zstring()
                }
                b"TCLT" => i.choices.extend(form(owner, s, "INFO/TCLT")?),
                b"TCLF" => i.link_from.extend(form(owner, s, "INFO/TCLF")?),
                b"TCFU" => i.follow_ups.extend(form(owner, s, "INFO/TCFU")?),
                b"NAME" => i.add_topics.extend(form(owner, s, "INFO/NAME")?),
                _ => {}
            }
        }
        Ok(i)
    }
}

/// What one perk effect does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PerkEffectKind {
    Quest {
        quest: Option<GlobalFormId>,
        stage: i8,
    },
    Ability(Option<GlobalFormId>),
    EntryPoint {
        entry_point: u8,
        function: u8,
        condition_tabs: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerkEffect {
    pub rank: u8,
    pub priority: u8,
    /// `None` for an effect without `DATA`: a few shipped perks have an
    /// empty ability effect, which does nothing.
    pub kind: Option<PerkEffectKind>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Perk {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub is_trait: bool,
    pub min_level: u8,
    pub ranks: u8,
    pub playable: bool,
    pub hidden: bool,
    /// Requirements to take the perk.
    pub conditions: Vec<Condition>,
    pub effects: Vec<PerkEffect>,
}

impl Perk {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut p = Perk::default();
        // Type byte of the effect being read, between PRKE and PRKF.
        let mut open: Option<u8> = None;
        let bad = |what| Error::BadSize { offset: 0, what };
        for s in rec.subrecords()? {
            match (&s.sig.0, open) {
                (b"EDID", _) => p.editor_id = Some(s.as_zstring()),
                (b"FULL", _) => p.name = Some(s.as_zstring()),
                (b"DESC", _) => p.description = Some(s.as_zstring()),
                (b"CTDA", None) => p.conditions.push(Condition::parse(owner, &s)?),
                (b"DATA", None) => match *s.data {
                    [t, level, ranks, playable, ref rest @ ..] if rest.len() <= 1 => {
                        p.is_trait = t != 0;
                        p.min_level = level;
                        p.ranks = ranks;
                        p.playable = playable != 0;
                        p.hidden = rest.first().is_some_and(|&h| h != 0);
                    }
                    _ => return Err(bad("PERK/DATA")),
                },
                (b"PRKE", _) => {
                    let [kind, rank, priority] = sized(&s, "PERK/PRKE", 3)?.array::<3>()?;
                    open = Some(kind);
                    p.effects.push(PerkEffect {
                        rank,
                        priority,
                        kind: None,
                    });
                }
                (b"PRKF", _) => open = None,
                (b"DATA", Some(kind)) => {
                    let effect = p.effects.last_mut().ok_or(bad("PERK effect"))?;
                    effect.kind = Some(match kind {
                        0 => {
                            let mut r = sized(&s, "PERK quest effect", 8)?;
                            PerkEffectKind::Quest {
                                quest: resolve(owner, r.u32()?),
                                stage: r.i8()?,
                            }
                        }
                        1 => PerkEffectKind::Ability(form(owner, &s, "PERK ability effect")?),
                        2 => {
                            let [entry_point, function, condition_tabs] =
                                sized(&s, "PERK entry point effect", 3)?.array::<3>()?;
                            PerkEffectKind::EntryPoint {
                                entry_point,
                                function,
                                condition_tabs,
                            }
                        }
                        _ => return Err(bad("PERK effect type")),
                    });
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

/// An actor value's texts (`AVIF`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActorValueInfo {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub short_name: Option<String>,
}

impl ActorValueInfo {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut a = ActorValueInfo::default();
        for s in rec.subrecords()? {
            let text = || Some(s.as_zstring());
            match &s.sig.0 {
                b"EDID" => a.editor_id = text(),
                b"FULL" => a.name = text(),
                b"DESC" => a.description = text(),
                b"ICON" => a.icon = text(),
                b"ANAM" => a.short_name = text(),
                _ => {}
            }
        }
        Ok(a)
    }
}
