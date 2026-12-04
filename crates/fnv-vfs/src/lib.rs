//! The game's virtual file system: every asset path resolves to the
//! highest-priority source.
//!
//! Priority, lowest to highest:
//!
//! 1. Archives named in the INI's `[Archive] SArchiveList`, in list order.
//! 2. Archives belonging to plugins, in plugin load order. A plugin
//!    `Name.esm`/`Name.esp` owns `Name.bsa` and `Name - Anything.bsa`.
//! 3. Loose files under `Data`, when `bInvalidateOlderFiles=1` (the shipped
//!    default and what every modern setup uses). Without it, a loose file
//!    only wins if it's newer than the archive that also has it; that mode
//!    isn't needed in practice and isn't implemented.
//!
//! Later archives override earlier ones for the same path. Lookups are
//! case-insensitive and accept either slash, like the game.
//!
//! The Data folder may be several folders layered by a mod manager
//! ([`Vfs::for_layers`]): the same rules hold, with each name taken from
//! the highest layer that has it.

#![forbid(unsafe_code)]

use fnv_bsa::{normalize, Archive};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Archive {
        path: PathBuf,
        source: fnv_bsa::Error,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Archive { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Where a path resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Loose(PathBuf),
    /// Index into [`Vfs::archives`].
    Archive(usize),
}

pub struct MountedArchive {
    pub name: String,
    pub archive: Arc<Archive>,
}

#[derive(Default)]
pub struct Vfs {
    archives: Vec<MountedArchive>,
    /// Normalised path -> winning source.
    index: HashMap<String, Source>,
}

impl fmt::Debug for Vfs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vfs")
            .field(
                "archives",
                &self.archives.iter().map(|a| &a.name).collect::<Vec<_>>(),
            )
            .field("paths", &self.index.len())
            .finish()
    }
}

/// Archives in `data_dir` that belong to `plugin` (e.g. `DeadMoney.esm` ->
/// `DeadMoney - Main.bsa`, `DeadMoney - Sounds.bsa`), sorted by name.
pub fn plugin_archives(data_dir: &Path, plugin: &str) -> Result<Vec<String>> {
    let stem = plugin
        .rsplit_once('.')
        .map_or(plugin, |(s, _)| s)
        .to_ascii_lowercase();
    let mut out = Vec::new();
    let rd = std::fs::read_dir(data_dir).map_err(|source| Error::Io {
        path: data_dir.into(),
        source,
    })?;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        let Some(base) = lower.strip_suffix(".bsa") else {
            continue;
        };
        if base == stem
            || base
                .strip_prefix(&stem)
                .is_some_and(|rest| rest.starts_with(" - "))
        {
            out.push(name);
        }
    }
    out.sort_by_key(|n| n.to_ascii_lowercase());
    Ok(out)
}

