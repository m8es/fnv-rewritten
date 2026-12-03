//! Read the script command tables out of the player's own `FalloutNV.exe`.
//!
//! The original executable holds three arrays of 40-byte command entries in
//! its `.data` section: script block types, console commands, and script
//! functions. Reading them at runtime gives exact names, short names and
//! parameter lists without shipping any of the game's data in this
//! repository. Only the Steam PC release 1.4.0.525 is supported; the
//! table addresses come from the fnv_decomp project.
//!
//! The Steam wrapper encrypts only the code section, so `.data` and
//! `.rdata` can be read straight from the file.

use std::fmt;

/// PE timestamp of the supported executable (1.4.0.525).
pub const SUPPORTED_TIMESTAMP: u32 = 0x4E0D_50ED;

const BLOCKS_VA: u32 = 0x0118_E2F0;
const BLOCK_COUNT: usize = 38;
const CONSOLE_VA: u32 = 0x0118_E8E0;
const CONSOLE_COUNT: usize = 206;
const SCRIPT_VA: u32 = 0x0119_0910;
/// 0x1000..=0x127F. Entry 0x1280 is the game's end-of-table marker.
const SCRIPT_COUNT: usize = 0x280;

const PARAM_KINDS_VA: u32 = 0x0118_CDD0;
const PARAM_KIND_COUNT: usize = 70;

const ENTRY_SIZE: u32 = 40;
const PARAM_SIZE: u32 = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExeError {
    NotPe,
    /// A different build of the game (or not the game at all).
    UnsupportedVersion {
        timestamp: u32,
    },
    /// A virtual address that isn't backed by file data.
    BadAddress(u32),
    /// An entry's opcode doesn't match its position: wrong tables.
    TableMismatch {
        table: &'static str,
        index: usize,
        opcode: u32,
    },
}

impl fmt::Display for ExeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExeError::NotPe => write!(f, "not a Windows executable"),
            ExeError::UnsupportedVersion { timestamp } => write!(
                f,
                "unsupported FalloutNV.exe (PE timestamp {timestamp:08X}); only the Steam 1.4.0.525 release is supported"
            ),
            ExeError::BadAddress(va) => write!(f, "address {va:08X} is outside the file's sections"),
            ExeError::TableMismatch { table, index, opcode } => {
                write!(f, "{table} table entry {index} has opcode {opcode:#X}; tables are not where expected")
            }
        }
    }
}

impl std::error::Error for ExeError {}

/// One parameter of a command, as the game describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawParam {
    /// The label the editor shows, e.g. `"ObjectReferenceID"`.
    pub label: String,
    /// The game's parameter type number (see `ParamType`).
    pub type_id: u32,
    pub optional: bool,
}

/// One command as stored in the executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawCommand {
    pub opcode: u16,
    pub name: String,
    pub short_name: String,
    pub needs_ref: bool,
    pub params: Vec<RawParam>,
    /// The game has a condition-function implementation (usable in CTDA).
    pub has_condition_eval: bool,
    /// Address of the command's compile-time parser in the original game.
    /// Commands with custom parsers append extra data to their arguments.
    pub parse_fn: u32,
    pub flags: u32,
}

/// How the game encodes one parameter type, from its parameter-kind table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ParamKind {
    /// Takes a numeric value token (literal, variable, global or call).
    pub numeric: bool,
    /// Takes a form: `'r'` and a reference-list index.
    pub is_reference: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ExeTables {
    /// Indexed by parameter type number.
    pub param_kinds: Vec<ParamKind>,
    /// Indexed by block-type number (the `u16` after a `begin` opcode).
    pub blocks: Vec<RawCommand>,
    /// Opcodes 0x0100..0x01CE.
    pub console: Vec<RawCommand>,
    /// Opcodes 0x1000..=0x127F.
    pub script: Vec<RawCommand>,
}

struct Section {
    va: u32,
    vsize: u32,
    raw_off: u32,
    raw_size: u32,
}

struct Image<'a> {
    data: &'a [u8],
    base: u32,
    sections: Vec<Section>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

