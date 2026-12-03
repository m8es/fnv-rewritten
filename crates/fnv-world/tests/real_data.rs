//! Index the owner's whole load order and assemble cells. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-world --release -- --ignored --nocapture`.

use fnv_esm::{LoadOrder, Plugin};
use fnv_world::{scene, CellIndex};

const MASTERS: &[&str] = &[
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

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn indexes_the_game_and_assembles_cells() {
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    let mut names = Vec::new();
    for n in MASTERS {
        if dir.join(n).exists() {
            lo.add(*n, Plugin::open(dir.join(n)).unwrap().unwrap())
                .unwrap();
            names.push(n.to_string());
        }
    }
    let t = std::time::Instant::now();
    let idx = CellIndex::build(&lo).unwrap();
    eprintln!(
        "index: {} interiors, {} exterior cells, {} references in {:.2?}",
        idx.interiors().len(),
        idx.exterior_count(),
        idx.reference_count(),
        t.elapsed()
    );
    assert!(
        idx.interiors().len() > 400,
        "base game + DLC have ~490 interiors"
    );
    assert!(idx.exterior_count() > 10_000);
    assert!(idx.reference_count() > 400_000);

    // Goodsprings' exterior cell must have terrain and references.
    let edids = lo.editor_id_index().unwrap();
    let gs = edids["goodsprings"];
    assert!(idx.land(gs).is_some(), "Goodsprings has terrain");
    assert!(!idx.refs(gs).is_empty());

    // Assemble the interior with the most references.
    let vfs = fnv_vfs::Vfs::for_game(&dir, &[], &names).unwrap();
    let busiest = *idx
        .interiors()
        .iter()
        .max_by_key(|c| idx.refs(**c).len())
        .unwrap();
    let mut cache = scene::MeshCache::default();
    let (batches, stats) = scene::assemble(&lo, &idx, &vfs, &mut cache, busiest).unwrap();
    eprintln!(
        "busiest interior {busiest}: {} refs, {} placed, {} disabled, {} without model, {} missing meshes, {} broken, {} batches",
        stats.references,
        stats.placed,
        stats.skipped_disabled,
        stats.skipped_no_model,
        stats.missing_meshes.len(),
        stats.broken_meshes.len(),
        batches.len()
    );
    assert_eq!(
        stats.broken_meshes,
        Vec::<String>::new(),
        "every found mesh parses"
    );
    assert!(stats.references > 0);
    for b in &batches {
        assert!(b.positions.iter().flatten().all(|v| v.is_finite()));
    }
}
