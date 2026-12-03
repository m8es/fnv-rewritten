//! Load real exterior cells through [`fnv_stream::world::GameWorld`].
//! Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-stream --release -- --ignored --nocapture`.

use fnv_install::{Install, InstallPaths};
use fnv_stream::world::GameWorld;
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
    let world = Arc::new(GameWorld::new(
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

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn loads_the_interiors_around_goodsprings_ahead() {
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
    let edids = lo.editor_id_index().unwrap();
    let (wasteland, saloon) = (edids["wastelandnv"], edids["gsprospectorsalooninterior"]);
    let world = Arc::new(GameWorld::new(
        lo,
        index,
        install.vfs().unwrap(),
        wasteland,
        install.ini.land_uv_per_vertex(),
    ));
    // Every interior that can be entered within a cell of the middle of
    // Goodsprings loads, the saloon among them; an exterior cell is not
    // an interior.
    let loader = world.interior_loader();
    let space = fnv_world::Space::World(wasteland);
    let mut cells: Vec<_> = world
        .index()
        .destinations_near(space, [-71000.0, 1000.0, 8500.0], 4096.0)
        .filter_map(|d| match d.space {
            fnv_world::Space::Interior(cell) => Some(cell),
            fnv_world::Space::World(_) => None,
        })
        .collect();
    cells.sort_unstable();
    cells.dedup();
    assert!(cells.contains(&saloon));
    let t = std::time::Instant::now();
    let mut bytes = 0;
    for cell in &cells {
        let model = loader(*cell).unwrap().expect("an interior with content");
        assert!(model.byte_size() > 0);
        bytes += model.byte_size();
    }
    eprintln!(
        "{} interiors, {} MB, in {:.2?}",
        cells.len(),
        bytes >> 20,
        t.elapsed()
    );
    let exterior = world.index().exterior(wasteland, -18, 0).unwrap();
    assert!(loader(exterior).unwrap().is_none());
}
