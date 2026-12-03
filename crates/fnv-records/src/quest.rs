//! Quests (`QUST`).
//!
//! Subrecords come in an order that gives them their meaning:
//!
//! * `SCRI` quest script, `DATA` (8 bytes: flags u8, priority u8, 2 unused,
//!   delay between script runs f32; 2 bytes, flags and priority, in older
//!   records), `CTDA` conditions on the quest itself (before any stage).
//! * `INDX` (i16) starts a stage. Each `QSDT` (flags u8) starts a log entry
//!   of that stage; its `CNAM` is the journal text and `SCHR`/`SCDA`/`SCTX`
//!   /`SCRO`/`SCRV` its result script.
//! * `QOBJ` (i32) starts an objective, `NNAM` its text, each `QSTA` (8
//!   bytes: target reference form, flags u8, 3 padding) a map target.
//!
//! A result script keeps its compiled bytecode, source text and the forms
//! its `SCRO` entries name, for the script crate to decode.

use super::condition::Condition;
use super::{resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Record, Result, Subrecord};

/// A compiled script embedded in a record (stage results, dialogue).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EmbeddedScript {
    /// Bytecode (`SCDA`).
    pub compiled: Vec<u8>,
    /// Source text (`SCTX`).
    pub source: String,
    /// Referenced forms in `SCRO` order (index + 1 is the bytecode's
    /// reference number); `None` for a null entry.
    pub references: Vec<Option<GlobalFormId>>,
}

impl EmbeddedScript {
    /// Read one subrecord if it is part of the script (`SCDA`, `SCTX`,
    /// `SCRO`); `Ok(false)` otherwise.
    pub(crate) fn read(&mut self, owner: &LoadedPlugin, s: &Subrecord<'_>) -> Result<bool> {
        match &s.sig.0 {
            b"SCDA" => self.compiled = s.data.to_vec(),
            b"SCTX" => self.source = String::from_utf8_lossy(&s.data).into_owned(),
            b"SCRO" => {
                let raw = sized(s, "SCRO", 4)?.u32()?;
                self.references.push(resolve(owner, raw));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LogEntry {
    pub flags: u8,
    pub text: Option<String>,
    pub result: EmbeddedScript,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stage {
    pub index: i16,
    pub entries: Vec<LogEntry>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Objective {
    pub index: i32,
    pub text: Option<String>,
    /// Map target references and their flags.
    pub targets: Vec<(GlobalFormId, u8)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quest {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub script: Option<GlobalFormId>,
    pub flags: u8,
    pub priority: u8,
    /// Seconds between runs of the quest script; `None` uses the default.
    pub delay: Option<f32>,
    /// Conditions on the quest itself.
    pub conditions: Vec<Condition>,
    pub stages: Vec<Stage>,
    pub objectives: Vec<Objective>,
}

/// Where the subrecords being read belong.
enum Context {
    Quest,
    Stage,
    Objective,
}

impl Quest {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut q = Quest::default();
        let mut at = Context::Quest;
        let orphan = |what| Error::BadSize { offset: 0, what };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => q.editor_id = Some(s.as_zstring()),
                b"FULL" => q.name = Some(s.as_zstring()),
                b"SCRI" => q.script = super::form(owner, &s, "QUST/SCRI")?,
                b"DATA" => match s.data.len() {
                    8 => {
                        let mut r = sized(&s, "QUST/DATA", 8)?;
                        q.flags = r.u8()?;
                        q.priority = r.u8()?;
                        r.skip(2)?;
                        q.delay = Some(r.f32()?);
                    }
                    2 => (q.flags, q.priority) = (s.data[0], s.data[1]),
                    _ => return Err(orphan("QUST/DATA")),
                },
                b"CTDA" => {
                    if matches!(at, Context::Quest) {
                        q.conditions.push(Condition::parse(owner, &s)?);
                    }
                }
                b"INDX" => {
                    q.stages.push(Stage {
                        index: sized(&s, "QUST/INDX", 2)?.i16()?,
                        entries: Vec::new(),
                    });
                    at = Context::Stage;
                }
                b"QSDT" => {
                    let stage = q
                        .stages
                        .last_mut()
                        .ok_or(orphan("QUST/QSDT without INDX"))?;
                    stage.entries.push(LogEntry {
                        flags: sized(&s, "QUST/QSDT", 1)?.u8()?,
                        ..Default::default()
                    });
                }
                b"CNAM" | b"SCDA" | b"SCTX" | b"SCRO" => {
                    let entry = q
                        .stages
                        .last_mut()
                        .and_then(|st| st.entries.last_mut())
                        .ok_or(orphan("QUST log entry data without QSDT"))?;
                    if !entry.result.read(owner, &s)? {
                        entry.text = Some(s.as_zstring());
                    }
                }
                b"QOBJ" => {
                    q.objectives.push(Objective {
                        index: sized(&s, "QUST/QOBJ", 4)?.i32()?,
                        ..Default::default()
                    });
                    at = Context::Objective;
                }
                b"NNAM" => {
                    let o = q
                        .objectives
                        .last_mut()
                        .ok_or(orphan("QUST/NNAM without QOBJ"))?;
                    o.text = Some(s.as_zstring());
                }
                b"QSTA" => {
                    let o = q
                        .objectives
                        .last_mut()
                        .ok_or(orphan("QUST/QSTA without QOBJ"))?;
                    let mut r = sized(&s, "QUST/QSTA", 8)?;
                    let target = resolve(owner, r.u32()?);
                    let flags = r.u8()?;
                    o.targets.extend(target.map(|t| (t, flags)));
                }
                _ => {}
            }
        }
        Ok(q)
    }
}
