//! Reads every file in every BSA in the owner's Data folder. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-bsa --release -- --ignored`.

use fnv_bsa::Archive;

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_archive_reads_completely() {
    let Some(dir) = std::env::var_os("FNV_DATA") else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no .bsa files found");
    for path in paths {
        let a = Archive::open(&path).unwrap();
        let mut bytes = 0u64;
        for e in a.entries() {
            bytes += a
                .read(e)
                .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
                .len() as u64;
        }
        eprintln!(
            "{}: {} files, {:.1} MB",
            path.file_name().unwrap().to_string_lossy(),
            a.len(),
            bytes as f64 / 1e6
        );
    }
}
