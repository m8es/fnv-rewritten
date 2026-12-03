//! The script engine: command tables, bytecode decoding and, in time, the
//! VM and the FNVSE64 script extender (see `docs/fnvse64.md`).

#![forbid(unsafe_code)]

pub mod args;
pub mod disasm;
pub mod exe;
pub mod expr;
pub mod program;
pub mod registry;
pub mod vm;

pub use args::{decode_call, Arg, ArgError, Call, Value};
pub use exe::{ExeError, ExeTables, ParamKind, RawCommand, RawParam};
pub use expr::{decode_expr, decode_stmt, to_infix, Expr, ExprError, Op, Stmt, Token};
