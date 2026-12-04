//! Decoding the arguments of a command statement in compiled bytecode.
//!
//! A command's payload is `i16 count` followed by `count` arguments, one per
//! declared parameter (trailing optional ones may be absent). How each
//! argument is encoded depends on the parameter's type:
//!
//! | Parameter type | Encoding |
//! |---|---|
//! | reference kinds (forms) | `'r'`, `u16` index into the script's reference list |
//! | numeric kinds | a value token (below) |
//! | 0 (string) | `u16` length, bytes |
//! | 8 | one byte |
//! | 5, 10, 18, 28, 32, 41, 51, 52, 55 | `u16` (actor value, enum or code) |
//!
//! A value token is a tag byte and its operand:
//! `'n'` i32 literal, `'z'` f64 literal, `'G'` global (ref index),
//! `'Z'` form as value (ref index), `'s'`/`'l'`/`'f'` local (u16 index),
//! `'r'` ref index followed by a local token of that reference's script, or
//! `'X'` a nested call (u16 opcode, u16 size, then its own arguments).
//!
//! A command the executable does not define (a script extender's: NVSE
//! and its plugins add commands from opcode 0x1400 up) cannot have its
//! arguments decoded without its parameter list, but its bytes are known:
//! a statement's payload, or a nested call's size. They are kept whole as
//! [`Arg::Unparsed`], so the rest of the script still decodes and the
//! engine's own definition of the command can read them.
//!
//! A script extender (xNVSE) also lets a vanilla command's argument be an
//! expression in parentheses, which it compiles in its own format: the
//! bytes `FF FF`, a `u16` length counting itself, then the expression. It
//! is kept as [`Arg::Extended`] for the engine's extender support to
//! evaluate.
//!
//! Commands whose text supports `%g`-style substitutions (ShowWarning,
//! ShowMessage) are compiled by a custom parser that appends a `u16` count
//! and that many value tokens after the declared arguments. ShowMessage's
//! parser then appends an `i32` display duration.

use crate::exe::{ExeTables, ParamKind, RawParam};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f64),
    Global(u16),
    FormValue(u16),
    Local {
        kind: u8,
        index: u16,
    },
    /// A variable on another script: `ref.var`.
    RefLocal {
        reference: u16,
        kind: u8,
        index: u16,
    },
    Call(Box<Call>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Form(u16),
    Value(Value),
    Str(String),
    Byte(u8),
    Code(u16),
    /// Variables substituted into a message's `%g`/`%.0f` placeholders.
    FormatVars(Vec<Value>),
    /// ShowMessage's display duration.
    Duration(i32),
    /// The arguments of a command the executable does not define, as
    /// stored (starting with their count when there are any).
    Unparsed(Vec<u8>),
    /// An argument given as a script extender's expression (see the
    /// module text): its compiled expression, as stored.
    Extended(Vec<u8>),
    /// A user-defined function's parameters (`Begin Function {...}`): the
    /// local variables its arguments fill, each with its variable type,
    /// and a further list of locals the extender records.
    FunctionParams {
        version: u8,
        params: Vec<(u16, u8)>,
        extra: Vec<u16>,
    },
}