impl<'a> Image<'a> {
    fn parse(data: &'a [u8]) -> Result<(Self, u32), ExeError> {
        if data.get(..2) != Some(b"MZ") {
            return Err(ExeError::NotPe);
        }
        let pe = u32_at(data, 0x3C).ok_or(ExeError::NotPe)? as usize;
        if data.get(pe..pe + 4) != Some(b"PE\0\0") {
            return Err(ExeError::NotPe);
        }
        let nsec = u16_at(data, pe + 6).ok_or(ExeError::NotPe)? as usize;
        let timestamp = u32_at(data, pe + 8).ok_or(ExeError::NotPe)?;
        let opt_size = u16_at(data, pe + 20).ok_or(ExeError::NotPe)? as usize;
        let base = u32_at(data, pe + 24 + 28).ok_or(ExeError::NotPe)?;
        let table = pe + 24 + opt_size;
        let mut sections = Vec::with_capacity(nsec);
        for i in 0..nsec {
            let o = table + 40 * i;
            sections.push(Section {
                vsize: u32_at(data, o + 8).ok_or(ExeError::NotPe)?,
                va: u32_at(data, o + 12).ok_or(ExeError::NotPe)?,
                raw_size: u32_at(data, o + 16).ok_or(ExeError::NotPe)?,
                raw_off: u32_at(data, o + 20).ok_or(ExeError::NotPe)?,
            });
        }
        Ok((
            Self {
                data,
                base,
                sections,
            },
            timestamp,
        ))
    }

    /// File offset of a virtual address, if it lies in initialised data.
    fn offset(&self, va: u32) -> Result<usize, ExeError> {
        let rva = va.checked_sub(self.base).ok_or(ExeError::BadAddress(va))?;
        self.sections
            .iter()
            .find(|s| rva >= s.va && rva < s.va + s.vsize.max(s.raw_size))
            .filter(|s| rva - s.va < s.raw_size)
            .map(|s| (s.raw_off + (rva - s.va)) as usize)
            .ok_or(ExeError::BadAddress(va))
    }

    fn u32(&self, va: u32) -> Result<u32, ExeError> {
        u32_at(self.data, self.offset(va)?).ok_or(ExeError::BadAddress(va))
    }

    fn u16(&self, va: u32) -> Result<u16, ExeError> {
        u16_at(self.data, self.offset(va)?).ok_or(ExeError::BadAddress(va))
    }

    fn cstr(&self, va: u32) -> Result<String, ExeError> {
        if va == 0 {
            return Ok(String::new());
        }
        let start = self.offset(va)?;
        let rest = &self.data[start..];
        let end = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or(ExeError::BadAddress(va))?;
        Ok(fnv_esm::decode_cp1252(&rest[..end]))
    }

    fn command(&self, va: u32) -> Result<RawCommand, ExeError> {
        // Entry layout (40 bytes): name, short name, opcode, help text,
        // needs-ref (u16), param count (u16), params, execute, parse,
        // condition eval, flags.
        let name = self.cstr(self.u32(va)?)?;
        let short_name = self.cstr(self.u32(va + 4)?)?;
        let opcode = self.u32(va + 8)?;
        let needs_ref = self.u16(va + 16)? != 0;
        let count = self.u16(va + 18)? as u32;
        let params_va = self.u32(va + 20)?;
        let parse_fn = self.u32(va + 28)?;
        let has_condition_eval = self.u32(va + 32)? != 0;
        let flags = self.u32(va + 36)?;
        let mut params = Vec::with_capacity(count as usize);
        if params_va != 0 {
            for i in 0..count {
                let p = params_va + PARAM_SIZE * i;
                params.push(RawParam {
                    label: self.cstr(self.u32(p)?)?,
                    type_id: self.u32(p + 4)?,
                    optional: self.u32(p + 8)? != 0,
                });
            }
        }
        Ok(RawCommand {
            opcode: opcode as u16,
            name,
            short_name,
            needs_ref,
            params,
            has_condition_eval,
            parse_fn,
            flags,
        })
    }

    fn table(
        &self,
        va: u32,
        count: usize,
        first_opcode: Option<u32>,
        label: &'static str,
    ) -> Result<Vec<RawCommand>, ExeError> {
        (0..count)
            .map(|i| {
                let entry_va = va + ENTRY_SIZE * i as u32;
                if let Some(first) = first_opcode {
                    let opcode = self.u32(entry_va + 8)?;
                    if opcode != first + i as u32 {
                        return Err(ExeError::TableMismatch {
                            table: label,
                            index: i,
                            opcode,
                        });
                    }
                }
                self.command(entry_va)
            })
            .collect()
    }
}

