//! Reputations (`REPU`): how a faction or town regards the player.
//!
//! `DATA` is one float, the most fame (or infamy) the reputation can
//! reach. The current fame and infamy are run-time state, both starting
//! at zero.

use super::sized;
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Record, Result};

/// A reputation (`REPU`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reputation {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    /// Upper limit of fame and of infamy.
    pub max: f32,
}

impl Reputation {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut rep = Reputation::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => rep.editor_id = Some(s.as_zstring()),
                b"FULL" => rep.name = Some(s.as_zstring()),
                b"DATA" => rep.max = sized(&s, "REPU/DATA", 4)?.f32()?,
                _ => {}
            }
        }
        Ok(rep)
    }
}
