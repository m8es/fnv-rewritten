//! Compiled scripts: `SCPT` records and the scripts embedded in `QUST`,
//! `INFO`, `PACK`, `TERM`, `PERK` and `REFR` records.
//!
//! An embedded script is a run of subrecords that starts at `SCHR`:
//!
//! ```text
//! SCHR  header (20 bytes)
//! SCDA  compiled bytecode            (absent when the script is empty)
//! SCTX  source text
//! SLSD  local variable (24 bytes) ─┐ repeated per local
//! SCVR  local variable name        ─┘
//! SCRO  referenced form ID         ─┐ in reference-index order (1-based)
//! SCRV  referenced local variable  ─┘
//! ```
//!
//! Bytecode is a sequence of statements. Every statement is
//! `u16 opcode, u16 length, [length bytes]`, except that a statement
//! called on a reference is prefixed by opcode 0x1C and a `u16`
//! reference index (into the SCRO/SCRV list) before its real opcode.

use crate::{Error, FormId, Result, Sig, SubReader, Subrecord};

/// Statement opcodes (0x10–0x1F). Everything else is a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatementOp {
    Begin,
    End,
    Short,
    Long,
    Float,
    Set,
    If,
    Else,
    ElseIf,
    EndIf,
    While,
    EndWhile,
    /// Prefix: the next statement is called on a reference.
    RefPrefix,
    ScriptName,
    Return,
    Ref,
}

impl StatementOp {
    pub fn from_opcode(op: u16) -> Option<Self> {
        use StatementOp::*;
        Some(match op {
            0x10 => Begin,
            0x11 => End,
            0x12 => Short,
            0x13 => Long,
            0x14 => Float,
            0x15 => Set,
            0x16 => If,
            0x17 => Else,
            0x18 => ElseIf,
            0x19 => EndIf,
            0x1A => While,
            0x1B => EndWhile,
            0x1C => RefPrefix,
            0x1D => ScriptName,
            0x1E => Return,
            0x1F => Ref,
            _ => return None,
        })
    }

    pub fn keyword(self) -> &'static str {
        use StatementOp::*;
        match self {
            Begin => "begin",
            End => "end",
            Short => "short",
            Long => "long",
            Float => "float",
            Set => "set",
            If => "if",
            Else => "else",
            ElseIf => "elseif",
            EndIf => "endif",
            While => "while",
            EndWhile => "endwhile",
            RefPrefix => "<ref>.",
            ScriptName => "scriptname",
            Return => "return",
            Ref => "ref",
        }
    }
}

/// Which part of the opcode space an opcode belongs to (see docs/fnvse64.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OpcodeRange {
    Statement,
    Console,
    Vanilla,
    /// 0x127C–0x13FF: reserved, never used by vanilla or NVSE.
    Reserved,
    /// 0x1400 and up: NVSE and plugin command sets.
    Extender,
    /// Anything below 0x10 or between the statement and console ranges.
    Invalid,
}

impl OpcodeRange {
    pub const CONSOLE_START: u16 = 0x0100;
    pub const CONSOLE_END: u16 = 0x01CE;
    pub const VANILLA_START: u16 = 0x1000;
    /// One past the last vanilla command. The game's own end-of-section
    /// marker is 0x127B, but 0x127B itself is used by shipped scripts
    /// (`SystemSave`, in the five endgame scripts that force a save), so
    /// it counts as vanilla.
    pub const VANILLA_END: u16 = 0x127C;
    pub const EXTENDER_START: u16 = 0x1400;

    pub fn of(op: u16) -> Self {
        match op {
            0x10..=0x1F => OpcodeRange::Statement,
            Self::CONSOLE_START..Self::CONSOLE_END => OpcodeRange::Console,
            Self::VANILLA_START..Self::VANILLA_END => OpcodeRange::Vanilla,
            Self::VANILLA_END..Self::EXTENDER_START => OpcodeRange::Reserved,
            Self::EXTENDER_START.. => OpcodeRange::Extender,
            _ => OpcodeRange::Invalid,
        }
    }
}

/// `SCHR` script type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptType {
    Object,
    Quest,
    Effect,
    Other(u16),
}

