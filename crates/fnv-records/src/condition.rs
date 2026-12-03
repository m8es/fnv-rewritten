//! Conditions (`CTDA`), shared by quests, dialogue, perks, packages and
//! effects.
//!
//! 28 bytes: type (u8: bit 0 "or" with the next condition, bit 2 compare
//! against a global, top three bits the comparison), 3 unused, comparison
//! value (f32, or a global's form when bit 2 is set), function index (u32;
//! the script function is this plus 0x1000), two parameters (4 bytes each,
//! meaning set by the function), run-on (u32: subject, target, reference,
//! combat target, linked reference) and a reference (form). A few old
//! records stop after the parameters (20 bytes): run-on subject, no
//! reference.

use super::resolve;
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Result, SubReader, Subrecord};

/// Comparison in the top three bits of the type byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Greater,
    GreaterOrEqual,
    Less,
    LessOrEqual,
}

/// What a condition's result is compared against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Operand {
    Value(f32),
    Global(Option<GlobalFormId>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Condition {
    pub comparison: Comparison,
    /// Combined with the next condition by "or" instead of "and".
    pub or_next: bool,
    pub operand: Operand,
    /// Condition function index (script opcode minus 0x1000).
    pub function: u32,
    /// Raw parameters; forms among them are still plugin-local.
    pub params: [u32; 2],
    pub run_on: u32,
    pub reference: Option<GlobalFormId>,
}

impl Condition {
    pub fn parse(owner: &LoadedPlugin, s: &Subrecord<'_>) -> Result<Self> {
        let bad = Error::BadSize {
            offset: 0,
            what: "CTDA",
        };
        if s.data.len() != 28 && s.data.len() != 20 {
            return Err(bad);
        }
        let mut r = SubReader::new(&s.data, "CTDA");
        let kind = r.u8()?;
        r.skip(3)?;
        let raw = r.u32()?;
        let comparison = match kind >> 5 {
            0 => Comparison::Equal,
            1 => Comparison::NotEqual,
            2 => Comparison::Greater,
            3 => Comparison::GreaterOrEqual,
            4 => Comparison::Less,
            5 => Comparison::LessOrEqual,
            _ => return Err(bad),
        };
        let operand = if kind & 4 != 0 {
            Operand::Global(resolve(owner, raw))
        } else {
            Operand::Value(f32::from_bits(raw))
        };
        let function = r.u32()?;
        let params = [r.u32()?, r.u32()?];
        let (run_on, reference) = if r.is_empty() {
            (0, None)
        } else {
            (r.u32()?, resolve(owner, r.u32()?))
        };
        Ok(Self {
            comparison,
            or_next: kind & 1 != 0,
            operand,
            function,
            params,
            run_on,
            reference,
        })
    }

    /// Apply the comparison to a function result.
    pub fn compare(&self, result: f32, operand: f32) -> bool {
        match self.comparison {
            Comparison::Equal => result == operand,
            Comparison::NotEqual => result != operand,
            Comparison::Greater => result > operand,
            Comparison::GreaterOrEqual => result >= operand,
            Comparison::Less => result < operand,
            Comparison::LessOrEqual => result <= operand,
        }
    }
}
