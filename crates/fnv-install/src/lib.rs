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
//! * **Mod Organizer 2** (optional): given an instance folder and a profile
//!   (`Default` unless named), the Data folder is layered as MO2 presents
//!   it to the game: the real Data folder, then every enabled mod from the
//!   profile's `modlist.txt` (`+Name` enabled, `-Name` disabled, `*Name`
//!   not managed by MO2; the first line has the highest priority), then the
//!   `overwrite` folder. The load order is the profile's `plugins.txt`.
//!   This runs the owner's mods without MO2's virtual file system; started
//!   from MO2, the plain Data folder already looks like this.
//! * **Content sets** ([`content`]): mods the engine loads as part of the
//!   game, from `.cset` files in a folder given explicitly, `FNV_CONTENT`,
//!   or `content` beside the engine's executable. A complete, enabled set
//!   joins the load order after the official masters (unless the load order
//!   already lists its plugins) and the folders holding its files join the
//!   Data folder just above the real one, below any mod manager's mods.

#![forbid(unsafe_code)]

use fnv_esm::{LoadOrder, Plugin};
use fnv_vfs::Vfs;

pub mod content;
pub mod ini;
pub use content::{ContentSet, Presence};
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
    /// A Mod Organizer 2 instance folder (holding `mods`, `profiles` and
    /// `overwrite`).
    pub mo2: Option<PathBuf>,
    /// Its profile; `Default` when not given.
    pub profile: Option<String>,
    /// The folder of content-set files.
    pub content: Option<PathBuf>,
    /// Content-set ids the player turned off.
    pub disabled_sets: Vec<String>,
}

