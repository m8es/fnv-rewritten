//! Checks against the owner's game install. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-esm --release -- --ignored`.

use fnv_esm::{Plugin, RecordType};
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
