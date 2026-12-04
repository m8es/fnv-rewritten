//! Physics for the engine. For now, skinned mesh physics: the format that
//! cloth, hair and accessory mods ship for the SMP framework (Skyrim's
//! HDT-SMP / FSMP, brought to New Vegas by an xNVSE plugin), read so that
//! those mods work unchanged. See `docs/physics.md`.
//!
//! * [`xml`]: a small XML reader for the framework's configuration files.
//! * [`smp`]: the `<system>` a physics XML describes, after its
//!   [`macros`] are expanded.
//! * [`sim`]: the solver that moves its bodies.
//! * [`rig`]: a system built on a character's skeleton and stepped.
//! * [`collide`]: shapes made of spheres, kept apart.

#![forbid(unsafe_code)]

pub mod collide;
pub mod macros;
pub mod rig;
pub mod sim;
pub mod smp;
pub mod xml;
