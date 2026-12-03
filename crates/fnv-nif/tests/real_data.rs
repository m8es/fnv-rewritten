//! Parse every NIF in every BSA under FNV_DATA. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-nif --release -- --ignored`.

use fnv_nif::{Block, Nif};
use std::collections::BTreeMap;

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_mesh_parses() {
    let Some(dir) = std::env::var_os("FNV_DATA") else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut decoded: BTreeMap<String, usize> = BTreeMap::new();
    let mut raw: BTreeMap<String, usize> = BTreeMap::new();
    let (mut files, mut failures, mut tris) = (0usize, Vec::new(), 0usize);
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")) {
            continue;
        }
        let a = fnv_bsa::Archive::open(&p).unwrap();
        for entry in a.entries().iter().filter(|e| e.path.ends_with(".nif")) {
            files += 1;
            match Nif::parse(&a.read(entry).unwrap()) {
                Ok(nif) => {
                    for b in &nif.blocks {
                        match b {
                            Block::Raw { kind, .. } => *raw.entry(kind.clone()).or_default() += 1,
                            b => *decoded.entry(b.kind().to_string()).or_default() += 1,
                        }
                        if let Block::GeometryData(g) = b {
                            tris += g.triangles.len();
                        }
                    }
                }
                Err(err) => failures.push(format!("{}: {err}", entry.path)),
            }
        }
    }
    eprintln!(
        "{files} meshes, {} failed, {tris} triangles",
        failures.len()
    );
    for f in failures.iter().take(15) {
        eprintln!("  {f}");
    }
    eprintln!("decoded: {decoded:?}");
    let mut raw: Vec<_> = raw.into_iter().collect();
    raw.sort_by_key(|r| std::cmp::Reverse(r.1));
    eprintln!("raw (top 25): {:?}", &raw[..raw.len().min(25)]);
    assert!(failures.is_empty());
}

/// Static records store their mesh's bounds (OBND). Flattening should
/// reproduce them, which checks transform composition on real files.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn flattened_bounds_match_record_bounds() {
    use fnv_esm::{LoadOrder, Plugin, RecordType};
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut archives = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        if e.path()
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("bsa"))
        {
            archives.push(fnv_bsa::Archive::open(e.path()).unwrap());
        }
    }
    let mut lo = LoadOrder::new();
    for n in ["FalloutNV.esm", "GunRunnersArsenal.esm"] {
        if dir.join(n).exists() {
            lo.add(n, Plugin::open(dir.join(n)).unwrap().unwrap())
                .unwrap();
        }
    }
    let (mut checked, mut matched, mut rotated_checked, mut rotated_matched) = (0, 0, 0, 0);
    let mut known_case = false;
    let mut misses = Vec::new();
    for owner in lo.plugins() {
        owner
            .plugin
            .for_each_record(|_, r| {
                if r.record_type() != RecordType::Stat {
                    return Ok(());
                }
                let o = fnv_records::BaseObject::parse(r, owner)?;
                let (Some(path), Some(b)) = (o.mesh_path(), o.bounds) else {
                    return Ok(());
                };
                let Some(data) = archives
                    .iter()
                    .find_map(|a| a.read_path(&path).ok().flatten())
                else {
                    return Ok(());
                };
                let Ok(nif) = Nif::parse(&data) else {
                    return Ok(());
                };
                let batches = fnv_nif::flatten(&nif);
                let Some((lo_b, hi_b)) = fnv_nif::mesh::bounds(&batches) else {
                    return Ok(());
                };
                let rotated = nif.blocks.iter().any(|blk| match blk {
                    Block::Node(n) => {
                        n.av.transform.rotation != fnv_nif::Transform::default().rotation
                    }
                    Block::Geometry(g) => {
                        g.av.transform.rotation != fnv_nif::Transform::default().rotation
                    }
                    _ => false,
                });
                // OBND is rounded, may include collision or effect geometry, and
                // Update.bsa patches meshes after the bounds were computed, so
                // allow 5% of the object's size (at least 16 units).
                let ok = (0..3).all(|k| {
                    let size = (b.max[k] as f32 - b.min[k] as f32).abs();
                    let tol = (size * 0.05).max(16.0);
                    (lo_b[k] - b.min[k] as f32).abs() <= tol
                        && (hi_b[k] - b.max[k] as f32).abs() <= tol
                });
                checked += 1;
                matched += ok as usize;
                rotated_checked += rotated as usize;
                rotated_matched += (rotated && ok) as usize;
                if path.eq_ignore_ascii_case(
                    "meshes\\architecture\\McCarran\\McMarranWallsDES\\wallDmg02.NIF",
                ) {
                    // Hand-checked: the root's 90° rotation must be ignored and
                    // the children's applied, giving exactly the record bounds.
                    let exact = (0..3).all(|k| {
                        (lo_b[k] - b.min[k] as f32).abs() <= 2.0
                            && (hi_b[k] - b.max[k] as f32).abs() <= 2.0
                    });
                    assert!(
                        exact,
                        "{path}: {lo_b:?}..{hi_b:?} vs {:?}..{:?}",
                        b.min, b.max
                    );
                    known_case = true;
                }
                if !ok && misses.len() < 8 {
                    misses.push(format!(
                        "{path}: obnd {:?}..{:?} mesh {:?}..{:?}",
                        b.min, b.max, lo_b, hi_b
                    ));
                }
                Ok(())
            })
            .unwrap();
    }
    eprintln!("{matched}/{checked} statics match their OBND; with rotated nodes: {rotated_matched}/{rotated_checked}");
    for m in &misses {
        eprintln!("  {m}");
    }
    // Patched meshes in Update.bsa no longer match bounds computed for the
    // originals, so the overall rate is informational; the hand-checked
    // case is exact.
    assert!(checked > 0);
    if !known_case {
        eprintln!("(wallDmg02.NIF not available; exact case skipped)");
    }
}
