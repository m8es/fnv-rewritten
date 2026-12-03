//! The script engine: command tables, bytecode decoding and, in time, the
//! VM and the FNVSE64 script extender (see `docs/fnvse64.md`).

pub mod exe;

pub use exe::{ExeError, ExeTables, RawCommand, RawParam};