/// Original-game addresses of the custom parsers whose extra data the
/// decoder understands.
const PARSE_MESSAGE_WITH_DURATION: u32 = 0x005B_3C70; // ShowMessage
const PARSE_MESSAGE: u32 = 0x005B_3CA0; // ShowWarning

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub opcode: u16,
    /// Reference the call is made on (`ref.Func`), for nested calls.
    pub on: Option<u16>,
    pub args: Vec<Arg>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    Truncated {
        at: usize,
    },
    UnknownCommand(u16),
    UnknownParamType(u32),
    /// A form parameter didn't start with `'r'`.
    ExpectedRef {
        at: usize,
        found: u8,
    },
    BadValueTag {
        at: usize,
        found: u8,
    },
    TooManyArgs {
        opcode: u16,
        count: i16,
    },
    /// The payload had bytes left after the last argument.
    TrailingBytes {
        opcode: u16,
        left: usize,
    },
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgError::Truncated { at } => write!(f, "arguments end early at byte {at}"),
            ArgError::UnknownCommand(op) => write!(f, "unknown command {op:#06X}"),
            ArgError::UnknownParamType(t) => write!(f, "unsupported parameter type {t}"),
            ArgError::ExpectedRef { at, found } => {
                write!(f, "expected 'r' at byte {at}, found {found:#04X}")
            }
            ArgError::BadValueTag { at, found } => {
                write!(f, "bad value tag {found:#04X} at byte {at}")
            }
            ArgError::TooManyArgs { opcode, count } => {
                write!(f, "{opcode:#06X} given {count} arguments")
            }
            ArgError::TrailingBytes { opcode, left } => {
                write!(f, "{opcode:#06X} left {left} bytes unread")
            }
        }
    }
}

impl std::error::Error for ArgError {}

struct Cursor<'a> {
    d: &'a [u8],
    p: usize,
}

