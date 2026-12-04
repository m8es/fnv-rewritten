//! The content sets shipped in the repository's `content` folder: each
//! reads, and, on the owner's install, each is found complete.
//!
//! The second test needs `FNV_DATA` and `FNV_MO2` (a Mod Organizer 2
//! instance holding the sets' mods); run it with `--ignored`. `FNV_CONTENT`
//! points it at a copy of the sets when run away from the source tree.

use fnv_install::{content, Install, InstallPaths};
use std::path::PathBuf;

fn shipped() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

#[test]
fn shipped_sets_read() {
    let (sets, errors) = content::read_sets(&shipped());
    assert!(errors.is_empty(), "{errors:?}");
    let ids: Vec<&str> = sets.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["drywells", "frontier", "long15", "new-california"]);
    let order: Vec<&str> = content::load_order(&sets)
        .into_iter()
        .map(|i| ids[i])
        .collect();
    assert_eq!(order, ["frontier", "long15", "drywells", "new-california"]);
}

#[test]
#[ignore = "needs FNV_DATA and FNV_MO2"]
fn shipped_sets_are_found_on_the_install() {
    let (Some(data), Some(mo2)) = (std::env::var_os("FNV_DATA"), std::env::var_os("FNV_MO2"))
    else {
        eprintln!("FNV_DATA / FNV_MO2 not set; skipping");
        return;
    };
    let install = Install::locate(&InstallPaths {
        data: Some(data.into()),
        mo2: Some(mo2.into()),
        content: Some(
            std::env::var_os("FNV_CONTENT")
                .map(PathBuf::from)
                .unwrap_or_else(shipped),
        ),
        ..Default::default()
    })
    .unwrap();
    assert!(install.set_errors.is_empty());
    for s in &install.sets {
        eprintln!(
            "{}: active {}, {} files found, missing {:?}, masters missing {:?}, optional missing {:?}, other versions {:?}",
            s.set.id,
            s.active,
            s.presence.found.len(),
            s.presence.missing,
            s.missing_masters,
            s.presence.missing_optional,
            s.presence
                .found
                .iter()
                .filter(|f| f.other_version)
                .map(|f| &f.name)
                .collect::<Vec<_>>()
        );
        assert!(s.active, "{} is not active", s.set.id);
        for plugin in s.set.plugins.iter().filter(|p| !p.optional) {
            assert!(
                install
                    .plugins
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&plugin.name)),
                "{} not in the load order",
                plugin.name
            );
        }
    }
    eprintln!("load order: {} plugins", install.plugins.len());
}
