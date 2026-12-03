//! Load order: many plugins merged into one form-ID space.
//!
//! Inside a file, a form ID's top byte indexes that file's own master list,
//! and the value equal to the number of masters means "this file". When a
//! load order is assembled, every file gets a global index (its position),
//! and each local index is remapped to the global index of the master it
//! names. Local indices past the file itself are treated as the file itself,
//! which is how the game handles them. Index 0xFF is reserved for forms
//! created at runtime, so at most 255 plugins can be loaded.

use crate::{Error, FormId, Plugin, Record, Result};
use std::collections::HashMap;
use std::fmt;

/// A form ID whose top byte is a load-order index.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct GlobalFormId(pub u32);

impl GlobalFormId {
    pub fn plugin_index(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn object_id(self) -> u32 {
        self.0 & 0x00FF_FFFF
    }
}

impl fmt::Debug for GlobalFormId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}

impl fmt::Display for GlobalFormId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOrderError {
    /// A plugin names a master that isn't loaded before it.
    MissingMaster {
        plugin: String,
        master: String,
    },
    /// The same file name was added twice.
    Duplicate(String),
    /// More than 255 plugins.
    Full,
    Parse {
        plugin: String,
        error: Error,
    },
}

impl fmt::Display for LoadOrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingMaster { plugin, master } => {
                write!(
                    f,
                    "{plugin} needs master {master}, which is not loaded before it"
                )
            }
            Self::Duplicate(p) => write!(f, "{p} is already in the load order"),
            Self::Full => write!(f, "load order is full (255 plugins)"),
            Self::Parse { plugin, error } => write!(f, "{plugin}: {error}"),
        }
    }
}

impl std::error::Error for LoadOrderError {}

pub struct LoadedPlugin {
    pub name: String,
    pub plugin: Plugin,
    /// Local master index -> global index; the last entry is the plugin itself.
    master_map: Vec<u8>,
}

impl LoadedPlugin {
    pub fn global_index(&self) -> u8 {
        *self
            .master_map
            .last()
            .expect("master map always has the plugin itself")
    }

    /// Map a form ID read from this plugin into the global space.
    pub fn resolve(&self, id: FormId) -> GlobalFormId {
        let local = (id.local_index() as usize).min(self.master_map.len() - 1);
        GlobalFormId((self.master_map[local] as u32) << 24 | id.object_id())
    }
}

/// Where one version of a record lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordLocation {
    pub plugin: u8,
    pub offset: usize,
}

#[derive(Default)]
pub struct LoadOrder {
    plugins: Vec<LoadedPlugin>,
    /// Every version of every record, in load order (last one wins).
    index: HashMap<GlobalFormId, Vec<RecordLocation>>,
}