impl ScriptType {
    fn from_raw(v: u16) -> Self {
        match v {
            0 => ScriptType::Object,
            1 => ScriptType::Quest,
            0x100 => ScriptType::Effect,
            v => ScriptType::Other(v),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptHeader {
    pub ref_count: u32,
    pub compiled_size: u32,
    pub variable_count: u32,
    pub script_type: ScriptType,
    pub enabled: bool,
}

impl ScriptHeader {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = SubReader::new(data, "SCHR");
        r.skip(4)?;
        let ref_count = r.u32()?;
        let compiled_size = r.u32()?;
        let variable_count = r.u32()?;
        let script_type = ScriptType::from_raw(r.u16()?);
        let flags = r.u16()?;
        Ok(Self {
            ref_count,
            compiled_size,
            variable_count,
            script_type,
            enabled: flags & 1 != 0,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalVar {
    pub index: u32,
    /// `short`/`long` (true) or `float`/`ref` (false).
    pub is_integer: bool,
    pub name: String,
}

/// One entry in a script's reference list. Bytecode refers to these by
/// 1-based index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptRef {
    Form(FormId),
    /// A `ref` local variable, by local index.
    Local(u32),
}

/// A script as stored in a record, with its bytecode undecoded.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedScript {
    pub header: ScriptHeader,
    pub bytecode: Vec<u8>,
    pub source: Option<String>,
    pub locals: Vec<LocalVar>,
    pub refs: Vec<ScriptRef>,
}

impl EmbeddedScript {
    /// Split a record's subrecords into the scripts they contain.
    pub fn all_in(subs: &[Subrecord<'_>]) -> Result<Vec<EmbeddedScript>> {
        let mut out: Vec<EmbeddedScript> = Vec::new();
        let mut pending_local: Option<(u32, bool)> = None;
        for s in subs {
            if s.sig == Sig(*b"SCHR") {
                out.push(EmbeddedScript {
                    header: ScriptHeader::parse(&s.data)?,
                    bytecode: Vec::new(),
                    source: None,
                    locals: Vec::new(),
                    refs: Vec::new(),
                });
                pending_local = None;
                continue;
            }
            let Some(cur) = out.last_mut() else { continue };
            match &s.sig.0 {
                b"SCDA" => cur.bytecode = s.data.to_vec(),
                b"SCTX" => cur.source = Some(crate::decode_cp1252(&s.data)),
                b"SLSD" => {
                    let mut r = SubReader::new(&s.data, "SLSD");
                    let index = r.u32()?;
                    r.skip(12)?;
                    let is_integer = r.u8()? & 1 != 0;
                    pending_local = Some((index, is_integer));
                }
                b"SCVR" => {
                    let (index, is_integer) = pending_local.take().unwrap_or((0, false));
                    cur.locals.push(LocalVar {
                        index,
                        is_integer,
                        name: s.as_zstring(),
                    });
                }
                b"SCRO" => cur
                    .refs
                    .push(ScriptRef::Form(SubReader::new(&s.data, "SCRO").form_id()?)),
                b"SCRV" => cur
                    .refs
                    .push(ScriptRef::Local(SubReader::new(&s.data, "SCRV").u32()?)),
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn statements(&self) -> Result<Vec<Statement<'_>>> {
        statements(&self.bytecode)
    }
}

/// One decoded statement. `data` is the payload after the length field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Statement<'a> {
    /// Byte offset of the statement (of the 0x1C prefix when present).
    pub offset: usize,
    pub opcode: u16,
    /// 1-based index into the script's reference list, for `ref.Command`.
    pub ref_index: Option<u16>,
    pub data: &'a [u8],
}

impl Statement<'_> {
    pub fn statement_op(&self) -> Option<StatementOp> {
        StatementOp::from_opcode(self.opcode)
    }

    pub fn range(&self) -> OpcodeRange {
        OpcodeRange::of(self.opcode)
    }
}

/// Split bytecode into statements. Fails if a length runs past the end.
pub fn statements(bytecode: &[u8]) -> Result<Vec<Statement<'_>>> {
    let mut out = Vec::new();
    let mut r = SubReader::new(bytecode, "SCDA");
    while !r.is_empty() {
        let offset = r.position();
        let mut opcode = r.u16()?;
        let mut ref_index = None;
        if opcode == 0x1C {
            ref_index = Some(r.u16()?);
            opcode = r.u16()?;
        }
        let len = r.u16()? as usize;
        let data = r.take(len).map_err(|_| Error::BadSize {
            offset,
            what: "script statement",
        })?;
        out.push(Statement {
            offset,
            opcode,
            ref_index,
            data,
        });
    }
    Ok(out)
}

/// One-line-per-statement listing: offset, opcode, keyword or range, payload size.
pub fn disassemble(script: &EmbeddedScript) -> Result<String> {
    disassemble_with(script, &|_| None)
}

/// Like [`disassemble`], with `name` giving command names for opcodes it knows.
pub fn disassemble_with(
    script: &EmbeddedScript,
    name: &dyn Fn(u16) -> Option<String>,
) -> Result<String> {
    use std::fmt::Write;
    let mut s = String::new();
    let mut depth = 0usize;
    for st in script.statements()? {
        let op = st.statement_op();
        if matches!(
            op,
            Some(
                StatementOp::End
                    | StatementOp::EndIf
                    | StatementOp::EndWhile
                    | StatementOp::Else
                    | StatementOp::ElseIf
            )
        ) {
            depth = depth.saturating_sub(1);
        }
        let target = match st.ref_index {
            Some(i) => match script.refs.get((i as usize).wrapping_sub(1)) {
                Some(ScriptRef::Form(f)) => format!("[{f}]."),
                Some(ScriptRef::Local(l)) => format!("[local {l}]."),
                None => format!("[ref #{i}?]."),
            },
            None => String::new(),
        };
        let name = match op {
            Some(o) => o.keyword().to_string(),
            None => {
                name(st.opcode).unwrap_or_else(|| format!("{:?} 0x{:04X}", st.range(), st.opcode))
            }
        };
        writeln!(
            s,
            "{:05X}  {}{}{}  ({} bytes)",
            st.offset,
            "  ".repeat(depth),
            target,
            name,
            st.data.len()
        )
        .unwrap();
        if matches!(
            op,
            Some(
                StatementOp::Begin
                    | StatementOp::If
                    | StatementOp::While
                    | StatementOp::Else
                    | StatementOp::ElseIf
            )
        ) {
            depth += 1;
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    fn stmt(op: u16, payload: &[u8]) -> Vec<u8> {
        let mut v = op.to_le_bytes().to_vec();
        v.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        v.extend_from_slice(payload);
        v
    }

    fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord<'static> {
        Subrecord {
            sig: Sig(*sig),
            data: Cow::Owned(data),
        }
    }

    fn sample_bytecode() -> Vec<u8> {
        let mut b = stmt(0x1D, &[]); // scriptname
        b.extend(stmt(0x10, &[0, 0, 0x10, 0, 0, 0])); // begin GameMode, skip size
                                                      // ref #1 . Disable (vanilla 0x1000-range command)
        b.extend_from_slice(&0x1Cu16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend(stmt(0x1022, &[]));
        b.extend(stmt(0x1450, &[1, 2])); // extender command
        b.extend(stmt(0x11, &[])); // end
        b
    }

    #[test]
    fn splits_statements_including_ref_prefix() {
        let b = sample_bytecode();
        let st = statements(&b).unwrap();
        let ops: Vec<u16> = st.iter().map(|s| s.opcode).collect();
        assert_eq!(ops, vec![0x1D, 0x10, 0x1022, 0x1450, 0x11]);
        assert_eq!(st[2].ref_index, Some(1));
        assert_eq!(st[2].range(), OpcodeRange::Vanilla);
        assert_eq!(st[3].range(), OpcodeRange::Extender);
        assert_eq!(st[3].data, &[1, 2]);
    }

    #[test]
    fn overrun_is_an_error() {
        let mut b = stmt(0x1000, &[1, 2, 3]);
        b.truncate(6);
        assert!(statements(&b).is_err());
    }

    #[test]
    fn opcode_ranges() {
        assert_eq!(OpcodeRange::of(0x15), OpcodeRange::Statement);
        assert_eq!(OpcodeRange::of(0x0100), OpcodeRange::Console);
        assert_eq!(OpcodeRange::of(0x01CE), OpcodeRange::Invalid);
        assert_eq!(OpcodeRange::of(0x127A), OpcodeRange::Vanilla);
        assert_eq!(OpcodeRange::of(0x127B), OpcodeRange::Vanilla); // SystemSave
        assert_eq!(OpcodeRange::of(0x127C), OpcodeRange::Reserved);
        assert_eq!(OpcodeRange::of(0x1400), OpcodeRange::Extender);
        assert_eq!(OpcodeRange::of(0x0005), OpcodeRange::Invalid);
    }

    #[test]
    fn groups_subrecords_into_scripts() {
        let mut schr = vec![0u8; 4];
        schr.extend_from_slice(&1u32.to_le_bytes()); // refs
        schr.extend_from_slice(&(sample_bytecode().len() as u32).to_le_bytes());
        schr.extend_from_slice(&1u32.to_le_bytes()); // vars
        schr.extend_from_slice(&1u16.to_le_bytes()); // quest
        schr.extend_from_slice(&1u16.to_le_bytes()); // enabled
        let mut slsd = 1u32.to_le_bytes().to_vec();
        slsd.extend_from_slice(&[0; 12]);
        slsd.push(1);
        slsd.extend_from_slice(&[0; 7]);
        let subs = vec![
            sub(b"EDID", b"Thing\0".to_vec()),
            sub(b"SCHR", schr),
            sub(b"SCDA", sample_bytecode()),
            sub(b"SCTX", b"scn Thing".to_vec()),
            sub(b"SLSD", slsd),
            sub(b"SCVR", b"counter\0".to_vec()),
            sub(b"SCRO", 0x14u32.to_le_bytes().to_vec()),
            sub(b"SCHR", vec![0; 20]), // second, empty script
        ];
        let scripts = EmbeddedScript::all_in(&subs).unwrap();
        assert_eq!(scripts.len(), 2);
        let s = &scripts[0];
        assert_eq!(s.header.script_type, ScriptType::Quest);
        assert!(s.header.enabled);
        assert_eq!(s.source.as_deref(), Some("scn Thing"));
        assert_eq!(
            s.locals,
            vec![LocalVar {
                index: 1,
                is_integer: true,
                name: "counter".into()
            }]
        );
        assert_eq!(s.refs, vec![ScriptRef::Form(FormId(0x14))]);
        assert!(scripts[1].bytecode.is_empty());

        let text = disassemble(s).unwrap();
        assert!(text.contains("scriptname"));
        assert!(text.contains("[00000014].Vanilla 0x1022"));
        assert!(text.contains("    Extender 0x1450"), "{text}");
    }
}