impl Cursor<'_> {
    fn u8(&mut self) -> Result<u8, ArgError> {
        let v = *self
            .d
            .get(self.p)
            .ok_or(ArgError::Truncated { at: self.p })?;
        self.p += 1;
        Ok(v)
    }
    fn bytes(&mut self, n: usize) -> Result<&[u8], ArgError> {
        let s = self
            .d
            .get(self.p..self.p + n)
            .ok_or(ArgError::Truncated { at: self.p })?;
        self.p += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, ArgError> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, ArgError> {
        Ok(i32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64, ArgError> {
        Ok(f64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
}

/// Decode a command statement's payload. The whole payload must be used.
pub fn decode_call(tables: &ExeTables, opcode: u16, payload: &[u8]) -> Result<Vec<Arg>, ArgError> {
    let Some(cmd) = tables.command(opcode) else {
        return Ok(unparsed(payload));
    };
    if cmd.params.is_empty() && payload.is_empty() {
        return Ok(Vec::new());
    }
    let mut c = Cursor { d: payload, p: 0 };
    let mut args = decode_args(tables, opcode, &mut c)?;
    if matches!(cmd.parse_fn, PARSE_MESSAGE | PARSE_MESSAGE_WITH_DURATION) {
        let n = c.u16()?;
        let vars = (0..n)
            .map(|_| decode_value(tables, &mut c))
            .collect::<Result<_, _>>()?;
        args.push(Arg::FormatVars(vars));
        if cmd.parse_fn == PARSE_MESSAGE_WITH_DURATION {
            args.push(Arg::Duration(c.i32()?));
        }
    }
    if c.p != payload.len() {
        return Err(ArgError::TrailingBytes {
            opcode,
            left: payload.len() - c.p,
        });
    }
    Ok(args)
}

/// Decode one value token at the start of `bytes`; returns it and its size.
pub fn decode_value_at(tables: &ExeTables, bytes: &[u8]) -> Result<(Value, usize), ArgError> {
    let mut c = Cursor { d: bytes, p: 0 };
    let v = decode_value(tables, &mut c)?;
    Ok((v, c.p))
}

/// Decode a full argument list against an explicit parameter list (used for
/// `begin` block arguments). The whole of `bytes` must be used.
pub fn decode_with_params(
    tables: &ExeTables,
    params: &[RawParam],
    bytes: &[u8],
) -> Result<Vec<Arg>, ArgError> {
    let mut c = Cursor { d: bytes, p: 0 };
    let args = decode_param_list(tables, 0x10, params, &mut c)?;
    if c.p != bytes.len() {
        return Err(ArgError::TrailingBytes {
            opcode: 0x10,
            left: bytes.len() - c.p,
        });
    }
    Ok(args)
}

/// The arguments of a command the executable does not define.
fn unparsed(bytes: &[u8]) -> Vec<Arg> {
    if bytes.is_empty() {
        Vec::new()
    } else {
        vec![Arg::Unparsed(bytes.to_vec())]
    }
}

fn decode_args(tables: &ExeTables, opcode: u16, c: &mut Cursor) -> Result<Vec<Arg>, ArgError> {
    let cmd = tables
        .command(opcode)
        .ok_or(ArgError::UnknownCommand(opcode))?;
    decode_param_list(tables, opcode, &cmd.params, c)
}

fn decode_param_list(
    tables: &ExeTables,
    opcode: u16,
    params: &[RawParam],
    c: &mut Cursor,
) -> Result<Vec<Arg>, ArgError> {
    let count = c.u16()? as i16;
    if count < 0 || count as usize > params.len() {
        return Err(ArgError::TooManyArgs { opcode, count });
    }
    let mut out = Vec::with_capacity(count as usize);
    for p in &params[..count as usize] {
        if c.d.get(c.p..c.p + 2) == Some(&[0xFF, 0xFF][..]) {
            c.p += 2;
            let at = c.p;
            let len = c.u16()? as usize;
            let body = len.checked_sub(2).ok_or(ArgError::Truncated { at })?;
            out.push(Arg::Extended(c.bytes(body)?.to_vec()));
            continue;
        }
        let kind: ParamKind = tables
            .param_kind(p.type_id)
            .ok_or(ArgError::UnknownParamType(p.type_id))?;
        let arg = if kind.is_reference {
            let at = c.p;
            match c.u8()? {
                b'r' => Arg::Form(c.u16()?),
                found => return Err(ArgError::ExpectedRef { at, found }),
            }
        } else if kind.numeric {
            Arg::Value(decode_value(tables, c)?)
        } else {
            match p.type_id {
                0 => {
                    let n = c.u16()? as usize;
                    Arg::Str(fnv_esm::decode_cp1252(c.bytes(n)?))
                }
                8 => Arg::Byte(c.u8()?),
                5 | 10 | 18 | 28 | 32 | 41 | 51 | 52 | 55 => Arg::Code(c.u16()?),
                t => return Err(ArgError::UnknownParamType(t)),
            }
        };
        out.push(arg);
    }
    Ok(out)
}

fn decode_value(tables: &ExeTables, c: &mut Cursor) -> Result<Value, ArgError> {
    let at = c.p;
    Ok(match c.u8()? {
        b'n' => Value::Int(c.i32()?),
        b'z' => Value::Float(c.f64()?),
        b'G' => Value::Global(c.u16()?),
        b'Z' => Value::FormValue(c.u16()?),
        k @ (b's' | b'l' | b'f') => Value::Local {
            kind: k,
            index: c.u16()?,
        },
        b'r' => {
            let reference = c.u16()?;
            let at = c.p;
            match c.u8()? {
                b'X' => Value::Call(Box::new(decode_nested(tables, c, Some(reference))?)),
                k @ (b's' | b'l' | b'f') => Value::RefLocal {
                    reference,
                    kind: k,
                    index: c.u16()?,
                },
                found => return Err(ArgError::BadValueTag { at, found }),
            }
        }
        b'X' => Value::Call(Box::new(decode_nested(tables, c, None)?)),
        found => return Err(ArgError::BadValueTag { at, found }),
    })
}

fn decode_nested(tables: &ExeTables, c: &mut Cursor, on: Option<u16>) -> Result<Call, ArgError> {
    let opcode = c.u16()?;
    let size = c.u16()?;
    let Some(cmd) = tables.command(opcode) else {
        return Ok(Call {
            opcode,
            on,
            args: unparsed(c.bytes(size as usize)?),
        });
    };
    let args = if cmd.params.is_empty() {
        Vec::new()
    } else {
        decode_args(tables, opcode, c)?
    };
    Ok(Call { opcode, on, args })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exe::RawCommand;

    fn tables() -> ExeTables {
        let mut t = ExeTables {
            param_kinds: (0..70)
                .map(|i| ParamKind {
                    numeric: matches!(i, 1 | 2 | 23),
                    is_reference: matches!(i, 3 | 4 | 6),
                })
                .collect(),
            ..Default::default()
        };
        let cmd = |op: u16, types: &[(u32, bool)]| RawCommand {
            opcode: op,
            name: format!("C{op:X}"),
            short_name: String::new(),
            needs_ref: false,
            params: types
                .iter()
                .map(|&(type_id, optional)| RawParam {
                    label: String::new(),
                    type_id,
                    optional,
                })
                .collect(),
            has_condition_eval: false,
            parse_fn: 0,
            flags: 0,
        };
        t.script = (0..0x280).map(|i| cmd(0x1000 + i, &[])).collect();
        t.script[0x10] = cmd(0x1010, &[(4, false), (1, false), (0, true)]); // ref, int, opt string
        t.script[0x11] = cmd(0x1011, &[(2, false), (8, false), (5, false)]); // float, byte, code
        t.script[0x12] = cmd(0x1012, &[(1, false)]); // int (for nested call)
        t.script[0x59] = RawCommand {
            parse_fn: PARSE_MESSAGE_WITH_DURATION,
            ..cmd(0x1059, &[(4, false)])
        };
        t
    }

    fn le16(v: u16) -> [u8; 2] {
        v.to_le_bytes()
    }

    #[test]
    fn decodes_refs_values_and_optional_strings() {
        let t = tables();
        let mut p = le16(3).to_vec();
        p.extend_from_slice(b"r");
        p.extend_from_slice(&le16(2));
        p.extend_from_slice(b"n");
        p.extend_from_slice(&10i32.to_le_bytes());
        p.extend_from_slice(&le16(5));
        p.extend_from_slice(b"hello");
        assert_eq!(
            decode_call(&t, 0x1010, &p).unwrap(),
            vec![
                Arg::Form(2),
                Arg::Value(Value::Int(10)),
                Arg::Str("hello".into())
            ]
        );
        // Optional trailing string omitted.
        let mut q = le16(2).to_vec();
        q.extend_from_slice(&p[2..p.len() - 7]);
        assert_eq!(decode_call(&t, 0x1010, &q).unwrap().len(), 2);
    }

    #[test]
    fn decodes_variables_bytes_codes_and_nested_calls() {
        let t = tables();
        let mut p = le16(3).to_vec();
        // Float argument: ref #1's local float 4.
        p.extend_from_slice(b"r");
        p.extend_from_slice(&le16(1));
        p.extend_from_slice(b"f");
        p.extend_from_slice(&le16(4));
        p.push(b'Y');
        p.extend_from_slice(&le16(12));
        assert_eq!(
            decode_call(&t, 0x1011, &p).unwrap(),
            vec![
                Arg::Value(Value::RefLocal {
                    reference: 1,
                    kind: b'f',
                    index: 4
                }),
                Arg::Byte(b'Y'),
                Arg::Code(12)
            ]
        );

        // Int argument that is a nested call: C1012(G#3)
        let mut n = le16(1).to_vec();
        n.push(b'X');
        n.extend_from_slice(&le16(0x1012));
        n.extend_from_slice(&le16(5));
        n.extend_from_slice(&le16(1));
        n.push(b'G');
        n.extend_from_slice(&le16(3));
        let args = decode_call(&t, 0x1012, &n).unwrap();
        assert_eq!(
            args,
            vec![Arg::Value(Value::Call(Box::new(Call {
                opcode: 0x1012,
                on: None,
                args: vec![Arg::Value(Value::Global(3))]
            })))]
        );
    }

    #[test]
    fn decodes_message_format_vars_and_duration() {
        let t = tables();
        // ShowMessage MsgRef, 2 format vars (local short 0x21, ref#2.short 0x22), duration 0.
        let p = [
            1, 0, b'r', 4, 0, 2, 0, b's', 0x21, 0, b'r', 2, 0, b's', 0x22, 0, 0, 0, 0, 0,
        ];
        assert_eq!(
            decode_call(&t, 0x1059, &p).unwrap(),
            vec![
                Arg::Form(4),
                Arg::FormatVars(vec![
                    Value::Local {
                        kind: b's',
                        index: 0x21
                    },
                    Value::RefLocal {
                        reference: 2,
                        kind: b's',
                        index: 0x22
                    }
                ]),
                Arg::Duration(0)
            ]
        );
    }

    #[test]
    fn rejects_malformed_payloads() {
        let t = tables();
        assert!(matches!(
            decode_call(&t, 0x1010, &[1, 0, b'n']),
            Err(ArgError::ExpectedRef { .. })
        ));
        assert!(matches!(
            decode_call(&t, 0x1010, &[9, 0]),
            Err(ArgError::TooManyArgs { .. })
        ));
        assert!(matches!(
            decode_call(&t, 0x1012, &[1, 0, b'n', 1, 0, 0, 0, 7]),
            Err(ArgError::TrailingBytes { .. })
        ));
        assert!(matches!(
            decode_call(&t, 0x1012, &[1, 0, b'q']),
            Err(ArgError::BadValueTag { .. })
        ));
        assert_eq!(decode_call(&t, 0x1000, &[]).unwrap(), vec![]);
    }

    #[test]
    fn keeps_extender_expression_arguments() {
        let t = tables();
        // C1010 (expression) 7: the ref argument given as a 3-byte
        // extender expression (length 5 counts itself), then an int.
        let mut p = le16(2).to_vec();
        p.extend_from_slice(&[0xFF, 0xFF, 5, 0, 0xAA, 0xBB, 0xCC]);
        p.extend_from_slice(b"n");
        p.extend_from_slice(&7i32.to_le_bytes());
        assert_eq!(
            decode_call(&t, 0x1010, &p).unwrap(),
            vec![
                Arg::Extended(vec![0xAA, 0xBB, 0xCC]),
                Arg::Value(Value::Int(7))
            ]
        );
        // A length that cannot count itself, or runs past the end.
        let mut bad = le16(1).to_vec();
        bad.extend_from_slice(&[0xFF, 0xFF, 1, 0]);
        assert!(decode_call(&t, 0x1010, &bad).is_err());
        let mut short = le16(1).to_vec();
        short.extend_from_slice(&[0xFF, 0xFF, 9, 0, 1]);
        assert!(decode_call(&t, 0x1010, &short).is_err());
    }

    #[test]
    fn keeps_script_extender_calls_whole() {
        let t = tables();
        // A statement calling a command the executable lacks.
        assert_eq!(
            decode_call(&t, 0x1600, &[1, 0, b'n', 5, 0, 0, 0]).unwrap(),
            vec![Arg::Unparsed(vec![1, 0, b'n', 5, 0, 0, 0])]
        );
        assert_eq!(decode_call(&t, 0x1600, &[]).unwrap(), vec![]);
        // Nested in a known command's argument: its size says where it
        // ends, so the argument after it still decodes.
        let mut p = le16(1).to_vec();
        p.push(b'X');
        p.extend_from_slice(&le16(0x2903));
        p.extend_from_slice(&le16(3));
        p.extend_from_slice(&[1, 0, 0xEE]);
        assert_eq!(
            decode_call(&t, 0x1012, &p).unwrap(),
            vec![Arg::Value(Value::Call(Box::new(Call {
                opcode: 0x2903,
                on: None,
                args: vec![Arg::Unparsed(vec![1, 0, 0xEE])],
            })))]
        );
        // A size past the end is an error, not a panic.
        p.truncate(p.len() - 1);
        assert!(matches!(
            decode_call(&t, 0x1012, &p),
            Err(ArgError::Truncated { .. })
        ));
    }
}
