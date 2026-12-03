//! Checks against the owner's game install. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-esm --release -- --ignored`.

use fnv_esm::{GlobalFormId, LoadOrder, Plugin, RecordType};
use std::path::PathBuf;

const MASTERS: &[&str] = &[
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "CaravanPack.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
];

fn data_dir() -> Option<PathBuf> {
    std::env::var_os("FNV_DATA").map(PathBuf::from)
}

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_master_parses_with_known_record_types() {
    let Some(dir) = data_dir() else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    for name in MASTERS {
        let path = dir.join(name);
        if !path.exists() {
            eprintln!("{name}: not installed, skipping");
            continue;
        }
        let plugin = Plugin::open(&path).unwrap().unwrap();
        let mut n = 0usize;
        plugin
            .for_each_record(|_, r| {
                assert!(
                    !matches!(r.record_type(), RecordType::Unknown(_)),
                    "{name}: unknown record type {} at 0x{:X}",
                    r.sig,
                    r.offset
                );
                r.subrecords()?;
                n += 1;
                Ok(())
            })
            .unwrap();
        eprintln!("{name}: {n} records ok");
    }
}

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn full_load_order_resolves_overrides() {
    let Some(dir) = data_dir() else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for name in MASTERS {
        let path = dir.join(name);
        if path.exists() {
            lo.add(*name, Plugin::open(&path).unwrap().unwrap())
                .unwrap();
        }
    }
    eprintln!(
        "{} plugins, {} distinct forms",
        lo.plugins().len(),
        lo.form_count()
    );

    // The player's base NPC is 0x07 (the player reference, 0x14, is created
    // by the engine at runtime and isn't stored in any plugin).
    let (owner, player) = lo.get(GlobalFormId(0x07)).unwrap().unwrap();
    assert_eq!(owner.name, "FalloutNV.esm");
    assert_eq!(player.record_type(), RecordType::Npc);
    assert!(lo.get(GlobalFormId(0x14)).unwrap().is_none());

    let ids = lo.editor_id_index().unwrap();
    assert!(
        ids.contains_key("goodsprings"),
        "Goodsprings worldspace cell/location missing"
    );
    let overridden = lo
        .form_ids()
        .filter(|&id| lo.versions(id).len() > 1)
        .count();
    eprintln!(
        "{} EditorIDs, {overridden} forms overridden by DLC",
        ids.len()
    );
}