impl ExeTables {
    /// Read the tables from the bytes of `FalloutNV.exe`.
    pub fn from_exe(data: &[u8]) -> Result<Self, ExeError> {
        let (img, timestamp) = Image::parse(data)?;
        if timestamp != SUPPORTED_TIMESTAMP {
            return Err(ExeError::UnsupportedVersion { timestamp });
        }
        Self::read(&img)
    }

    fn read(img: &Image<'_>) -> Result<Self, ExeError> {
        let param_kinds = (0..PARAM_KIND_COUNT as u32)
            .map(|i| {
                let va = PARAM_KINDS_VA + 8 * i;
                let id = img.u32(va)?;
                if id != i {
                    return Err(ExeError::TableMismatch {
                        table: "param kind",
                        index: i as usize,
                        opcode: id,
                    });
                }
                let flags = img.u16(va + 4)?;
                Ok(ParamKind {
                    numeric: flags & 0xFF != 0,
                    is_reference: flags >> 8 != 0,
                })
            })
            .collect::<Result<_, _>>()?;
        // The slot after the last command is a marker with the next opcode;
        // if it's missing, the table isn't the one we expect.
        let end_opcode = img.u32(SCRIPT_VA + ENTRY_SIZE * SCRIPT_COUNT as u32 + 8)?;
        if end_opcode != 0x1000 + SCRIPT_COUNT as u32 {
            return Err(ExeError::TableMismatch {
                table: "script end marker",
                index: SCRIPT_COUNT,
                opcode: end_opcode,
            });
        }
        Ok(Self {
            param_kinds,
            blocks: img.table(BLOCKS_VA, BLOCK_COUNT, None, "block")?,
            console: img.table(CONSOLE_VA, CONSOLE_COUNT, Some(0x100), "console")?,
            script: img.table(SCRIPT_VA, SCRIPT_COUNT, Some(0x1000), "script")?,
        })
    }

    /// Look up a console or script command by opcode.
    pub fn command(&self, opcode: u16) -> Option<&RawCommand> {
        match opcode {
            0x100..=0x1CD => self.console.get((opcode - 0x100) as usize),
            0x1000..=0x127F => self.script.get((opcode - 0x1000) as usize),
            _ => None,
        }
    }

    pub fn param_kind(&self, type_id: u32) -> Option<ParamKind> {
        self.param_kinds.get(type_id as usize).copied()
    }

