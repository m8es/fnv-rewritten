//! The script engine: command tables, bytecode decoding and, in time, the
//! VM and the FNVSE64 script extender (see `docs/fnvse64.md`).

pub mod args;
pub mod exe;

pub use args::{decode_call, Arg, ArgError, Call, Value};
pub use exe::{ExeError, ExeTables, ParamKind, RawCommand, RawParam};
