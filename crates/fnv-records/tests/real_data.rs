//! Parse every render-relevant record in the owner's masters. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-records --release -- --ignored`.

use fnv_esm::{LoadOrder, Plugin, RecordType};
use fnv_records::{BaseObject, Cell, Land, LandTexture, Placed, TextureSet, Worldspace};
use std::collections::BTreeMap;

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
fn parses_all_render_records() {
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for n in MASTERS {
        let p = dir.join(n);
        if p.exists() {
            lo.add(*n, Plugin::open(&p).unwrap().unwrap()).unwrap();
        }
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut land_with_heights, mut min_h, mut max_h) = (0usize, f32::MAX, f32::MIN);
    let mut exterior_cells = 0usize;
    let mut base_without_model = 0usize;
    for owner in lo.plugins() {
        owner
            .plugin
            .for_each_record(|_, r| {
                use RecordType::*;
                let t = r.record_type();
                macro_rules! ok {
                    ($e:expr) => {
                        match $e {
                            Ok(v) => v,
                            Err(e) => panic!(
                                "{} {} {} @0x{:X}: {e}",
                                owner.name, r.sig, r.form_id, r.offset
                            ),
                        }
                    };
                }
                match t {
                    Stat | Mstt | Acti | Door | Furn | Tree | Ligh | Cont | Misc | Weap | Ammo
                    | Alch | Book | Keym | Note | Scol | Tact => {
                        let o = ok!(BaseObject::parse(r, owner));
                        base_without_model +=
                            (matches!(t, Stat | Mstt | Door) && o.model.is_none()) as usize;
                    }
                    Refr | Achr | Acre | Pgre => {
                        let p = ok!(Placed::parse(r, owner));
                        assert!(p.deleted || p.position.iter().all(|v| v.is_finite()));
                    }
                    Cell => {
                        exterior_cells +=
                            (!ok!(fnv_records::Cell::parse(r, owner)).is_interior()) as usize
                    }
                    Wrld => {
                        ok!(Worldspace::parse(r, owner));
                    }
                    Land => {
                        let l = ok!(fnv_records::Land::parse(r, owner));
                        if let Some(h) = &l.heights {
                            land_with_heights += 1;
                            for &v in h.iter() {
                                min_h = min_h.min(v);
                                max_h = max_h.max(v);
                            }
                        }
                    }
                    Ltex => {
                        ok!(LandTexture::parse(r, owner));
                    }
                    Txst => {
                        ok!(TextureSet::parse(r, owner));
                    }
                    _ => return Ok(()),
                }
                *counts.entry(r.sig.to_string()).or_default() += 1;
                Ok(())
            })
            .unwrap();
    }
    for (k, v) in &counts {
        eprintln!("{k} {v}");
    }
    eprintln!("{exterior_cells} exterior cells, {land_with_heights} with terrain heights {min_h}..{max_h}; {base_without_model} STAT/MSTT/DOOR without a model");
    assert!(land_with_heights > 20_000);
    assert!(min_h > -100_000.0 && max_h < 100_000.0);
    let _ = (Cell::default(), Land::default());
}
