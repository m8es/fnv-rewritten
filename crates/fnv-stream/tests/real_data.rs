//! Load real exterior cells through [`fnv_stream::exterior::ExteriorWorld`].
//! Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-stream --release -- --ignored --nocapture`.

use fnv_install::{Install, InstallPaths};
use fnv_stream::exterior::ExteriorWorld;
use std::sync::Arc;

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn loads_the_cells_around_goodsprings() {
    let Some(data) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let install = Install::locate(&InstallPaths {
        data: Some(data),
        ..Default::default()
    })
    .unwrap();
    let lo = install.load_order().unwrap();
    let index = fnv_world::CellIndex::build(&lo).unwrap();
    let world = lo.editor_id_index().unwrap()["wastelandnv"];
    let world = Arc::new(ExteriorWorld::new(
        lo,
        index,
        install.vfs().unwrap(),
        world,
        install.ini.land_uv_per_vertex(),
    ));

    // Goodsprings is at (-18, 0). Every cell around it exists and has at
    // least its terrain; loading one twice gives the same amount of data
    // (the shared mesh cache changes nothing).
    let loader = world.loader();
    let t = std::time::Instant::now();
    let mut bytes = 0;
    for y in -1..=1 {
        for x in -19..=-17 {
            assert!(world.has_cell((x, y)));
            let cell = loader((x, y)).unwrap().expect("a cell with content");
            assert!(cell.byte_size() > 0);
            bytes += cell.byte_size();
        }
    }
    eprintln!("9 cells, {} MB, in {:.2?}", bytes >> 20, t.elapsed());
    let again = loader((-18, 0)).unwrap().unwrap();
    assert_eq!(
        again.byte_size(),
        loader((-18, 0)).unwrap().unwrap().byte_size()
    );

    // Far outside the worldspace there is no cell, and that is not an error.
    assert!(!world.has_cell((10_000, 10_000)));
    assert!(loader((10_000, 10_000)).unwrap().is_none());
}