/// A content set and what became of it.
#[derive(Debug, Clone)]
pub struct SetStatus {
    pub set: ContentSet,
    pub presence: Presence,
    /// The player has not turned it off.
    pub enabled: bool,
    /// Masters its plugins name that the game would not load, as
    /// (plugin, master).
    pub missing_masters: Vec<(String, String)>,
    /// It is part of this game: enabled, complete, its plugins' masters
    /// load, and every set it requires is active.
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct Install {
    pub data: PathBuf,
    /// The folders that make up the Data folder, lowest priority first
    /// (just `data` without a mod manager).
    pub layers: Vec<PathBuf>,
    pub exe: Option<PathBuf>,
    /// Active plugins in load order.
    pub plugins: Vec<String>,
    /// Archives from the INI, in priority order (lowest first).
    pub ini_archives: Vec<String>,
    /// The game settings in use (empty when no INI was found).
    pub ini: Ini,
    /// Every content set found, in load order, active or not.
    pub sets: Vec<SetStatus>,
    /// Content-set files that could not be read, with why.
    pub set_errors: Vec<(PathBuf, String)>,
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

/// The mods a Mod Organizer 2 `modlist.txt` enables, lowest priority
/// first (the file lists the highest first). Lines starting `-` are
/// disabled, `*` are not MO2's (DLC it lists but does not hold), `#` are
/// comments.
pub fn parse_modlist(text: &str) -> Vec<String> {
    let mut mods: Vec<String> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix('+'))
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    mods.reverse();
    mods
}

/// The folders a Mod Organizer 2 profile layers over `data`, lowest
/// priority first.
pub fn mo2_layers(data: &Path, instance: &Path, profile: &str) -> Result<Vec<PathBuf>, String> {
    let list = instance.join("profiles").join(profile).join("modlist.txt");
    let text = std::fs::read_to_string(&list).map_err(|e| format!("{}: {e}", list.display()))?;
    let mut layers = vec![data.to_path_buf()];
    layers.extend(
        parse_modlist(&text)
            .into_iter()
            .map(|m| instance.join("mods").join(m)),
    );
    layers.push(instance.join("overwrite"));
    Ok(layers)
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

/// The file `name` in the highest of `layers` that has it.
fn find(layers: &[PathBuf], name: &str) -> Option<PathBuf> {
    layers
        .iter()
        .rev()
        .map(|l| l.join(name))
        .find(|p| p.is_file())
}

/// Every mod folder of a Mod Organizer 2 instance, enabled or not, by name.
fn mo2_mod_folders(instance: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(instance.join("mods"))
        .map(|d| {
            d.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// The masters of a set's found plugins that the game would not load: not
/// one of the set's own plugins, and not both in the load order and in a
/// folder of the Data folder. Plugins whose header cannot be read count as
/// missing themselves.
fn unloaded_masters(
    set: &ContentSet,
    presence: &Presence,
    layers: &[PathBuf],
    listed: &[String],
) -> Vec<(String, String)> {
    let own = |name: &str| {
        set.plugins
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(name))
    };
    let loads = |name: &str| {
        own(name)
            || (listed.iter().any(|n| n.eq_ignore_ascii_case(name)) && find(layers, name).is_some())
    };
    let mut out = Vec::new();
    for found in presence.found.iter().filter(|f| own(&f.name)) {
        match Plugin::read_header(&found.path) {
            Ok(Ok(header)) => out.extend(
                header
                    .masters
                    .into_iter()
                    .filter(|m| !loads(m))
                    .map(|m| (found.name.clone(), m)),
            ),
            _ => out.push((found.name.clone(), found.name.clone())),
        }
    }
    out
}

/// Locate each set, decide which are active, and add the active ones'
/// folders to `layers` (just above the real Data folder) and their plugins
/// to `listed` (after the official masters and earlier sets' plugins).
fn join_sets(
    sets: Vec<ContentSet>,
    disabled: &[String],
    mo2: Option<&Path>,
    content_dir: Option<&Path>,
    layers: &mut Vec<PathBuf>,
    listed: &mut Vec<String>,
) -> Vec<SetStatus> {
    let mut search: Vec<PathBuf> = layers.iter().rev().cloned().collect();
    if let Some(instance) = mo2 {
        search.extend(mo2_mod_folders(instance));
    }
    let order = content::load_order(&sets);
    let mut slots: Vec<Option<ContentSet>> = sets.into_iter().map(Some).collect();
    let mut out: Vec<SetStatus> = Vec::with_capacity(slots.len());
    let mut layer_at = 1.min(layers.len());
    let mut plugin_at = listed
        .iter()
        .rposition(|n| OFFICIAL_MASTERS.iter().any(|m| m.eq_ignore_ascii_case(n)))
        .map_or(0, |i| i + 1);
    for i in order {
        let Some(set) = slots[i].take() else { continue };
        let mut folders = search.clone();
        if let Some(dir) = content_dir {
            folders.push(dir.join(&set.id));
        }
        let presence = set.locate(&folders);
        let enabled = !disabled.iter().any(|d| d == &set.id);
        let missing_masters = unloaded_masters(&set, &presence, layers, listed);
        let active = enabled
            && presence.complete()
            && missing_masters.is_empty()
            && set
                .requires
                .iter()
                .all(|r| out.iter().any(|s| &s.set.id == r && s.active));
        if active {
            for folder in presence.folders() {
                if !layers.contains(&folder) {
                    layers.insert(layer_at, folder);
                    layer_at += 1;
                }
            }
            for found in &presence.found {
                let is_plugin = set.plugins.iter().any(|p| p.name == found.name);
                if !is_plugin {
                    continue;
                }
                match listed
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&found.name))
                {
                    Some(at) => plugin_at = plugin_at.max(at + 1),
                    None => {
                        listed.insert(plugin_at, found.name.clone());
                        plugin_at += 1;
                    }
                }
            }
        }
        out.push(SetStatus {
            set,
            presence,
            enabled,
            missing_masters,
            active,
        });
    }
    out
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

        let profile = paths.profile.as_deref().unwrap_or("Default");
        let mut layers = match &paths.mo2 {
            Some(instance) => mo2_layers(&data, instance, profile)?,
            None => vec![data.clone()],
        };
        let listed = paths
            .plugins_txt
            .clone()
            .or_else(|| {
                let p = paths.mo2.as_ref()?.join("profiles").join(profile);
                Some(p.join("plugins.txt")).filter(|p| p.is_file())
            })
            .or_else(|| user_file("LOCALAPPDATA", &["FalloutNV", "plugins.txt"]))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| parse_plugins_txt(&t))
            .unwrap_or_else(|| OFFICIAL_MASTERS.iter().map(|s| s.to_string()).collect());
        let content_dir = paths
            .content
            .clone()
            .or_else(|| std::env::var_os("FNV_CONTENT").map(PathBuf::from))
            .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("content")));
        let (sets, set_errors) = match &content_dir {
            Some(dir) => content::read_sets(dir),
            None => (Vec::new(), Vec::new()),
        };
        let mut listed = listed;
        let sets = join_sets(
            sets,
            &paths.disabled_sets,
            paths.mo2.as_deref(),
            content_dir.as_deref(),
            &mut layers,
            &mut listed,
        );
        let plugins = game_order(listed)
            .into_iter()
            .filter(|n| find(&layers, n).is_some())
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
            layers,
            exe,
            plugins,
            ini_archives: ini.archive_list().unwrap_or_default(),
            ini,
            sets,
            set_errors,
        })
    }

    /// Where a plugin file is: the highest layer holding it (the Data
    /// folder's path if none does).
    pub fn plugin_path(&self, name: &str) -> PathBuf {
        find(&self.layers, name).unwrap_or_else(|| self.data.join(name))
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
        Vfs::for_layers(&self.layers, &self.ini_archives, &self.plugins).map_err(|e| e.to_string())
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

    #[test]
    fn modlist_enables_mods_highest_priority_first() {
        let t = "# This file was automatically generated by Mod Organizer.\r\n\
                 +Top Mod\r\n-Disabled\r\n*DLC: DeadMoney\r\n+Bottom Mod\r\n";
        assert_eq!(parse_modlist(t), vec!["Bottom Mod", "Top Mod"]);
    }

    #[test]
    fn mo2_profile_layers_mods_over_data() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-install");
        let root = scratch.path();
        let data = root.join("Data");
        let mo2 = root.join("MO2");
        let profile = mo2.join("profiles").join("Quests");
        for dir in [
            &data,
            &profile,
            &mo2.join("mods").join("Big"),
            &mo2.join("overwrite"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(data.join("FalloutNV.esm"), b"").unwrap();
        std::fs::write(mo2.join("mods").join("Big").join("Big.esm"), b"").unwrap();
        std::fs::write(profile.join("modlist.txt"), "+Big\n-Off\n").unwrap();
        std::fs::write(
            profile.join("plugins.txt"),
            "FalloutNV.esm\nBig.esm\nGone.esp\n",
        )
        .unwrap();
        let install = Install::locate(&InstallPaths {
            data: Some(data.clone()),
            mo2: Some(mo2.clone()),
            profile: Some("Quests".into()),
            ini: Some(root.join("none.ini")),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(install.plugins, vec!["FalloutNV.esm", "Big.esm"]);
        assert_eq!(
            install.layers,
            vec![
                data.clone(),
                mo2.join("mods").join("Big"),
                mo2.join("overwrite")
            ]
        );
        assert_eq!(
            install.plugin_path("Big.esm"),
            mo2.join("mods").join("Big").join("Big.esm")
        );
        assert_eq!(
            install.plugin_path("FalloutNV.esm"),
            data.join("FalloutNV.esm")
        );
        // A profile that does not exist is an error, not an empty order.
        assert!(Install::locate(&InstallPaths {
            data: Some(data),
            mo2: Some(mo2),
            profile: Some("Nope".into()),
            ..Default::default()
        })
        .is_err());
    }

    /// A plugin file holding only a header record that names `masters`.
    fn plugin_with(masters: &[&str]) -> Vec<u8> {
        let mut body = Vec::new();
        for m in masters {
            let data = [m.as_bytes(), b"\0"].concat();
            body.extend(b"MAST");
            body.extend((data.len() as u16).to_le_bytes());
            body.extend(data);
        }
        let mut out = b"TES4".to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend([0u8; 16]);
        out.extend(body);
        out
    }

    #[test]
    fn content_sets_join_the_game() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-install");
        let root = scratch.path();
        let data = root.join("Data");
        let sets = root.join("content");
        let mo2 = root.join("MO2");
        let profile = mo2.join("profiles").join("Default");
        let quest = mo2.join("mods").join("Quest Mod");
        let own = sets.join("own");
        for dir in [&data, &profile, &quest, &own, &mo2.join("overwrite")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for (dir, file, masters) in [
            (&data, "FalloutNV.esm", &[][..]),
            (&data, "DeadMoney.esm", &["FalloutNV.esm"]),
            (&data, "User.esp", &["FalloutNV.esm"]),
            (&quest, "Quest.esm", &["FalloutNV.esm", "Own.esm"]),
            (&quest, "Quest - Main.bsa", &[]),
            (&own, "Own.esm", &["FalloutNV.esm"]),
            (&quest, "Broken.esm", &["FalloutNV.esm", "Absent.esm"]),
        ] {
            std::fs::write(dir.join(file), plugin_with(masters)).unwrap();
        }
        // The quest mod is installed in MO2 but switched off there.
        std::fs::write(profile.join("modlist.txt"), "-Quest Mod\n").unwrap();
        std::fs::write(
            profile.join("plugins.txt"),
            "FalloutNV.esm\nDeadMoney.esm\nUser.esp\n",
        )
        .unwrap();
        std::fs::write(
            sets.join("quest.cset"),
            "id = quest\nplugin = Quest.esm\narchive = Quest - Main.bsa\nafter = own\n",
        )
        .unwrap();
        std::fs::write(sets.join("own.cset"), "id = own\nplugin = Own.esm\n").unwrap();
        std::fs::write(
            sets.join("broken.cset"),
            "id = broken\nplugin = Broken.esm\n",
        )
        .unwrap();
        std::fs::write(
            sets.join("needs.cset"),
            "id = needs\nplugin = Needs.esm\nrequires = quest\n",
        )
        .unwrap();
        std::fs::write(
            sets.join("later.cset"),
            "id = later\nplugin = Own.esm\nrequires = needs\n",
        )
        .unwrap();
        let locate = |disabled: Vec<String>| {
            Install::locate(&InstallPaths {
                data: Some(data.clone()),
                mo2: Some(mo2.clone()),
                ini: Some(root.join("none.ini")),
                content: Some(sets.clone()),
                disabled_sets: disabled,
                ..Default::default()
            })
            .unwrap()
        };
        let install = locate(Vec::new());
        assert_eq!(
            install.plugins,
            vec![
                "FalloutNV.esm",
                "DeadMoney.esm",
                "Own.esm",
                "Quest.esm",
                "User.esp"
            ]
        );
        assert_eq!(
            install.layers,
            vec![
                data.clone(),
                own.clone(),
                quest.clone(),
                mo2.join("overwrite")
            ]
        );
        let status = |id: &str| {
            let s = install.sets.iter().find(|s| s.set.id == id).unwrap();
            (s.active, s.presence.missing.clone())
        };
        assert_eq!(status("quest"), (true, vec![]));
        assert_eq!(status("needs"), (false, vec!["Needs.esm".to_string()]));
        assert!(!status("later").0, "needs a set that is not active");
        let broken = install.sets.iter().find(|s| s.set.id == "broken").unwrap();
        assert!(!broken.active);
        assert_eq!(
            broken.missing_masters,
            vec![("Broken.esm".to_string(), "Absent.esm".to_string())]
        );

        let off = locate(vec!["quest".into()]);
        assert_eq!(
            off.plugins,
            vec!["FalloutNV.esm", "DeadMoney.esm", "Own.esm", "User.esp"]
        );
        assert!(!off.layers.contains(&quest));
    }
}
