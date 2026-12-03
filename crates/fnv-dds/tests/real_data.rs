//! Parse and decode every texture in every BSA under FNV_DATA. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-dds --release -- --ignored`.

use fnv_dds::Dds;
use std::collections::BTreeMap;

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_texture_parses_and_decodes() {
    let Some(dir) = std::env::var_os("FNV_DATA") else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut formats: BTreeMap<String, usize> = BTreeMap::new();
    let (mut total, mut short_mips, mut failures) = (0usize, 0usize, Vec::new());
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if !e
            .path()
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("bsa"))
        {
            continue;
        }
        let a = fnv_bsa::Archive::open(e.path()).unwrap();
        for entry in a.entries().iter().filter(|e| e.path.ends_with(".dds")) {
            total += 1;
            let bytes = a.read(entry).unwrap();
            match Dds::parse(&bytes) {
                Ok(t) => {
                    let key = format!("{:?}{}", t.format, if t.cube { " cube" } else { "" });
                    *formats.entry(key).or_default() += 1;
                    let declared = u32::from_le_bytes(bytes[28..32].try_into().unwrap()).max(1);
                    short_mips += (t.mip_count
                        < declared.min(32 - t.width.max(t.height).leading_zeros()))
                        as usize;
                    let px = t.decode_rgba();
                    assert_eq!(px.len(), (t.width * t.height * 4) as usize);
                }
                Err(err) => failures.push(format!("{}: {err}", entry.path)),
            }
        }
    }
    eprintln!(
        "{total} textures, {} failed, {short_mips} with fewer mips than declared",
        failures.len()
    );
    eprintln!("formats: {formats:?}");
    for f in failures.iter().take(10) {
        eprintln!("  {f}");
    }
    assert!(failures.is_empty());
}