impl LoadOrder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a plugin. Its masters must already be loaded (names compare
    /// case-insensitively, as on Windows).
    pub fn add(
        &mut self,
        name: impl Into<String>,
        plugin: Plugin,
    ) -> std::result::Result<u8, LoadOrderError> {
        let name = name.into();
        if self.plugins.len() >= 255 {
            return Err(LoadOrderError::Full);
        }
        if self.position(&name).is_some() {
            return Err(LoadOrderError::Duplicate(name));
        }
        let me = self.plugins.len() as u8;
        let mut master_map = Vec::with_capacity(plugin.header().masters.len() + 1);
        for m in &plugin.header().masters {
            let g = self
                .position(m)
                .ok_or_else(|| LoadOrderError::MissingMaster {
                    plugin: name.clone(),
                    master: m.clone(),
                })?;
            master_map.push(g);
        }
        master_map.push(me);
        let loaded = LoadedPlugin {
            name,
            plugin,
            master_map,
        };

        let mut found = Vec::new();
        loaded
            .plugin
            .for_each_record(|_, r| {
                found.push((loaded.resolve(r.form_id), r.offset));
                Ok(())
            })
            .map_err(|error| LoadOrderError::Parse {
                plugin: loaded.name.clone(),
                error,
            })?;
        for (id, offset) in found {
            self.index
                .entry(id)
                .or_default()
                .push(RecordLocation { plugin: me, offset });
        }
        self.plugins.push(loaded);
        Ok(me)
    }

    /// Global index of a loaded plugin, by file name (case-insensitive).
    pub fn position(&self, name: &str) -> Option<u8> {
        self.plugins
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
            .map(|i| i as u8)
    }

    pub fn plugins(&self) -> &[LoadedPlugin] {
        &self.plugins
    }

    pub fn plugin(&self, index: u8) -> Option<&LoadedPlugin> {
        self.plugins.get(index as usize)
    }

    /// Number of distinct forms across the whole load order.
    pub fn form_count(&self) -> usize {
        self.index.len()
    }

    /// Every version of a record, earliest first.
    pub fn versions(&self, id: GlobalFormId) -> &[RecordLocation] {
        self.index.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The winning (last-loaded) version of a record.
    pub fn get(&self, id: GlobalFormId) -> Result<Option<(&LoadedPlugin, Record<'_>)>> {
        let Some(loc) = self.versions(id).last() else {
            return Ok(None);
        };
        self.record_at(*loc).map(Some)
    }

    pub fn record_at(&self, loc: RecordLocation) -> Result<(&LoadedPlugin, Record<'_>)> {
        let p = &self.plugins[loc.plugin as usize];
        Ok((p, p.plugin.record_at(loc.offset)?))
    }

    /// Iterate all distinct forms (unordered).
    pub fn form_ids(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        self.index.keys().copied()
    }

    /// Map of lower-cased EditorID to form, using winning versions.
    ///
    /// Every record's subrecords are read (and compressed ones inflated), so
    /// the work is split across all CPU cores. Forms are processed in form-ID
    /// order and the per-thread results merged in that order, so when two
    /// forms share an EditorID the higher form ID wins, every time.
    pub fn editor_id_index(&self) -> Result<HashMap<String, GlobalFormId>> {
        let mut ids: Vec<GlobalFormId> = self.index.keys().copied().collect();
        ids.sort_unstable();
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, 16);
        let chunk = ids.len().div_ceil(threads).max(1);
        let parts: Vec<Result<Vec<(String, GlobalFormId)>>> = std::thread::scope(|scope| {
            let handles: Vec<_> = ids
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || -> Result<Vec<(String, GlobalFormId)>> {
                        let mut out = Vec::with_capacity(part.len());
                        for &id in part {
                            let Some(loc) = self.versions(id).last() else {
                                continue;
                            };
                            let (_, rec) = self.record_at(*loc)?;
                            if let Some(e) = rec.editor_id()? {
                                out.push((e.to_ascii_lowercase(), id));
                            }
                        }
                        Ok(out)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect()
        });
        let mut out = HashMap::with_capacity(self.index.len());
        for part in parts {
            out.extend(part?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut v = sig.to_vec();
        v.extend_from_slice(&(data.len() as u16).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    fn record(sig: &[u8; 4], form_id: u32, body: &[u8]) -> Vec<u8> {
        let mut v = sig.to_vec();
        v.extend_from_slice(&(body.len() as u32).to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&form_id.to_le_bytes());
        v.extend_from_slice(&[0; 8]);
        v.extend_from_slice(body);
        v
    }

    fn plugin(masters: &[&str], records: &[(u32, &str)]) -> Plugin {
        let mut hedr = 1.34f32.to_le_bytes().to_vec();
        hedr.extend_from_slice(&[0; 8]);
        let mut h = sub(b"HEDR", &hedr);
        for m in masters {
            h.extend(sub(b"MAST", format!("{m}\0").as_bytes()));
            h.extend(sub(b"DATA", &[0; 8]));
        }
        let mut file = record(b"TES4", 0, &h);
        let mut body = Vec::new();
        for (id, edid) in records {
            body.extend(record(
                b"MISC",
                *id,
                &sub(b"EDID", format!("{edid}\0").as_bytes()),
            ));
        }
        file.extend_from_slice(b"GRUP");
        file.extend_from_slice(&((body.len() + 24) as u32).to_le_bytes());
        file.extend_from_slice(b"MISC");
        file.extend_from_slice(&[0; 12]);
        file.extend(body);
        Plugin::from_bytes(file).unwrap()
    }

    fn edid(lo: &LoadOrder, id: u32) -> String {
        let (_, r) = lo.get(GlobalFormId(id)).unwrap().unwrap();
        r.editor_id().unwrap().unwrap()
    }

    #[test]
    fn remaps_masters_and_last_override_wins() {
        let mut lo = LoadOrder::new();
        lo.add(
            "Base.esm",
            plugin(&[], &[(0x000100, "Caps"), (0x000101, "Pencil")]),
        )
        .unwrap();
        lo.add(
            "Dlc.esm",
            plugin(
                &["Base.esm"],
                &[(0x000101, "PencilDlc"), (0x01000800, "Dlc")],
            ),
        )
        .unwrap();
        // Masters listed in a different order than the load order.
        lo.add(
            "Mod.esp",
            plugin(
                &["Dlc.esm", "base.ESM"],
                &[(0x01000100, "CapsMod"), (0x02000900, "New")],
            ),
        )
        .unwrap();

        assert_eq!(edid(&lo, 0x0000_0100), "CapsMod"); // Mod's local 1 = Base (global 0)
        assert_eq!(edid(&lo, 0x0000_0101), "PencilDlc");
        assert_eq!(edid(&lo, 0x0100_0800), "Dlc");
        assert_eq!(edid(&lo, 0x0200_0900), "New"); // Mod's own records get its index
        assert_eq!(lo.versions(GlobalFormId(0x100)).len(), 2);
        assert_eq!(lo.form_count(), 4);

        let idx = lo.editor_id_index().unwrap();
        assert_eq!(idx["capsmod"], GlobalFormId(0x100));
        assert!(!idx.contains_key("caps")); // overridden
    }

    #[test]
    fn out_of_range_local_index_means_the_plugin_itself() {
        let mut lo = LoadOrder::new();
        lo.add("Base.esm", plugin(&[], &[])).unwrap();
        lo.add("Odd.esp", plugin(&["Base.esm"], &[(0x0500_0123, "Odd")]))
            .unwrap();
        assert_eq!(edid(&lo, 0x0100_0123), "Odd");
    }

    #[test]
    fn rejects_missing_masters_and_duplicates() {
        let mut lo = LoadOrder::new();
        let err = lo.add("Mod.esp", plugin(&["Base.esm"], &[])).unwrap_err();
        assert_eq!(
            err,
            LoadOrderError::MissingMaster {
                plugin: "Mod.esp".into(),
                master: "Base.esm".into()
            }
        );
        lo.add("Base.esm", plugin(&[], &[])).unwrap();
        assert_eq!(
            lo.add("BASE.esm", plugin(&[], &[])).unwrap_err(),
            LoadOrderError::Duplicate("BASE.esm".into())
        );
    }
}