    pub fn block(&self, id: u16) -> Option<&RawCommand> {
        self.blocks.get(id as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal PE image with one section holding command tables
    /// at the real addresses, so table reading is tested without the game.
    fn fake_exe() -> Vec<u8> {
        const BASE: u32 = 0x40_0000;
        const SEC_VA: u32 = 0x0118_0000 - BASE; // covers all three tables
        const SEC_SIZE: u32 = 0x3_0000;
        const RAW: u32 = 0x400;
        let mut d = vec![0u8; (RAW + SEC_SIZE) as usize];
        d[..2].copy_from_slice(b"MZ");
        d[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        d[0x80..0x84].copy_from_slice(b"PE\0\0");
        d[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // one section
        d[0x88..0x8C].copy_from_slice(&SUPPORTED_TIMESTAMP.to_le_bytes());
        d[0x94..0x96].copy_from_slice(&0xE0u16.to_le_bytes()); // optional header size
        d[0x98 + 28..0x98 + 32].copy_from_slice(&BASE.to_le_bytes());
        let sh = 0x98 + 0xE0;
        d[sh..sh + 5].copy_from_slice(b".data");
        d[sh + 8..sh + 12].copy_from_slice(&SEC_SIZE.to_le_bytes());
        d[sh + 12..sh + 16].copy_from_slice(&SEC_VA.to_le_bytes());
        d[sh + 16..sh + 20].copy_from_slice(&SEC_SIZE.to_le_bytes());
        d[sh + 20..sh + 24].copy_from_slice(&RAW.to_le_bytes());

        let off = |va: u32| (va - BASE - SEC_VA + RAW) as usize;
        let put = |d: &mut Vec<u8>, va: u32, v: u32| {
            d[off(va)..off(va) + 4].copy_from_slice(&v.to_le_bytes())
        };
        // String pool and a parameter list after the tables.
        let mut str_va = 0x011A_0000u32;
        let mut string = |d: &mut Vec<u8>, s: &str| {
            let va = str_va;
            d[off(va)..off(va) + s.len()].copy_from_slice(s.as_bytes());
            str_va += s.len() as u32 + 1;
            va
        };
        let label = string(&mut d, "ObjectReferenceID");
        let params_va = 0x011A_8000u32;
        put(&mut d, params_va, label);
        put(&mut d, params_va + 4, 4);
        put(&mut d, params_va + 8, 1);

        for i in 0..PARAM_KIND_COUNT as u32 {
            let va = PARAM_KINDS_VA + 8 * i;
            put(&mut d, va, i);
            d[off(va + 4)] = matches!(i, 1 | 2 | 23) as u8;
            d[off(va + 5)] = matches!(i, 4 | 3) as u8;
        }
        put(
            &mut d,
            SCRIPT_VA + ENTRY_SIZE * SCRIPT_COUNT as u32 + 8,
            0x1000 + SCRIPT_COUNT as u32,
        );
        for (va, count, first) in [
            (BLOCKS_VA, BLOCK_COUNT, 0u32),
            (CONSOLE_VA, CONSOLE_COUNT, 0x100),
            (SCRIPT_VA, SCRIPT_COUNT, 0x1000),
        ] {
            for i in 0..count as u32 {
                let e = va + ENTRY_SIZE * i;
                let name = string(&mut d, &format!("Cmd{:X}", first + i));
                put(&mut d, e, name);
                put(&mut d, e + 8, if first == 0 { i } else { first + i });
                if first + i == 0x1022 {
                    let short = string(&mut d, "dis");
                    put(&mut d, e + 4, short);
                    d[off(e + 16)] = 1; // needs ref
                    d[off(e + 18)] = 1; // one param
                    put(&mut d, e + 20, params_va);
                    put(&mut d, e + 32, 0xDEAD);
                }
            }
        }
        d
    }

    #[test]
    fn reads_all_three_tables() {
        let t = ExeTables::from_exe(&fake_exe()).unwrap();
        assert_eq!(
            (t.blocks.len(), t.console.len(), t.script.len()),
            (38, 206, 640)
        );
        let c = t.command(0x1022).unwrap();
        assert_eq!(c.name, "Cmd1022");
        assert_eq!(c.short_name, "dis");
        assert!(c.needs_ref && c.has_condition_eval);
        assert_eq!(
            c.params,
            vec![RawParam {
                label: "ObjectReferenceID".into(),
                type_id: 4,
                optional: true
            }]
        );
        assert_eq!(t.command(0x127F).unwrap().name, "Cmd127F");
        assert_eq!(t.command(0x105).unwrap().name, "Cmd105");
        assert!(t.command(0x1280).is_none());
        assert_eq!(t.block(37).unwrap().name, "Cmd25");
        assert_eq!(t.param_kinds.len(), 70);
        assert_eq!(
            t.param_kind(1),
            Some(ParamKind {
                numeric: true,
                is_reference: false
            })
        );
        assert_eq!(
            t.param_kind(4),
            Some(ParamKind {
                numeric: false,
                is_reference: true
            })
        );
    }

    #[test]
    fn rejects_other_builds_and_shifted_tables() {
        let mut d = fake_exe();
        d[0x88] ^= 1;
        assert!(matches!(
            ExeTables::from_exe(&d),
            Err(ExeError::UnsupportedVersion { .. })
        ));

        let mut d = fake_exe();
        let o = (SCRIPT_VA + 8 - 0x0118_0000 + 0x400) as usize;
        d[o] = 0x55; // first script entry's opcode
        assert!(matches!(
            ExeTables::from_exe(&d),
            Err(ExeError::TableMismatch {
                table: "script",
                index: 0,
                ..
            })
        ));
        assert_eq!(ExeTables::from_exe(b"nope").unwrap_err(), ExeError::NotPe);
    }
}
