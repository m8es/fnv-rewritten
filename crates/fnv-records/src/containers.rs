//! What containers and actors hold (`CNTO`), and form lists (`FLST`).
//!
//! * `CNTO` (8 bytes, repeated) on `CONT`, `NPC_` and `CREA` records: an
//!   item (or leveled item list) and a count.
//! * `FLST`: `LNAM` (4 bytes, repeated), the listed forms in order.

use super::{form, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{GlobalFormId, Record, Result};

/// The `CNTO` entries of a container or actor record: (item, count).
/// Entries naming form 0 are left out.
pub fn contents(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Vec<(GlobalFormId, i32)>> {
    let mut items = Vec::new();
    for s in rec.subrecords()? {
        if &s.sig.0 == b"CNTO" {
            let mut r = sized(&s, "CNTO", 8)?;
            let item = super::resolve(owner, r.u32()?);
            let count = r.i32()?;
            if let Some(item) = item {
                items.push((item, count));
            }
        }
    }
    Ok(items)
}

/// A form list (`FLST`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormList {
    pub editor_id: Option<String>,
    pub forms: Vec<GlobalFormId>,
}

impl FormList {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut list = FormList::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => list.editor_id = Some(s.as_zstring()),
                b"LNAM" => list.forms.extend(form(owner, &s, "FLST/LNAM")?),
                _ => {}
            }
        }
        Ok(list)
    }
}
