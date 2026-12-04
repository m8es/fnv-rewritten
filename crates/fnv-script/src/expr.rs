//! Expressions and control-flow statements in compiled bytecode.
//!
//! Expressions are stored in postfix order as a stream of tokens, each one
//! preceded by a space byte:
//!
//! * a number literal as ASCII text (`0`, `1.5`, `-3`);
//! * an operator as ASCII text (`==`, `!=`, `<`, `<=`, `>`, `>=`, `&&`, `||`,
//!   `+`, `-`, `*`, `/`, `%`, and `~` for unary minus);
//! * any value token from [`crate::args`]: locals, globals, `ref.var`,
//!   forms as values, and function calls (`X`).
//!
//! Statement payloads:
//!
//! | Statement | Payload |
//! |---|---|
//! | `begin` | `u16` block type, `u32` bytes to `end`, block arguments (as a command) |
//! | `set` | target variable token, `u16` expression length, expression |
//! | `if`, `elseif`, `while` | `u16` jump (lines), `u16` expression length, expression |
//! | `else` | `u16` jump |
//! | `end`, `endif`, `endwhile`, `return`, `scriptname` | empty |

use crate::args::{self, Arg, ArgError, Value};
use crate::exe::ExeTables;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Neg,
}

impl Op {
    fn parse(s: &[u8]) -> Option<Op> {
        Some(match s {
            b"==" => Op::Eq,
            b"!=" => Op::Ne,
            b"<" => Op::Lt,
            b"<=" => Op::Le,
            b">" => Op::Gt,
            b">=" => Op::Ge,
            b"&&" => Op::And,
            b"||" => Op::Or,
            b"+" => Op::Add,
            b"-" => Op::Sub,
            b"*" => Op::Mul,
            b"/" => Op::Div,
            b"%" => Op::Mod,
            b"~" => Op::Neg,
            _ => return None,
        })
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::And => "&&",
            Op::Or => "||",
            Op::Add => "+",
            Op::Sub => "-",
            Op::Mul => "*",
            Op::Div => "/",
            Op::Mod => "%",
            Op::Neg => "-",
        }
    }

    pub fn is_unary(self) -> bool {
        self == Op::Neg
    }

    /// Binding strength for printing (higher binds tighter).
    fn precedence(self) -> u8 {
        match self {
            Op::Or => 1,
            Op::And => 2,
            Op::Eq | Op::Ne => 3,
            Op::Lt | Op::Le | Op::Gt | Op::Ge => 4,
            Op::Add | Op::Sub => 5,
            Op::Mul | Op::Div | Op::Mod => 6,
            Op::Neg => 7,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// A literal written with digits only. The game's evaluator keeps it as
    /// a 32-bit integer, which makes `7 / 2` an integer division.
    Integer(i32),
    /// Any other number literal (`1.5`, `.5`), evaluated as a double.
    Number(f64),
    Value(Value),
    Op(Op),
}

/// A postfix token list.
///
/// Shipped data contains a few expressions that don't reduce to exactly one
/// value (an author passed a stray extra argument, e.g. `GetStage Quest 110
/// != 1`). The game compiles them, then its evaluator reports a syntax error
/// at runtime, logs a warning and stops that script run. These decode with
/// `stack_error` set so the VM can reproduce that.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub tokens: Vec<Token>,
    /// Evaluating this expression fails at runtime (stack underflow, or more
    /// than one value left).
    pub stack_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprError {
    Arg(ArgError),
    MissingSpace {
        at: usize,
    },
    BadNumber {
        at: usize,
    },
    /// An operator didn't have enough operands, or values were left over.
    Unbalanced {
        depth: isize,
    },
    LengthMismatch {
        declared: usize,
        available: usize,
    },
    TrailingBytes {
        left: usize,
    },
    UnknownBlock(u16),
    /// The bytecode does not split into statements (bad length field).
    BadFraming,
}

impl From<ArgError> for ExprError {
    fn from(e: ArgError) -> Self {
        ExprError::Arg(e)
    }
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExprError::Arg(e) => e.fmt(f),
            ExprError::MissingSpace { at } => write!(f, "expected token separator at byte {at}"),
            ExprError::BadNumber { at } => write!(f, "unreadable number at byte {at}"),
            ExprError::Unbalanced { depth } => {
                write!(f, "expression leaves {depth} values instead of 1")
            }
            ExprError::LengthMismatch {
                declared,
                available,
            } => {
                write!(
                    f,
                    "expression length {declared} but {available} bytes remain"
                )
            }
            ExprError::TrailingBytes { left } => write!(f, "{left} bytes after statement"),
            ExprError::UnknownBlock(b) => write!(f, "unknown block type {b}"),
            ExprError::BadFraming => write!(f, "bytecode does not split into statements"),
        }
    }
}

