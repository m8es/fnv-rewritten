//! Locating and opening a Fallout: New Vegas install.
//!
//! * **Data folder**: given explicitly, or `FNV_DATA`.
//! * **Load order**: `%LOCALAPPDATA%\FalloutNV\plugins.txt` when present
//!   (lines may start with `*`; `#` starts a comment), otherwise the official
//!   masters that exist. `FalloutNV.esm` is always first, and masters (`.esm`)
//!   load before plugins (`.esp`), as in the game.
//! * **Settings**: the first INI found of an explicit one,
//!   `Documents\My Games\FalloutNV\Fallout.ini`, and `Fallout_default.ini`
//!   next to the Data folder. Its `[Archive] SArchiveList` gives the base
//!   archives.
//! * **Executable**: given explicitly, `FNV_EXE`, or `FalloutNV.exe` next
//!   to the Data folder.

#![forbid(unsafe_code)]

use fnv_esm::{LoadOrder, Plugin};
use fnv_vfs::Vfs;

pub mod ini;
pub use ini::Ini;
use std::path::{Path, PathBuf};

/// Official masters in the order the launcher activates them.
pub const OFFICIAL_MASTERS: &[&str] = &[
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

/// Where things are. Fields left `None` use the defaults described above.
#[derive(Debug, Clone, Default)]
pub struct InstallPaths {
    pub data: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub plugins_txt: Option<PathBuf>,
    pub ini: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Install {
    pub data: PathBuf,
    pub exe: Option<PathBuf>,
    /// Active plugins in load order.
    pub plugins: Vec<String>,
    /// Archives from the INI, in priority order (lowest first).
    pub ini_archives: Vec<String>,
    /// The game settings in use (empty when no INI was found).
    pub ini: Ini,
}

fn user_file(var: &str, rest: &[&str]) -> Option<PathBuf> {
    let mut p = PathBuf::from(std::env::var_os(var)?);
    p.extend(rest);
    p.is_file().then_some(p)
}

/// Parse plugins.txt text into an ordered, de-duplicated list.
pub fn parse_plugins_txt(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let name = line.trim().trim_start_matches('*').trim();
        if name.is_empty() || name.starts_with('#') {
            continue;
        }
        if !out.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            out.push(name.to_string());
        }
    }
    out
}

/// Put the list in the game's order: FalloutNV.esm first, masters before
/// plugins, otherwise keeping the given order.
pub fn game_order(mut names: Vec<String>) -> Vec<String> {
    if !names
        .iter()
        .any(|n| n.eq_ignore_ascii_case("FalloutNV.esm"))
    {
        names.insert(0, "FalloutNV.esm".into());
    }
    names.sort_by_key(|n| {
        let lower = n.to_ascii_lowercase();
        (lower != "falloutnv.esm", !lower.ends_with(".esm"))
    });
    names
}

impl Install {
    /// Resolve every path. Fails only if there is no Data folder.
    pub fn locate(paths: &InstallPaths) -> Result<Self, String> {
        let data = paths
            .data
            .clone()
            .or_else(|| std::env::var_os("FNV_DATA").map(PathBuf::from))
            .ok_or("no Data folder: pass --data or set FNV_DATA")?;
        if !data.is_dir() {
            return Err(format!("{} is not a folder", data.display()));
        }
        let exe = paths
            .exe
            .clone()
            .or_else(|| std::env::var_os("FNV_EXE").map(PathBuf::from))
            .or_else(|| Some(data.parent()?.join("FalloutNV.exe")))
            .filter(|p| p.is_file());

        let listed = paths
            .plugins_txt
            .clone()
            .or_else(|| user_file("LOCALAPPDATA", &["FalloutNV", "plugins.txt"]))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| parse_plugins_txt(&t))
            .unwrap_or_else(|| OFFICIAL_MASTERS.iter().map(|s| s.to_string()).collect());
        let plugins = game_order(listed)
            .into_iter()
            .filter(|n| data.join(n).is_file())
            .collect();

        let ini_candidates = [
            paths.ini.clone(),
            user_file(
                "USERPROFILE",
                &["Documents", "My Games", "FalloutNV", "Fallout.ini"],
            ),
            data.parent().map(|p| p.join("Fallout_default.ini")),
        ];
        let ini = ini_candidates
            .into_iter()
            .flatten()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .map(|t| Ini::parse(&t))
            .unwrap_or_default();
        Ok(Self {
            data,
            exe,
            plugins,
            ini_archives: ini.archive_list().unwrap_or_default(),
            ini,
        })
    }

    pub fn plugin_path(&self, name: &str) -> PathBuf {
        self.data.join(name)
    }

    /// Open every active plugin into a load order.
    pub fn load_order(&self) -> Result<LoadOrder, String> {
        let mut lo = LoadOrder::new();
        for n in &self.plugins {
            let plugin = Plugin::open(self.plugin_path(n))
                .map_err(|e| format!("{n}: {e}"))?
                .map_err(|e| format!("{n}: {e}"))?;
            lo.add(n.clone(), plugin).map_err(|e| e.to_string())?;
        }
        Ok(lo)
    }

    /// Mount archives and loose files as the game would.
    pub fn vfs(&self) -> Result<Vfs, String> {
        Vfs::for_game(&self.data, &self.ini_archives, &self.plugins).map_err(|e| e.to_string())
    }

    pub fn data_dir(&self) -> &Path {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_txt_parsing() {
        let t = "# comment\n*FalloutNV.esm\n\n*MyMod.esp\nDeadMoney.esm\nmymod.ESP\n";
        assert_eq!(
            parse_plugins_txt(t),
            vec!["FalloutNV.esm", "MyMod.esp", "DeadMoney.esm"]
        );
    }

    #[test]
    fn masters_load_first_and_falloutnv_leads() {
        let order = game_order(vec![
            "A.esp".into(),
            "DeadMoney.esm".into(),
            "B.esp".into(),
            "Z.esm".into(),
        ]);
        assert_eq!(
            order,
            vec!["FalloutNV.esm", "DeadMoney.esm", "Z.esm", "A.esp", "B.esp"]
        );
    }

    #[test]
    fn locate_uses_defaults_next_to_data() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-install");
        let root = scratch.path();
        let data = root.join("Data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("FalloutNV.esm"), b"").unwrap();
        std::fs::write(
            root.join("Fallout_default.ini"),
            "[Archive]\nSArchiveList=A.bsa, B.bsa\n",
        )
        .unwrap();
        std::fs::write(root.join("plugins.txt"), "FalloutNV.esm\nMissing.esp\n").unwrap();
        let i = Install::locate(&InstallPaths {
            data: Some(data.clone()),
            plugins_txt: Some(root.join("plugins.txt")),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            i.plugins,
            vec!["FalloutNV.esm"],
            "missing plugins are dropped"
        );
        assert_eq!(i.ini_archives, vec!["A.bsa", "B.bsa"]);
        // No executable beside Data; one named by FNV_EXE in the tester's
        // environment may still be found.
        assert!(i.exe.is_none() || std::env::var_os("FNV_EXE").is_some());
        assert!(Install::locate(&InstallPaths {
            data: Some(root.join("nope")),
            ..Default::default()
        })
        .is_err());
    }
}
