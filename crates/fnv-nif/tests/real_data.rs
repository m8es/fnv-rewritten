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
