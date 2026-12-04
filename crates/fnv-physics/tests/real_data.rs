//! Read every SMP physics file found under a folder: the game's Data
//! folder (`FNV_DATA`) or a mod manager's mods folder (`FNV_MODS`). Run
//! with `FNV_DATA=... cargo test -p fnv-physics --release -- --ignored --nocapture`.

use std::path::{Path, PathBuf};

fn xml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            xml_files(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
        {
            out.push(path);
        }
    }
}

#[test]
#[ignore = "needs FNV_DATA or FNV_MODS"]
fn every_physics_file_reads() {
    let roots: Vec<PathBuf> = ["FNV_DATA", "FNV_MODS"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    if roots.is_empty() {
        eprintln!("FNV_DATA / FNV_MODS not set; skipping");
        return;
    }
    let mut files = Vec::new();
    for root in &roots {
        xml_files(root, &mut files);
    }
    let (mut systems, mut bones, mut constraints, mut warnings) = (0, 0, 0, 0);
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        match fnv_physics::smp::parse(&bytes) {
            Ok(s) => {
                systems += 1;
                bones += s.bones.len();
                constraints += s.constraints.len();
                warnings += s.warnings.len();
                for w in s.warnings.iter().take(3) {
                    eprintln!("{}: {w}", path.display());
                }
            }
            Err(fnv_physics::smp::Error::NotASystem(_)) => {}
            Err(e) => panic!("{}: {e}", path.display()),
        }
    }
    eprintln!(
        "{} XML files, {systems} physics systems: {bones} bones, {constraints} constraints, {warnings} warnings",
        files.len()
    );
}
