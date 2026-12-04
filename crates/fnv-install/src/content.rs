//! Content sets: chosen mods that load as part of the game, without a mod list.
//!
//! A content set is a small text file the engine keeps (in its `content`
//! folder, one `.cset` per set) naming a mod's files. The files themselves
//! are always the player's own downloads; the set only says what to look
//! for and how it joins the load order (docs/mods.md, "Built-in content").
//!
//! The format is one `key = value` per line; `#` starts a comment line and
//! keys are case-insensitive:
//!
//! ```text
//! # Fallout: The Frontier
//! id = frontier
//! name = The Frontier
//! url = https://www.nexusmods.com/newvegas/mods/...
//! plugin = The Frontier.esm
//! plugin = Some Patch.esp | optional
//! archive = Frontier - Main.bsa | size=123456
//! extender = Frontier.dll
//! requires = other-set
//! after = another-set
//! ```
//!
//! * `id` (required): letters, digits, `-` and `_`; how other sets and saves
//!   name this one.
//! * `plugin` (one or more), in load order; `archive`: files the set needs.
//!   After `|`, `optional` marks a file the set works without and `size=N`
//!   the expected size in bytes (a different size is reported as another
//!   version of the mod, not refused).
//! * `extender`: a script-extender plugin (a DLL in `nvse\plugins`) the
//!   mod brings. The original's DLLs are 32-bit and never loaded; the engine
//!   provides what they do itself, so these are reported, not required:
//!   [`ENGINE_EXTENDERS`] lists the ones the engine stands in for.
//! * `requires`: a set that must be present too; `after`: a set this one
//!   loads after when both are on.
//! * `name`, `version`, `url`, `description`: what the player sees.
//!
//! Finding a set ([`ContentSet::locate`]) looks for each file in the
//! folders the game already reads (the Data folder and, under Mod Organizer
//! 2, the enabled mods), then in every mod folder of the MO2 instance
//! whether enabled or not, then in the engine's own folder for the set
//! (`content/<id>`). A set's loose files (meshes, textures) come with it:
//! the folder its plugins were found in becomes a layer of the Data folder.

use std::path::{Path, PathBuf};

/// Script-extender plugins whose work the engine does itself (none yet: the
/// extender's own commands come first; see `STATUS.md`).
pub const ENGINE_EXTENDERS: &[&str] = &[];

/// The most lines a set file may have; sets are a few dozen lines.
const MAX_LINES: usize = 4096;

/// One file a set needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetFile {
    pub name: String,
    /// The set works without it.
    pub optional: bool,
    /// Expected size in bytes, when the set records one.
    pub size: Option<u64>,
}

/// A content set as written in its file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentSet {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub url: Option<String>,
    pub description: Option<String>,
    /// Plugins in load order.
    pub plugins: Vec<SetFile>,
    pub archives: Vec<SetFile>,
    /// Script-extender plugins the mod brings (file names in `nvse\plugins`).
    pub extenders: Vec<String>,
    pub requires: Vec<String>,
    pub after: Vec<String>,
}

/// Where a set's file was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
    /// The folder it is in (a layer of the Data folder).
    pub folder: PathBuf,
    /// Its size differs from the one the set expects.
    pub other_version: bool,
}

/// What [`ContentSet::locate`] found of a set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Presence {
    pub found: Vec<Found>,
    /// Required files found nowhere.
    pub missing: Vec<String>,
    /// Optional files found nowhere.
    pub missing_optional: Vec<String>,
    /// Extender plugins the mod brings that the engine does not stand in
    /// for yet; what they add to the game will be missing.
    pub unsupported_extenders: Vec<String>,
}

impl Presence {
    /// Every required file is there.
    pub fn complete(&self) -> bool {
        self.missing.is_empty()
    }

    /// The folders holding the set's files, in the order first met.
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for f in &self.found {
            if !out.contains(&f.folder) {
                out.push(f.folder.clone());
            }
        }
        out
    }
}

/// A content set file that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for SetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for SetError {}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A file name: no folders, nothing that leaves the folder it is looked up in.
fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '|'])
        && !name.chars().any(char::is_control)
}

fn parse_file(value: &str, line: usize) -> Result<SetFile, SetError> {
    let err = |message: String| SetError { line, message };
    let mut parts = value.split('|');
    let name = parts.next().unwrap_or_default().trim().to_string();
    if !valid_file_name(&name) {
        return Err(err(format!("{name:?} is not a file name")));
    }
    let mut file = SetFile {
        name,
        optional: false,
        size: None,
    };
    for option in parts {
        let option = option.trim();
        if option.eq_ignore_ascii_case("optional") {
            file.optional = true;
        } else if let Some(n) = option.strip_prefix("size=") {
            file.size = Some(
                n.trim()
                    .parse()
                    .map_err(|_| err(format!("{n:?} is not a size")))?,
            );
        } else {
            return Err(err(format!("unknown option {option:?}")));
        }
    }
    Ok(file)
}