impl Vfs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build the game's VFS: INI archives, then each plugin's archives in
    /// load order, then loose files. Missing INI archives are skipped (the
    /// game does the same).
    pub fn for_game(data_dir: &Path, ini_archives: &[String], plugins: &[String]) -> Result<Self> {
        Self::for_layers(&[data_dir.to_path_buf()], ini_archives, plugins)
    }

    /// As [`Vfs::for_game`] over a Data folder made of layered folders,
    /// lowest priority first, as a mod manager presents them (Mod
    /// Organizer 2: the game's Data, then each enabled mod by priority,
    /// then its overwrite folder). A top-level file (an archive) is taken
    /// from the highest layer that has it; loose files of higher layers
    /// override those of lower ones.
    pub fn for_layers(
        layers: &[PathBuf],
        ini_archives: &[String],
        plugins: &[String],
    ) -> Result<Self> {
        let mut vfs = Vfs::new();
        let mut seen = std::collections::HashSet::new();
        let top = |name: &str| {
            layers
                .iter()
                .rev()
                .map(|l| l.join(name))
                .find(|p| p.is_file())
        };
        for name in ini_archives {
            if let Some(path) = top(name) {
                if seen.insert(name.to_ascii_lowercase()) {
                    vfs.mount_archive(&path)?;
                }
            }
        }
        for plugin in plugins {
            let mut names = Vec::new();
            for layer in layers.iter().filter(|l| l.is_dir()) {
                names.extend(plugin_archives(layer, plugin)?);
            }
            names.sort_by_key(|n| n.to_ascii_lowercase());
            names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            for name in names {
                if seen.insert(name.to_ascii_lowercase()) {
                    if let Some(path) = top(&name) {
                        vfs.mount_archive(&path)?;
                    }
                }
            }
        }
        for layer in layers.iter().filter(|l| l.is_dir()) {
            vfs.mount_loose(layer)?;
        }
        Ok(vfs)
    }

    /// Add an archive above everything mounted so far.
    pub fn mount_archive(&mut self, path: &Path) -> Result<()> {
        let archive = Archive::open(path).map_err(|source| Error::Archive {
            path: path.into(),
            source,
        })?;
        let i = self.archives.len();
        for e in archive.entries() {
            self.index.insert(e.path.clone(), Source::Archive(i));
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.archives.push(MountedArchive {
            name,
            archive: Arc::new(archive),
        });
        Ok(())
    }

    /// Add every loose file under `dir` above everything mounted so far.
    /// Archives and plugin files themselves are not added as assets.
    pub fn mount_loose(&mut self, dir: &Path) -> Result<()> {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let rd = std::fs::read_dir(&d).map_err(|source| Error::Io {
                path: d.clone(),
                source,
            })?;
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_dir() {
                    stack.push(path);
                    continue;
                }
                let rel = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy();
                let key = normalize(&rel);
                if d == dir && [".bsa", ".esm", ".esp"].iter().any(|x| key.ends_with(x)) {
                    continue;
                }
                self.index.insert(key, Source::Loose(path));
            }
        }
        Ok(())
    }

    pub fn archives(&self) -> &[MountedArchive] {
        &self.archives
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Where `path` resolves to, if anywhere.
    pub fn resolve(&self, path: &str) -> Option<&Source> {
        self.index.get(&normalize(path))
    }

    pub fn exists(&self, path: &str) -> bool {
        self.resolve(path).is_some()
    }

    /// Read a file's full contents.
    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let key = normalize(path);
        match self.index.get(&key) {
            None => Ok(None),
            Some(Source::Loose(p)) => std::fs::read(p).map(Some).map_err(|source| Error::Io {
                path: p.clone(),
                source,
            }),
            Some(Source::Archive(i)) => {
                let m = &self.archives[*i];
                m.archive.read_path(&key).map_err(|source| Error::Archive {
                    path: m.name.clone().into(),
                    source,
                })
            }
        }
    }

    /// All paths, unordered.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Minimal uncompressed archive with the given (folder, name, data) files.
    fn bsa(files: &[(&str, &str, &[u8])]) -> Vec<u8> {
        let mut folders: Vec<&str> = files.iter().map(|f| f.0).collect();
        folders.dedup();
        let fnl: usize = folders.iter().map(|f| f.len() + 1).sum();
        let nl: usize = files.iter().map(|f| f.1.len() + 1).sum();
        let mut out = b"BSA\0".to_vec();
        for v in [
            104u32,
            36,
            3,
            folders.len() as u32,
            files.len() as u32,
            fnl as u32,
            nl as u32,
            0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for f in &folders {
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(
                &(files.iter().filter(|x| x.0 == *f).count() as u32).to_le_bytes(),
            );
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        let mut off = out.len() + folders.len() + fnl + files.len() * 16 + nl;
        for f in &folders {
            out.push((f.len() + 1) as u8);
            out.extend_from_slice(f.as_bytes());
            out.push(0);
            for x in files.iter().filter(|x| x.0 == *f) {
                out.extend_from_slice(&0u64.to_le_bytes());
                out.extend_from_slice(&(x.2.len() as u32).to_le_bytes());
                out.extend_from_slice(&(off as u32).to_le_bytes());
                off += x.2.len();
            }
        }
        for f in files {
            out.extend_from_slice(f.1.as_bytes());
            out.push(0);
        }
        for f in &folders {
            for x in files.iter().filter(|x| x.0 == *f) {
                out.extend_from_slice(x.2);
            }
        }
        out
    }

    fn write(path: &Path, data: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(path)
            .unwrap()
            .write_all(data)
            .unwrap();
    }

    #[test]
    fn priority_is_ini_then_plugins_then_loose() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-vfs");
        let data = scratch.path();
        write(
            &data.join("Base - Meshes.bsa"),
            &bsa(&[
                ("meshes", "a.nif", b"base a"),
                ("meshes", "b.nif", b"base b"),
                ("meshes", "c.nif", b"base c"),
            ]),
        );
        write(
            &data.join("Dlc - Main.bsa"),
            &bsa(&[("meshes", "b.nif", b"dlc b"), ("meshes", "c.nif", b"dlc c")]),
        );
        write(&data.join("Dlc.esm"), b"");
        write(
            &data.join("Unrelated - Main.bsa"),
            &bsa(&[("meshes", "a.nif", b"unrelated")]),
        );
        write(&data.join("Meshes").join("C.NIF"), b"loose c");

        let vfs = Vfs::for_game(
            data,
            &["Base - Meshes.bsa".into(), "Missing.bsa".into()],
            &["Dlc.esm".into()],
        )
        .unwrap();
        assert_eq!(
            vfs.archives().len(),
            2,
            "unrelated and missing archives are not mounted"
        );
        assert_eq!(vfs.read("meshes/a.nif").unwrap().unwrap(), b"base a");
        assert_eq!(vfs.read("MESHES\\B.nif").unwrap().unwrap(), b"dlc b");
        assert_eq!(vfs.read("meshes\\c.nif").unwrap().unwrap(), b"loose c");
        assert!(matches!(
            vfs.resolve("meshes\\c.nif"),
            Some(Source::Loose(_))
        ));
        assert!(vfs.read("meshes\\zzz.nif").unwrap().is_none());
        assert!(!vfs.exists("dlc.esm"), "plugins are not assets");
        assert_eq!(vfs.len(), 3);
    }

    #[test]
    fn finds_plugin_archives_by_name() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-vfs");
        let data = scratch.path();
        for n in [
            "DeadMoney - Main.bsa",
            "deadmoney - sounds.BSA",
            "DeadMoney.bsa",
            "DeadMoneyExtra - Main.bsa",
            "Other.bsa",
        ] {
            write(&data.join(n), b"");
        }
        assert_eq!(
            plugin_archives(data, "DeadMoney.esm").unwrap(),
            vec![
                "DeadMoney - Main.bsa",
                "deadmoney - sounds.BSA",
                "DeadMoney.bsa"
            ]
        );
    }

    #[test]
    fn layers_override_lower_layers() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-vfs");
        let data = scratch.path().join("Data");
        let modded = scratch.path().join("mods").join("Big Mod");
        let overwrite = scratch.path().join("overwrite");
        write(
            &data.join("Base - Meshes.bsa"),
            &bsa(&[
                ("meshes", "a.nif", b"base a"),
                ("meshes", "b.nif", b"base b"),
            ]),
        );
        write(&data.join("meshes").join("l.nif"), b"data loose");
        write(&data.join("meshes").join("o.nif"), b"data o");
        // The mod brings its plugin's archive and a loose file over Data's.
        write(&modded.join("Big.esm"), b"");
        write(
            &modded.join("Big - Main.bsa"),
            &bsa(&[("meshes", "b.nif", b"mod b"), ("meshes", "m.nif", b"mod m")]),
        );
        write(&modded.join("Meshes").join("L.nif"), b"mod loose");
        write(&modded.join("meshes").join("o.nif"), b"mod o");
        write(&overwrite.join("meshes").join("o.nif"), b"overwrite o");
        let layers = [data, modded, overwrite, scratch.path().join("missing")];
        let vfs = Vfs::for_layers(
            &layers,
            &["Base - Meshes.bsa".into()],
            &["FalloutNV.esm".into(), "Big.esm".into()],
        )
        .unwrap();
        assert_eq!(vfs.archives().len(), 2);
        assert_eq!(vfs.read("meshes\\a.nif").unwrap().unwrap(), b"base a");
        assert_eq!(vfs.read("meshes\\b.nif").unwrap().unwrap(), b"mod b");
        assert_eq!(vfs.read("meshes\\m.nif").unwrap().unwrap(), b"mod m");
        assert_eq!(vfs.read("meshes\\l.nif").unwrap().unwrap(), b"mod loose");
        assert_eq!(vfs.read("meshes\\o.nif").unwrap().unwrap(), b"overwrite o");
    }
}