impl std::error::Error for ExprError {}

/// The longest leading part of `token` that reads as a number: digits,
/// then optionally a point and digits, then optionally an exponent with
/// digits. Empty when it does not start with one.
fn number_prefix(token: &[u8]) -> &str {
    let digits = |from: usize| {
        token[from.min(token.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = digits(0);
    if token.get(end) == Some(&b'.') {
        end += 1 + digits(end + 1);
    }
    if matches!(token.get(end), Some(b'e' | b'E')) {
        let sign = matches!(token.get(end + 1), Some(b'+' | b'-')) as usize;
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    // Only ASCII digits, points, signs and letters e were taken.
    std::str::from_utf8(&token[..end]).unwrap_or("")
}

/// Decode one postfix expression occupying all of `bytes`.
pub fn decode_expr(tables: &ExeTables, bytes: &[u8]) -> Result<Expr, ExprError> {
    let mut tokens = Vec::new();
    let mut p = 0;
    let mut depth: isize = 0;
    let mut underflow = false;
    while p < bytes.len() {
        if bytes[p] != b' ' {
            return Err(ExprError::MissingSpace { at: p });
        }
        p += 1;
        let start = p;
        let tag = *bytes.get(p).ok_or(ExprError::MissingSpace { at: p })?;
        let token = if tag.is_ascii_digit()
            || (tag == b'.' && bytes.get(p + 1).is_some_and(u8::is_ascii_digit))
        {
            let end = bytes[p..]
                .iter()
                .position(|&b| b == b' ')
                .map_or(bytes.len(), |i| p + i);
            p = end;
            // The number is what its longest leading run of number text
            // says, as the C library's conversions read it: the GECK
            // compiles a token like `1,` (a comma typed between
            // conditions) and such scripts run in the game.
            let text = number_prefix(&bytes[start..end]);
            if text.bytes().all(|b| b.is_ascii_digit()) {
                // Longer digit runs than fit saturate, as the C library's
                // text-to-long conversion does.
                Token::Integer(text.parse().unwrap_or(i32::MAX))
            } else {
                Token::Number(
                    text.parse()
                        .map_err(|_| ExprError::BadNumber { at: start })?,
                )
            }
        } else if let Some(op) = {
            let end = bytes[p..]
                .iter()
                .position(|&b| b == b' ')
                .map_or(bytes.len(), |i| p + i);
            Op::parse(&bytes[p..end]).inspect(|_| p = end)
        } {
            Token::Op(op)
        } else {
            let (v, used) = args::decode_value_at(tables, &bytes[p..])?;
            p += used;
            Token::Value(v)
        };
        depth += match &token {
            Token::Op(op) if op.is_unary() => 0,
            Token::Op(_) => -1,
            _ => 1,
        };
        if depth < 1 {
            underflow = true;
            depth = 1;
        }
        tokens.push(token);
    }
    if tokens.is_empty() {
        return Err(ExprError::Unbalanced { depth: 0 });
    }
    Ok(Expr {
        tokens,
        stack_error: underflow || depth != 1,
    })
}

/// A decoded statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Begin {
        block: u16,
        skip: u32,
        args: Vec<Arg>,
    },
    End,
    Set {
        target: Value,
        expr: Expr,
    },
    If {
        jump: u16,
        expr: Expr,
    },
    ElseIf {
        jump: u16,
        expr: Expr,
    },
    Else {
        jump: u16,
    },
    EndIf,
    While {
        jump: u16,
        expr: Expr,
    },
    EndWhile,
    Return,
    ScriptName,
    /// A variable declaration (only in uncompiled-style data; rare).
    Declare(u16),
    Call {
        on: Option<u16>,
        opcode: u16,
        args: Vec<Arg>,
    },
}

fn u16_at(d: &[u8], p: usize) -> Result<u16, ExprError> {
    d.get(p..p + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or(ExprError::Arg(ArgError::Truncated { at: p }))
}

fn sized_expr(tables: &ExeTables, d: &[u8], p: usize) -> Result<Expr, ExprError> {
    let len = u16_at(d, p)? as usize;
    let rest = &d[p + 2..];
    if len != rest.len() {
        return Err(ExprError::LengthMismatch {
            declared: len,
            available: rest.len(),
        });
    }
    decode_expr(tables, rest)
}

fn empty(d: &[u8], s: Stmt) -> Result<Stmt, ExprError> {
    if d.is_empty() {
        Ok(s)
    } else {
        Err(ExprError::TrailingBytes { left: d.len() })
    }
}

/// Decode one statement from its opcode, optional `ref.` prefix and payload.
/// The `Function` block: the body of a user-defined function, which the
/// script extender (NVSE) calls with arguments (`Call`).
pub const FUNCTION_BLOCK: u16 = 0x0D;

/// A `Begin Function {a b}` block's parameter list, as the script
/// extender compiles it: a version byte (1), the number of parameters,
/// for each the local variable it fills (`u16`) and that variable's type
/// (`u8`: 0 float, 1 integer, 2 string, 3 array, 4 reference), then a
/// count and that many more local indices (`u16`; usually none, what the
/// extender keeps them for is not known yet).
fn function_params(d: &[u8]) -> Result<Arg, ExprError> {
    let bad = |at| ExprError::Arg(ArgError::Truncated { at });
    let (&version, &count) = (d.first().ok_or(bad(0))?, d.get(1).ok_or(bad(1))?);
    let end = 2 + 3 * count as usize;
    let list = d.get(2..end).ok_or(bad(2))?;
    let extra_count = *d.get(end).ok_or(bad(end))? as usize;
    let extra = d
        .get(end + 1..end + 1 + 2 * extra_count)
        .ok_or(bad(end + 1))?;
    let used = end + 1 + 2 * extra_count;
    if d.len() != used {
        return Err(ExprError::TrailingBytes {
            left: d.len() - used,
        });
    }
    Ok(Arg::FunctionParams {
        version,
        params: list
            .chunks_exact(3)
            .map(|c| (u16::from_le_bytes([c[0], c[1]]), c[2]))
            .collect(),
        extra: extra
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect(),
    })
}

pub fn decode_stmt(
    tables: &ExeTables,
    opcode: u16,
    on: Option<u16>,
    d: &[u8],
) -> Result<Stmt, ExprError> {
    Ok(match opcode {
        0x10 => {
            let block = u16_at(d, 0)?;
            let skip = d
                .get(2..6)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .ok_or(ExprError::Arg(ArgError::Truncated { at: 2 }))?;
            let info = tables.block(block).ok_or(ExprError::UnknownBlock(block))?;
            let rest = &d[6..];
            let args = if rest.is_empty() {
                Vec::new()
            } else if block == FUNCTION_BLOCK {
                vec![function_params(rest)?]
            } else {
                args::decode_with_params(tables, &info.params, rest)?
            };
            Stmt::Begin { block, skip, args }
        }
        0x11 => empty(d, Stmt::End)?,
        0x12..=0x14 | 0x1F => Stmt::Declare(opcode),
        0x15 => {
            let (target, used) = args::decode_value_at(tables, d)?;
            Stmt::Set {
                target,
                expr: sized_expr(tables, d, used)?,
            }
        }
        0x16 | 0x18 | 0x1A => {
            let jump = u16_at(d, 0)?;
            let expr = sized_expr(tables, d, 2)?;
            match opcode {
                0x16 => Stmt::If { jump, expr },
                0x18 => Stmt::ElseIf { jump, expr },
                _ => Stmt::While { jump, expr },
            }
        }
        0x17 => {
            if d.len() != 2 {
                return Err(ExprError::TrailingBytes {
                    left: d.len().saturating_sub(2),
                });
            }
            Stmt::Else {
                jump: u16_at(d, 0)?,
            }
        }
        0x19 => empty(d, Stmt::EndIf)?,
        0x1B => empty(d, Stmt::EndWhile)?,
        0x1D => empty(d, Stmt::ScriptName)?,
        0x1E => empty(d, Stmt::Return)?,
        _ => Stmt::Call {
            on,
            opcode,
            args: args::decode_call(tables, opcode, d)?,
        },
    })
}

/// Render a postfix expression as infix text, with `name` giving text for
/// values (variables, forms, calls).
pub fn to_infix(expr: &Expr, name: &dyn Fn(&Value) -> String) -> String {
    let mut stack: Vec<(String, u8)> = Vec::new();
    for t in &expr.tokens {
        match t {
            Token::Integer(n) => stack.push((n.to_string(), 9)),
            Token::Number(n) => stack.push((fmt_number(*n), 9)),
            Token::Value(v) => stack.push((name(v), 9)),
            Token::Op(op) if op.is_unary() => {
                let (a, pa) = stack.pop().unwrap_or_default();
                let a = if pa < op.precedence() {
                    format!("({a})")
                } else {
                    a
                };
                stack.push((format!("-{a}"), op.precedence()));
            }
            Token::Op(op) => {
                let (b, pb) = stack.pop().unwrap_or_default();
                let (a, pa) = stack.pop().unwrap_or_default();
                let p = op.precedence();
                let a = if pa < p { format!("({a})") } else { a };
                let b = if pb <= p && pb != 9 {
                    format!("({b})")
                } else {
                    b
                };
                stack.push((format!("{a} {} {b}", op.symbol()), p));
            }
        }
    }
    stack.pop().map(|(s, _)| s).unwrap_or_default()
}

fn fmt_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exe::{ParamKind, RawCommand, RawParam};

    fn tables() -> ExeTables {
        let cmd = |op: u16, params: Vec<RawParam>| RawCommand {
            opcode: op,
            name: format!("C{op:X}"),
            short_name: String::new(),
            needs_ref: false,
            params,
            has_condition_eval: false,
            parse_fn: 0,
            flags: 0,
        };
        let mut script: Vec<RawCommand> = (0..0x280).map(|i| cmd(0x1000 + i, vec![])).collect();
        script[0x69] = cmd(
            0x1069,
            vec![RawParam {
                label: "Ref".into(),
                type_id: 4,
                optional: false,
            }],
        );
        let mut blocks: Vec<RawCommand> = (0..38).map(|i| cmd(i, vec![])).collect();
        blocks[0x1A] = cmd(
            0x1A,
            vec![RawParam {
                label: "Ref".into(),
                type_id: 4,
                optional: true,
            }],
        );
        ExeTables {
            param_kinds: (0..70)
                .map(|i| ParamKind {
                    numeric: matches!(i, 1 | 2 | 23),
                    is_reference: i == 4,
                })
                .collect(),
            script,
            blocks,
            ..Default::default()
        }
    }

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn decodes_if_with_call_and_comparison() {
        let t = tables();
        // Hand-written: `if local_7 == 0`, jump 0x20 lines.
        let d = hex("20 00 09 00 20 73 07 00 20 30 20 3d 3d");
        let s = decode_stmt(&t, 0x16, None, &d).unwrap();
        let Stmt::If { jump, expr } = s else { panic!() };
        assert_eq!(jump, 0x20);
        assert_eq!(
            expr.tokens,
            vec![
                Token::Value(Value::Local {
                    kind: b's',
                    index: 7
                }),
                Token::Integer(0),
                Token::Op(Op::Eq)
            ]
        );
        let text = to_infix(&expr, &|v| format!("{v:?}"));
        assert_eq!(text, "Local { kind: 115, index: 7 } == 0");

        let d = hex("01 00 0b 00 20 58 69 10 05 00 01 00 72 01 00");
        let Stmt::If { expr, .. } = decode_stmt(&t, 0x16, None, &d).unwrap() else {
            panic!()
        };
        assert!(matches!(&expr.tokens[0], Token::Value(Value::Call(c)) if c.opcode == 0x1069));
    }

    #[test]
    fn numbers_read_as_far_as_they_go() {
        let t = tables();
        // `1, 2.5x 3e2 4e` (commas and stray letters left by the GECK).
        let e = decode_expr(&t, b" 1, 2.5x 3e2 4e").unwrap();
        assert_eq!(
            e.tokens,
            vec![
                Token::Integer(1),
                Token::Number(2.5),
                Token::Number(300.0),
                Token::Integer(4)
            ]
        );
        assert!(e.stack_error, "four values and no operator");
        for (text, want) in [
            (".5", ".5"),
            ("1.", "1."),
            ("12ab", "12"),
            ("7e+1,", "7e+1"),
        ] {
            assert_eq!(number_prefix(text.as_bytes()), want);
        }
    }

    #[test]
    fn decodes_set_and_begin_and_else() {
        let t = tables();
        let d = hex("72 02 00 73 01 00 02 00 20 30");
        assert_eq!(
            decode_stmt(&t, 0x15, None, &d).unwrap(),
            Stmt::Set {
                target: Value::RefLocal {
                    reference: 2,
                    kind: b's',
                    index: 1
                },
                expr: Expr {
                    tokens: vec![Token::Integer(0)],
                    stack_error: false
                }
            }
        );
        let d = hex("1a 00 4c 00 00 00 01 00 72 03 00");
        assert_eq!(
            decode_stmt(&t, 0x10, None, &d).unwrap(),
            Stmt::Begin {
                block: 0x1A,
                skip: 0x4C,
                args: vec![Arg::Form(3)]
            }
        );
        assert_eq!(
            decode_stmt(&t, 0x17, None, &[0x57, 0]).unwrap(),
            Stmt::Else { jump: 0x57 }
        );
        assert_eq!(decode_stmt(&t, 0x19, None, &[]).unwrap(), Stmt::EndIf);
    }

    #[test]
    fn decodes_user_defined_function_parameters() {
        let t = tables();
        // Begin Function {a b}: locals 3 (integer) and 7 (reference).
        let d = hex("0d 00 20 00 00 00 01 02 03 00 01 07 00 04 00");
        assert_eq!(
            decode_stmt(&t, 0x10, None, &d).unwrap(),
            Stmt::Begin {
                block: FUNCTION_BLOCK,
                skip: 0x20,
                args: vec![Arg::FunctionParams {
                    version: 1,
                    params: vec![(3, 1), (7, 4)],
                    extra: vec![],
                }]
            }
        );
        // No parameters.
        let d = hex("0d 00 20 00 00 00 01 00 00");
        assert!(matches!(
            decode_stmt(&t, 0x10, None, &d).unwrap(),
            Stmt::Begin { args, .. } if args == vec![Arg::FunctionParams {
                version: 1,
                params: vec![],
                extra: vec![]
            }]
        ));
        // No parameters, two extra locals (2 and 4).
        let d = hex("0d 00 20 00 00 00 01 00 02 02 00 04 00");
        assert!(matches!(
            decode_stmt(&t, 0x10, None, &d).unwrap(),
            Stmt::Begin { args, .. } if args == vec![Arg::FunctionParams {
                version: 1,
                params: vec![],
                extra: vec![2, 4]
            }]
        ));
        // Too short for its count, or bytes left over.
        assert!(decode_stmt(&t, 0x10, None, &hex("0d 00 20 00 00 00 01 02 03 00 01")).is_err());
        assert!(decode_stmt(&t, 0x10, None, &hex("0d 00 20 00 00 00 01 00 00 09")).is_err());
        assert!(decode_stmt(&t, 0x10, None, &hex("0d 00 20 00 00 00 01 00 01 02")).is_err());
    }

    #[test]
    fn infix_printing_respects_precedence() {
        let t = tables();
        // (a + 2) * 3 > -b   in postfix: a 2 + 3 * b ~ >
        let d = b" s\x01\x00 2 + 3 * s\x02\x00 ~ >";
        let e = decode_expr(&t, d).unwrap();
        let s = to_infix(&e, &|v| match v {
            Value::Local { index: 1, .. } => "a".into(),
            _ => "b".into(),
        });
        assert_eq!(s, "(a + 2) * 3 > -b");
        let e = decode_expr(&t, b" 1.5 2 && 3 ||").unwrap();
        assert_eq!(to_infix(&e, &|_| String::new()), "1.5 && 2 || 3");
    }

    #[test]
    fn flags_unbalanced_and_rejects_malformed() {
        let t = tables();
        // These decode, but fail at runtime like the original.
        assert!(decode_expr(&t, b" 1 2").unwrap().stack_error);
        assert!(decode_expr(&t, b" 1 +").unwrap().stack_error);
        assert!(!decode_expr(&t, b" 1 2 +").unwrap().stack_error);
        assert!(matches!(
            decode_expr(&t, b""),
            Err(ExprError::Unbalanced { depth: 0 })
        ));
        assert!(matches!(
            decode_expr(&t, b"1"),
            Err(ExprError::MissingSpace { at: 0 })
        ));
        assert!(matches!(
            decode_stmt(&t, 0x16, None, &hex("00 00 05 00 20 31")),
            Err(ExprError::LengthMismatch {
                declared: 5,
                available: 2
            })
        ));
    }

    #[test]
    fn corrupted_statements_never_panic() {
        let t = tables();
        let bases = vec![
            hex("20 00 09 00 20 73 07 00 20 30 20 3d 3d"),
            hex("01 00 0b 00 20 58 69 10 05 00 01 00 72 01 00"),
            hex("72 02 00 73 01 00 02 00 20 30"),
            hex("1a 00 4c 00 00 00 01 00 72 03 00"),
            b" s\x01\x00 2 + 3 * s\x02\x00 ~ >".to_vec(),
        ];
        let ops = [
            0x10u16, 0x15, 0x16, 0x17, 0x18, 0x1A, 0x1069, 0x1000, 0x127F,
        ];
        let mut k = 0usize;
        fnv_testkit::fuzz(0x5C21, 50_000, &bases, |d| {
            k += 1;
            let _ = decode_stmt(&t, ops[k % ops.len()], None, &d);
            if let Ok(e) = decode_expr(&t, &d) {
                let _ = to_infix(&e, &|v| format!("{v:?}"));
            }
        });
    }
}