impl ContentSet {
    /// Read a set file's text.
    pub fn parse(text: &str) -> Result<Self, SetError> {
        let mut set = ContentSet::default();
        let mut id_line = None;
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            if line > MAX_LINES {
                return Err(SetError {
                    line,
                    message: format!("more than {MAX_LINES} lines"),
                });
            }
            let raw = raw.trim().trim_start_matches('\u{feff}');
            if raw.is_empty() || raw.starts_with('#') {
                continue;
            }
            let err = |message: String| SetError { line, message };
            let (key, value) = raw
                .split_once('=')
                .ok_or_else(|| err(format!("{raw:?} is not `key = value`")))?;
            let value = value.trim();
            let text = || Some(value.to_string()).filter(|v| !v.is_empty());
            let set_id = |v: &str| {
                valid_id(v)
                    .then(|| v.to_string())
                    .ok_or_else(|| err(format!("{v:?} is not a set id")))
            };
            match key.trim().to_ascii_lowercase().as_str() {
                "id" => {
                    if id_line.is_some() {
                        return Err(err("a second `id`".into()));
                    }
                    set.id = set_id(value)?;
                    id_line = Some(line);
                }
                "name" => set.name = value.to_string(),
                "version" => set.version = text(),
                "url" => set.url = text(),
                "description" => set.description = text(),
                "plugin" => {
                    let file = parse_file(value, line)?;
                    let lower = file.name.to_ascii_lowercase();
                    if !(lower.ends_with(".esm") || lower.ends_with(".esp")) {
                        return Err(err(format!("{:?} is not a plugin", file.name)));
                    }
                    set.plugins.push(file);
                }
                "archive" => set.archives.push(parse_file(value, line)?),
                "extender" => {
                    let file = parse_file(value, line)?;
                    if !file.name.to_ascii_lowercase().ends_with(".dll") {
                        return Err(err(format!("{:?} is not a DLL", file.name)));
                    }
                    set.extenders.push(file.name);
                }
                "requires" => set.requires.push(set_id(value)?),
                "after" => set.after.push(set_id(value)?),
                other => return Err(err(format!("unknown key {other:?}"))),
            }
        }
        if id_line.is_none() {
            return Err(SetError {
                line: 0,
                message: "no `id`".into(),
            });
        }
        if set.plugins.iter().all(|p| p.optional) {
            return Err(SetError {
                line: 0,
                message: "no required plugin".into(),
            });
        }
        if set.name.is_empty() {
            set.name = set.id.clone();
        }
        Ok(set)
    }

    /// Every file the set names: plugins, then archives.
    pub fn files(&self) -> impl Iterator<Item = &SetFile> {
        self.plugins.iter().chain(&self.archives)
    }

    /// Look for the set's files in `folders`, highest priority first (see
    /// the module documentation for the order the engine passes).
    pub fn locate(&self, folders: &[PathBuf]) -> Presence {
        let mut presence = Presence::default();
        for file in self.files() {
            let hit = folders.iter().find_map(|folder| {
                let path = folder.join(&file.name);
                let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
                Some(Found {
                    name: file.name.clone(),
                    other_version: file.size.is_some_and(|s| s != meta.len()),
                    folder: folder.clone(),
                    path,
                })
            });
            match hit {
                Some(found) => presence.found.push(found),
                None if file.optional => presence.missing_optional.push(file.name.clone()),
                None => presence.missing.push(file.name.clone()),
            }
        }
        presence.unsupported_extenders = self
            .extenders
            .iter()
            .filter(|e| !ENGINE_EXTENDERS.iter().any(|x| x.eq_ignore_ascii_case(e)))
            .cloned()
            .collect();
        presence
    }
}

/// Read every `.cset` file in `dir`, sorted by file name. Unreadable sets
/// are returned as errors beside the good ones, so one bad file does not
/// hide the rest. A missing folder holds no sets.
pub fn read_sets(dir: &Path) -> (Vec<ContentSet>, Vec<(PathBuf, String)>) {
    let mut paths: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("cset"))
            })
            .collect(),
        Err(_) => return (Vec::new(), Vec::new()),
    };
    paths.sort();
    let mut sets: Vec<ContentSet> = Vec::new();
    let mut errors = Vec::new();
    for path in paths {
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| ContentSet::parse(&t).map_err(|e| e.to_string()))
        {
            Ok(set) if sets.iter().any(|s| s.id == set.id) => {
                errors.push((path, format!("a second set with id {:?}", set.id)))
            }
            Ok(set) => sets.push(set),
            Err(e) => errors.push((path, e)),
        }
    }
    (sets, errors)
}

