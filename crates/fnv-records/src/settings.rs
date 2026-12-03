//! Game settings (`GMST`) and global variables (`GLOB`).
//!
//! * `GMST`: the EditorID's first letter gives the type: `s` string, `i`
//!   integer, `f` float, `b` boolean (stored as a 4-byte integer), `u`
//!   unsigned. `DATA` is a zero-terminated string for `s` and 4 bytes
//!   otherwise.
//! * `GLOB`: `FNAM` is one byte naming the type (`s` short, `l` long, `f`
//!   float) and `FLTV` holds the value as a float for every type; the game
//!   converts it when read as a short or long.

use super::sized;
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, Record, Result};

/// A game setting's value.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    String(String),
    Int(i32),
    Float(f32),
    Bool(bool),
    Unsigned(u32),
}

/// A game setting (`GMST`).
#[derive(Debug, Clone, PartialEq)]
pub struct GameSetting {
    pub editor_id: String,
    pub value: SettingValue,
}

impl GameSetting {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut editor_id = None;
        let mut data = None;
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => editor_id = Some(s.as_zstring()),
                b"DATA" => data = Some(s),
                _ => {}
            }
        }
        let bad = |what| Error::BadSize { offset: 0, what };
        let editor_id = editor_id.ok_or(bad("GMST/EDID"))?;
        let data = data.ok_or(bad("GMST/DATA"))?;
        let four = |what| sized(&data, what, 4).and_then(|mut r| r.array::<4>());
        let value = match editor_id.as_bytes().first() {
            Some(b's') => SettingValue::String(data.as_zstring()),
            Some(b'i') => SettingValue::Int(i32::from_le_bytes(four("GMST/DATA int")?)),
            Some(b'f') => SettingValue::Float(f32::from_le_bytes(four("GMST/DATA float")?)),
            Some(b'b') => SettingValue::Bool(u32::from_le_bytes(four("GMST/DATA bool")?) != 0),
            Some(b'u') => SettingValue::Unsigned(u32::from_le_bytes(four("GMST/DATA uint")?)),
            _ => return Err(bad("GMST type letter")),
        };
        Ok(Self { editor_id, value })
    }

    /// The value as a float, for numeric settings.
    pub fn as_f32(&self) -> Option<f32> {
        match self.value {
            SettingValue::Int(v) => Some(v as f32),
            SettingValue::Float(v) => Some(v),
            SettingValue::Unsigned(v) => Some(v as f32),
            SettingValue::Bool(v) => Some(v as u8 as f32),
            SettingValue::String(_) => None,
        }
    }
}

/// The declared type of a global variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalKind {
    Short,
    Long,
    Float,
}

/// A global variable (`GLOB`).
#[derive(Debug, Clone, PartialEq)]
pub struct Global {
    pub editor_id: Option<String>,
    pub kind: GlobalKind,
    /// The stored value; always a float in the file.
    pub value: f32,
}

impl Global {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut g = Global {
            editor_id: None,
            kind: GlobalKind::Float,
            value: 0.0,
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => g.editor_id = Some(s.as_zstring()),
                b"FNAM" => {
                    g.kind = match sized(&s, "GLOB/FNAM", 1)?.array::<1>()?[0] {
                        b's' => GlobalKind::Short,
                        b'l' => GlobalKind::Long,
                        b'f' => GlobalKind::Float,
                        _ => {
                            return Err(Error::BadSize {
                                offset: 0,
                                what: "GLOB/FNAM type",
                            })
                        }
                    }
                }
                b"FLTV" => g.value = sized(&s, "GLOB/FLTV", 4)?.f32()?,
                _ => {}
            }
        }
        Ok(g)
    }
}
