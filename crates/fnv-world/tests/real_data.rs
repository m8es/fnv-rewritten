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

    // Teleport doors: the base game and its DLC have 1,378 (1,379 records,
    // one of them an override), and every one in the Mojave leads to a
    // door that exists. Standing in the middle of
    // Goodsprings, the saloon and the general store are among the places
    // that can be entered nearby.
    if names.len() == MASTERS.len() {
        assert_eq!(idx.door_count(), 1378);
    }
    let wasteland = fnv_world::Space::World(lo.editor_id_index().unwrap()["wastelandnv"]);
    let doors = idx.doors(wasteland);
    assert!(doors.len() > 300, "{} doors in the Mojave", doors.len());
    assert!(doors.iter().all(|d| idx.destination(d).is_some()));
    let saloon = lo.editor_id_index().unwrap()["gsprospectorsalooninterior"];
    let near: Vec<_> = idx
        .destinations_near(wasteland, [-71000.0, 1000.0, 8500.0], 4096.0)
        .collect();
    eprintln!("{} doors within a cell of Goodsprings' centre", near.len());
    assert!(near
        .iter()
        .any(|d| d.space == fnv_world::Space::Interior(saloon)));

    // Interior lighting: every interior resolves, and where a template is
    // inherited from, the result differs from the cell's own values for
    // most of them (otherwise the template would be pointless).
    let (mut lit, mut changed) = (0usize, 0usize);
    for cell in idx.interiors() {
        let resolved = fnv_world::sky::interior_lighting(&lo, *cell)
            .unwrap()
            .expect("an interior has lighting");
        let (owner, record) = lo.get(*cell).unwrap().unwrap();
        let own = fnv_records::Cell::parse(&record, owner).unwrap().lighting;
        lit += 1;
        changed += (Some(resolved) != own) as usize;
    }
    eprintln!("{lit} interiors lit; a template changes the lighting of {changed}");
    assert!(changed > 100 && changed < lit);
    // A form that is not a cell has no lighting.
    let not_a_cell = lo.editor_id_index().unwrap()["wastelandnv"];
    assert!(fnv_world::sky::interior_lighting(&lo, not_a_cell)
        .unwrap()
        .is_none());

    // Lights: the Prospector Saloon is lit by placed lights, every one
    // with a reach and a colour; over all interiors there are thousands.
    let saloon_lights = scene::cell_lights(&lo, &idx, saloon).unwrap();
    eprintln!("{} lights in the Prospector Saloon", saloon_lights.len());
    assert!(saloon_lights.len() >= 5);
    let mut all_lights = 0;
    for cell in idx.interiors() {
        for light in scene::cell_lights(&lo, &idx, *cell).unwrap() {
            assert!(light.radius > 0.0 && light.color.iter().all(|c| c.is_finite() && *c >= 0.0));
            all_lights += 1;
        }
    }
    eprintln!("{all_lights} lights in all interiors");
    assert!(all_lights > 3_000);

    // Goodsprings' exterior cell must have terrain and references.
    let edids = lo.editor_id_index().unwrap();
    let gs = edids["goodsprings"];
    assert!(idx.land(gs).is_some(), "Goodsprings has terrain");
    assert!(!idx.refs(gs).is_empty());

    // Doors that lead somewhere are persistent, so they sit in the
    // worldspace's persistent cell: they are listed with the grid cell
    // under them (this one is a house door in Goodsprings at (-17, 1)).
    let wasteland = edids["wastelandnv"];
    let house_door = fnv_esm::GlobalFormId(0x0010_6372);
    let under = idx.exterior(wasteland, -17, 1).expect("a cell at (-17, 1)");
    assert!(idx.refs(under).iter().any(|(id, _)| *id == house_door));
    let shown: usize = idx
        .doors(fnv_world::Space::World(wasteland))
        .iter()
        .filter(|door| {
            let grid = |v: f32| (v / 4096.0).floor() as i32;
            idx.exterior(wasteland, grid(door.position[0]), grid(door.position[1]))
                .is_some_and(|c| idx.refs(c).iter().any(|(id, _)| *id == door.reference))
        })
        .count();
    let doors = idx.doors(fnv_world::Space::World(wasteland)).len();
    eprintln!("{shown} of {doors} Mojave doors are listed with a grid cell");
    assert!(shown * 10 >= doors * 9);

    // Terrain around Goodsprings: finite, unit normals, and neighbouring
    // cells agree exactly on their shared edges (no cracks).
    let world = lo
        .plugins()
        .iter()
        .find_map(|_| edids.get("wastelandnv").copied())
        .expect("WastelandNV worldspace");
    let (gs_owner, gs_rec) = lo.get(gs).unwrap().unwrap();
    let (cx, cy) = fnv_records::Cell::parse(&gs_rec, gs_owner)
        .unwrap()
        .grid
        .unwrap();
    let mut terrain = std::collections::HashMap::new();
    for dy in -1..=1 {
        for dx in -1..=1 {
            let Some(cell) = idx.exterior(world, cx + dx, cy + dy) else {
                continue;
            };
            let Some(loc) = idx.land(cell) else { continue };
            let (o, r) = lo.record_at(loc).unwrap();
            let land = fnv_records::Land::parse(&r, o).unwrap();
            let b = fnv_world::terrain::land_batches(&land, cx + dx, cy + dy, 0.0, 0.5, &mut |t| {
                t.map_or([None, None], |t| scene::land_texture_paths(&lo, t))
            });
            for q in &b {
                assert!(q.positions.iter().flatten().all(|v| v.is_finite()));
                for n in &q.normals {
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    assert!((len - 1.0).abs() < 1e-3);
                }
            }
            terrain.insert((dx, dy), b);
        }
    }
    let edge = |b: &Vec<fnv_nif::Batch>, east: bool| -> Vec<f32> {
        // Heights along the cell's east (or west) edge, south to north.
        let (q_lo, q_hi, col) = if east { (1, 3, 16) } else { (0, 2, 0) };
        let mut v: Vec<f32> = (0..17)
            .map(|r| b[q_lo].positions[r * 17 + col][2])
            .collect();
        v.extend((1..17).map(|r| b[q_hi].positions[r * 17 + col][2]));
        v
    };
    let mut seams = 0;
    for ((dx, dy), b) in &terrain {
        if let Some(e) = terrain.get(&(dx + 1, *dy)) {
            assert_eq!(
                edge(b, true),
                edge(e, false),
                "seam between ({dx},{dy}) and its east neighbour"
            );
            seams += 1;
        }
    }
    let textured = terrain
        .values()
        .flatten()
        .filter(|q| q.material.textures[0].is_some())
        .count();
    eprintln!("Goodsprings ({cx},{cy}): {} terrain cells, {seams} seams match exactly, {textured} textured quadrants", terrain.len());
    assert!(terrain.len() >= 4 && seams >= 2);

    // Assemble the interior with the most references.
    // Every archive in the folder, as the game's INI lists the vanilla ones.
    let archives: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_ascii_lowercase().ends_with(".bsa"))
        .collect();
    let vfs = fnv_vfs::Vfs::for_game(&dir, &archives, &names).unwrap();
    let busiest = *idx
        .interiors()
        .iter()
        .max_by_key(|c| idx.refs(**c).len())
        .unwrap();
    let cache = scene::MeshCache::default();
    let (batches, stats) = scene::assemble(&lo, &idx, &vfs, &cache, busiest).unwrap();
    eprintln!(
        "busiest interior {busiest}: {} refs, {} placed, {} disabled, {} without model, {} markers, {} missing meshes, {} broken, {} batches",
        stats.references,
        stats.placed,
        stats.skipped_disabled,
        stats.skipped_no_model,
        stats.skipped_markers,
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
    assert!(stats.skipped_markers > 0, "interiors are full of X markers");
    // Every door that leads to a door has a link lining the far side up
    // with the near side, and the far door's link is the way back.
    let (mut linked, mut doors, mut one_way) = (0usize, 0usize, 0usize);
    let spaces: Vec<fnv_world::Space> = idx
        .interiors()
        .iter()
        .map(|c| fnv_world::Space::Interior(*c))
        .chain([fnv_world::Space::World(edids["wastelandnv"])])
        .collect();
    for space in spaces {
        for door in idx.doors(space) {
            doors += 1;
            let Some(link) = idx.link(door) else { continue };
            linked += 1;
            let far = idx
                .doors(link.to)
                .iter()
                .find(|d| d.reference == door.teleport.door)
                .unwrap();
            // Some doors lead one way only (the far door leads elsewhere).
            if far.teleport.door != door.reference {
                one_way += 1;
                continue;
            }
            let back = idx.link(far).expect("the far door links back");
            let p = door.position;
            let round: f32 = (0..3)
                .map(|i| (back.point(link.point(p))[i] - p[i]).abs())
                .sum();
            assert!(round < 1.0, "door {}: {round}", door.reference);
        }
    }
    eprintln!(
        "{linked} of {doors} doors link to the door on their far side, {one_way} of them one way"
    );
    assert!(linked * 10 >= doors * 9);
    let house = idx
        .doors(fnv_world::Space::World(edids["wastelandnv"]))
        .iter()
        .find(|d| d.reference == fnv_esm::GlobalFormId(0x0010_6372))
        .unwrap();
    eprintln!("Goodsprings house door: {:?}", idx.link(house));

    // The house door at (-17, 1) swings: it is drawn as its still part and
    // a moving leaf, whose placement the cell lists.
    let door_cell = idx
        .exterior(edids["wastelandnv"], -17, 1)
        .expect("a cell at (-17, 1)");
    let scene = scene::assemble_cell(&lo, &idx, &vfs, &cache, door_cell).unwrap();
    eprintln!("{} animated objects at (-17, 1)", scene.animated.len());
    let door = scene
        .animated
        .iter()
        .find(|a| a.reference == fnv_esm::GlobalFormId(0x0010_6372))
        .expect("the house door is animated");
    assert!(door.mesh.has_clip("Open") && !door.parts.is_empty());
    for &(group, at) in &door.parts {
        assert!(scene.groups[group].placements.len() > at);
    }
    let open = door.mesh.pose(Some("Open"), 10.0);
    let rest = door.mesh.pose(None, 0.0);
    assert!(open != rest, "the Open clip moves the leaf");

    // Goodsprings' persistent references include markers (X markers, the
    // map marker): they must not be drawn.
    let (_, gs_stats) = scene::assemble(&lo, &idx, &vfs, &cache, gs).unwrap();
    eprintln!(
        "Goodsprings: {} markers not drawn",
        gs_stats.skipped_markers
    );
    assert!(gs_stats.skipped_markers > 0);
    for b in &batches {
        assert!(b.positions.iter().flatten().all(|v| v.is_finite()));
    }

    // Characters: every NPC_ resolves to a skeleton and parts; nearly all
    // part meshes exist, and their skinned shapes bind to the skeleton.
    let (mut npcs, mut parts, mut missing, mut skinned, mut bound) = (0, 0, 0, 0, 0);
    let mut missing_paths = std::collections::BTreeSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut unbound = std::collections::BTreeMap::new();
    let mut unbound_parts = std::collections::BTreeSet::new();
    let mut loose_shapes = 0usize;
    let mut bound_worn = 0usize;
    let mut stats = scene::AssemblyStats::default();
    for id in lo.form_ids() {
        let Some(look) = fnv_world::actor::appearance(&lo, id).unwrap() else {
            continue;
        };
        npcs += 1;
        parts += look.parts.len();
        let skeleton = cache.skeleton(&vfs, &look.skeleton);
        for part in &look.parts {
            let on_head = part.on_head;
            let part = &part.path;
            if !seen.insert((
                part.to_ascii_lowercase(),
                look.skeleton.to_ascii_lowercase(),
            )) {
                continue;
            }
            let Some(mesh) = cache.get(&vfs, part, &mut stats) else {
                missing += 1;
                missing_paths.insert(part.to_ascii_lowercase());
                continue;
            };
            // Unskinned shapes are expected only in head parts (they hang
            // from the head bone).
            loose_shapes += mesh.iter().filter(|b| b.skin.is_none() && !on_head).count();
            let mut nodes_of = None;
            for b in mesh.iter().filter_map(|b| b.skin.as_ref()) {
                skinned += 1;
                let ok = skeleton.as_ref().and_then(|s| s.bind(b)).is_some();
                bound += ok as usize;
                // With the item's own bones joined to the skeleton.
                let worn = skeleton.as_ref().and_then(|s| {
                    let nodes = nodes_of.get_or_insert_with(|| {
                        vfs.read(part)
                            .ok()
                            .flatten()
                            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok())
                            .map(|nif| fnv_nif::skin::Skeleton::nodes_of(&nif))
                            .unwrap_or_default()
                    });
                    s.merged(nodes)
                });
                bound_worn += (ok || worn.as_ref().and_then(|w| w.bind(b)).is_some()) as usize;
                if !ok {
                    let lacking: Vec<&String> = b
                        .bones
                        .iter()
                        .filter(|n| skeleton.as_ref().is_none_or(|s| s.bone(n).is_none()))
                        .collect();
                    *unbound.entry(format!("{lacking:?}")).or_insert(0usize) += 1;
                    unbound_parts.insert(format!("{part} on {}", look.skeleton));
                }
            }
        }
    }
    eprintln!(
        "{npcs} characters, {parts} parts; {} distinct part/skeleton pairs, {missing} missing; {bound} of {skinned} skinned shapes bind to their skeleton",
        seen.len()
    );
    eprintln!(
        "missing: {:?}",
        missing_paths.iter().take(20).collect::<Vec<_>>()
    );
    eprintln!("{loose_shapes} unskinned shapes outside head parts");
    eprintln!("{bound_worn} of {skinned} bind with the item's own bones joined");
    eprintln!("bones lacking: {unbound:?}");
    eprintln!(
        "unbound parts: {:?}",
        unbound_parts.iter().take(30).collect::<Vec<_>>()
    );
    assert!(npcs > 4000);
    assert!(missing * 50 < seen.len(), "under 2% of part meshes missing");
    assert!(bound * 100 >= skinned * 95, "95% of skinned parts bind");

    // The Prospector Saloon's people are placed and drawn.
    let saloon_scene = scene::assemble_cell(&lo, &idx, &vfs, &cache, saloon).unwrap();
    eprintln!(
        "Prospector Saloon: {} characters",
        saloon_scene.stats.actors
    );
    assert!(saloon_scene.stats.actors >= 2);
    assert_eq!(saloon_scene.characters.len(), saloon_scene.stats.actors);
    for c in &saloon_scene.characters {
        let clip = c.clip.as_ref().expect("the standing idle loads");
        let mut pose = fnv_nif::skin::SkeletonPose::default();
        clip.pose_into(&c.skeleton, 1.0, &mut pose);
        for (group, batches) in &c.body {
            assert_eq!(
                saloon_scene.groups[*group].placements.len(),
                1,
                "its own group"
            );
            for skin in batches.iter().filter_map(|b| b.skin.as_ref()) {
                assert!(c.skeleton.bind_posed(skin, &pose).is_some());
            }
        }
        assert_eq!(c.head_placements(&pose).count(), c.head.len());
    }
    for &(_, loc) in idx.refs(saloon) {
        let (owner, rec) = lo.record_at(loc).unwrap();
        if rec.record_type() != fnv_esm::RecordType::Achr {
            continue;
        }
        let placed = fnv_records::Placed::parse(&rec, owner).unwrap();
        let look = fnv_world::actor::appearance(&lo, placed.base.unwrap()).unwrap();
        eprintln!("  {:?}", look);
    }
}