/// The order sets load in: each after the sets it names in `requires` and
/// `after` (when those are in `sets`), otherwise in the given order. Sets
/// caught in a cycle keep their given order after the rest.
pub fn load_order(sets: &[ContentSet]) -> Vec<usize> {
    let mut placed = vec![false; sets.len()];
    let mut order = Vec::with_capacity(sets.len());
    loop {
        let next = (0..sets.len()).find(|&i| {
            !placed[i]
                && sets[i].requires.iter().chain(&sets[i].after).all(|dep| {
                    sets.iter()
                        .enumerate()
                        .all(|(j, s)| &s.id != dep || placed[j] || j == i)
                })
        });
        match next {
            Some(i) => {
                placed[i] = true;
                order.push(i);
            }
            None => break,
        }
    }
    order.extend((0..sets.len()).filter(|&i| !placed[i]));
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# A test set\n\
        id = big-quest\n\
        name = Big Quest\n\
        version = 1.2\n\
        plugin = Big.esm\n\
        PLUGIN = Big Patch.esp | optional\n\
        archive = Big - Main.bsa | size=4\n\
        extender = Big.dll\n\
        requires = base_set\n\
        after = other\n";

    #[test]
    fn parses_a_set() {
        let set = ContentSet::parse(SAMPLE).unwrap();
        assert_eq!(set.id, "big-quest");
        assert_eq!(set.name, "Big Quest");
        assert_eq!(set.version.as_deref(), Some("1.2"));
        assert_eq!(
            set.plugins,
            vec![
                SetFile {
                    name: "Big.esm".into(),
                    optional: false,
                    size: None
                },
                SetFile {
                    name: "Big Patch.esp".into(),
                    optional: true,
                    size: None
                },
            ]
        );
        assert_eq!(set.archives[0].size, Some(4));
        assert_eq!(set.extenders, vec!["Big.dll"]);
        assert_eq!(set.requires, vec!["base_set"]);
        assert_eq!(set.after, vec!["other"]);
    }

    #[test]
    fn rejects_bad_sets() {
        for (text, why) in [
            ("plugin = A.esm\n", "no id"),
            ("id = a\n", "no plugin"),
            (
                "id = a\nplugin = A.esp | optional\n",
                "only optional plugins",
            ),
            ("id = a b\nplugin = A.esm\n", "bad id"),
            ("id = a\nid = b\nplugin = A.esm\n", "two ids"),
            ("id = a\nplugin = ..\\A.esm\n", "path in a name"),
            ("id = a\nplugin = A.bsa\n", "not a plugin"),
            ("id = a\nplugin = A.esm | size=x\n", "bad size"),
            ("id = a\nplugin = A.esm | fast\n", "unknown option"),
            ("id = a\nplugin = A.esm\nextender = A.so\n", "not a DLL"),
            ("id = a\nplugin = A.esm\ncolour = red\n", "unknown key"),
            ("id = a\nplugin A.esm\n", "no equals"),
        ] {
            assert!(ContentSet::parse(text).is_err(), "{why}");
        }
    }

    #[test]
    fn fuzzed_sets_never_panic() {
        fnv_testkit::fuzz(7, 4000, &[SAMPLE.as_bytes().to_vec()], |bytes| {
            let _ = ContentSet::parse(&String::from_utf8_lossy(&bytes));
        });
    }

    #[test]
    fn locates_files_in_priority_order() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-content");
        let high = scratch.path().join("high");
        let low = scratch.path().join("low");
        std::fs::create_dir_all(&high).unwrap();
        std::fs::create_dir_all(&low).unwrap();
        std::fs::write(low.join("Big.esm"), b"x").unwrap();
        std::fs::write(high.join("Big.esm"), b"x").unwrap();
        std::fs::write(low.join("Big - Main.bsa"), b"12345").unwrap();
        let set = ContentSet::parse(SAMPLE).unwrap();
        let p = set.locate(&[high.clone(), low.clone()]);
        assert!(p.complete());
        assert_eq!(p.found[0].folder, high);
        assert!(p.found[1].other_version, "5 bytes, set expects 4");
        assert_eq!(p.missing_optional, vec!["Big Patch.esp"]);
        assert_eq!(p.folders(), vec![high.clone(), low.clone()]);
        assert_eq!(p.unsupported_extenders, vec!["Big.dll"]);
        let p = set.locate(&[high]);
        assert_eq!(p.missing, vec!["Big - Main.bsa"]);
    }

    #[test]
    fn sets_load_after_what_they_name() {
        let set = |id: &str, after: &[&str]| ContentSet {
            id: id.into(),
            after: after.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let sets = [
            set("c", &["b"]),
            set("b", &["a", "absent"]),
            set("a", &[]),
            set("x", &["y"]),
            set("y", &["x"]),
        ];
        assert_eq!(load_order(&sets), vec![2, 1, 0, 3, 4]);
    }

    #[test]
    fn reads_a_folder_of_sets() {
        let scratch = fnv_testkit::ScratchDir::new("fnv-content");
        let dir = scratch.path();
        std::fs::write(dir.join("b.cset"), SAMPLE).unwrap();
        std::fs::write(dir.join("a.CSET"), "id = a\nplugin = A.esm\n").unwrap();
        std::fs::write(dir.join("c.cset"), "nonsense\n").unwrap();
        std::fs::write(dir.join("d.cset"), "id = a\nplugin = D.esm\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let (sets, errors) = read_sets(dir);
        let ids: Vec<_> = sets.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "big-quest"]);
        assert_eq!(errors.len(), 2);
        assert!(read_sets(&dir.join("missing")).0.is_empty());
    }
}
