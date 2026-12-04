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
    let mut unsupported = Vec::new();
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
                // Older formats the game still ships a few of (one
                // collision box); reported, not yet read.
                Err(err @ fnv_nif::Error::UnsupportedVersion { .. }) => {
                    unsupported.push(format!("{}: {err}", entry.path))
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
    eprintln!("{} in an older format: {unsupported:?}", unsupported.len());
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

/// Every animation clip in the game's meshes samples to finite values and
/// proper rotations; doors open with an `Open` clip. Prints how often each
/// key kind is used, since quadratic quaternion and TBC keys are sampled
/// approximately.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_animation_clip_samples() {
    use fnv_nif::anim::RotationKeys;
    let Some(dir) = std::env::var_os("FNV_DATA") else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let (mut clips, mut tracks, mut door_meshes, mut door_open) = (0usize, 0usize, 0usize, 0usize);
    let (mut kf_files, mut kf_broken, mut spline_tracks) = (0usize, 0usize, 0usize);
    let mut kf_older = 0usize;
    let mut kf_errors: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let (mut open_clips, mut moving_open) = (0usize, 0usize);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")) {
            continue;
        }
        let a = fnv_bsa::Archive::open(&p).unwrap();
        for entry in a
            .entries()
            .iter()
            .filter(|e| e.path.ends_with(".nif") || e.path.ends_with(".kf"))
        {
            let kf = entry.path.ends_with(".kf");
            kf_files += kf as usize;
            let nif = match Nif::parse(&a.read(entry).unwrap()) {
                Ok(nif) => nif,
                Err(fnv_nif::Error::UnsupportedVersion { .. }) => {
                    // Five idles in an older file version (20.0.0.4,
                    // string palettes instead of a string table).
                    kf_older += kf as usize;
                    continue;
                }
                Err(e) => {
                    if kf {
                        kf_broken += 1;
                        let kind = e
                            .to_string()
                            .split(" declared")
                            .next()
                            .unwrap_or("")
                            .to_string();
                        kf_errors
                            .entry(kind)
                            .or_insert_with(|| (0, format!("{}: {e}", entry.path)))
                            .0 += 1;
                    }
                    continue;
                }
            };
            for b in &nif.blocks {
                if matches!(b, Block::SplineInterpolator(_)) {
                    spline_tracks += 1;
                }
                if let Block::Keyframes(k) = b {
                    let rotation = match &k.rotation {
                        RotationKeys::None => None,
                        RotationKeys::Quaternion { kind, .. } => Some(format!("quat {kind:?}")),
                        RotationKeys::Xyz(axes) => Some(format!("xyz {:?}", axes[2].kind)),
                    };
                    for k in rotation.into_iter().chain(
                        [
                            (!k.translation.keys.is_empty())
                                .then(|| format!("move {:?}", k.translation.kind)),
                            (!k.scale.keys.is_empty()).then(|| format!("scale {:?}", k.scale.kind)),
                        ]
                        .into_iter()
                        .flatten(),
                    ) {
                        *kinds.entry(k).or_default() += 1;
                    }
                }
            }
            let found = nif.clips();
            let is_door = entry.path.contains("door");
            door_meshes += (is_door && !found.is_empty()) as usize;
            if let Some(open) = found.iter().find(|c| c.name.eq_ignore_ascii_case("open")) {
                door_open += is_door as usize;
                // What the clip moves can be split off and drawn.
                let nodes: Vec<&str> = open.tracks.iter().map(|t| t.0).collect();
                let parts = fnv_nif::split(&nif, &nodes);
                let moving: usize = parts.moving.iter().map(|p| p.batches.len()).sum();
                moving_open += (moving > 0) as usize;
                open_clips += 1;
            }
            for clip in &found {
                clips += 1;
                *names.entry(clip.name.to_ascii_lowercase()).or_default() += 1;
                assert!(
                    clip.start.is_finite() && clip.stop.is_finite(),
                    "{}",
                    entry.path
                );
                for (_, i) in &clip.tracks {
                    tracks += 1;
                    for step in 0..=8 {
                        let t = clip.start + (clip.stop - clip.start) * step as f32 / 8.0;
                        let pose = nif.sample(*i, t);
                        if let Some(m) = pose.rotation {
                            for (r, row) in m.iter().enumerate() {
                                let len: f32 = row.iter().map(|v| v * v).sum();
                                assert!(
                                    (len - 1.0).abs() < 1e-3,
                                    "{}: row {r} length {len}",
                                    entry.path
                                );
                            }
                        }
                        assert!(
                            pose.translation
                                .is_none_or(|v| v.iter().all(|x| x.is_finite())),
                            "{} at {t}: {i:?} -> {pose:?}",
                            entry.path
                        );
                        assert!(pose.scale.is_none_or(f32::is_finite));
                    }
                }
            }
        }
    }
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.1));
    eprintln!("{clips} clips, {tracks} tracks; door meshes with clips {door_meshes}, with Open {door_open}");
    eprintln!("{moving_open} of {open_clips} Open clips move drawable geometry");
    eprintln!("key kinds: {kinds:?}");
    eprintln!(
        "{kf_files} animation files ({kf_older} in an older version, {kf_broken} do not parse), {spline_tracks} B-spline tracks"
    );
    assert_eq!(kf_broken, 0, "every animation file parses: {kf_errors:?}");
    assert!(spline_tracks > 10_000);
    assert!(
        kf_older <= 5,
        "{kf_older} animation files in an older version"
    );
    eprintln!("clip names (top 20): {:?}", &names[..names.len().min(20)]);
    assert!(clips > 0 && door_open > 0);
}

/// Skinned shapes bound to their bones: posed at rest with the bone
/// nodes in the same file, they land where the file draws them (the
/// skin's rest pose and the nodes' agree), which checks the skinning
/// formula on the game's own meshes.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn skinned_meshes_rest_where_they_are_drawn() {
    let Some(dir) = std::env::var_os("FNV_DATA") else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let (mut shapes, mut matched, mut unnamed) = (0usize, 0usize, 0usize);
    let mut worst: Vec<(f32, String)> = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")) {
            continue;
        }
        let a = fnv_bsa::Archive::open(&p).unwrap();
        for entry in a.entries().iter().filter(|e| e.path.ends_with(".nif")) {
            let Ok(nif) = Nif::parse(&a.read(entry).unwrap()) else {
                continue;
            };
            let rest = fnv_nif::skin::node_rest(&nif);
            let by_name = |name: &str| {
                nif.blocks.iter().enumerate().find_map(|(i, b)| match b {
                    Block::Node(n) if nif.string(n.av.net.name) == Some(name) => rest[i],
                    _ => None,
                })
            };
            for b in fnv_nif::flatten(&nif) {
                let Some(skin) = &b.skin else { continue };
                shapes += 1;
                let Some(bones) = skin
                    .bones
                    .iter()
                    .map(|n| by_name(n))
                    .collect::<Option<Vec<_>>>()
                else {
                    unnamed += 1;
                    continue;
                };
                let mut err = 0.0f32;
                for (v, p) in b.positions.iter().enumerate() {
                    let mut out = [0.0f32; 3];
                    for k in 0..4 {
                        let (i, w) = (skin.indices[v][k] as usize, skin.weights[v][k]);
                        let q = bones[i].then(&skin.offsets[i]).point(*p);
                        for (o, x) in out.iter_mut().zip(q) {
                            *o += w * x;
                        }
                    }
                    if skin.weights[v].iter().sum::<f32>() > 0.0 {
                        err = err.max((0..3).map(|k| (out[k] - p[k]).abs()).fold(0.0, f32::max));
                    }
                }
                assert!(err.is_finite(), "{}", entry.path);
                matched += (err < 1.0) as usize;
                if worst.len() < 5 && err >= 1.0 {
                    worst.push((err, entry.path.clone()));
                }
            }
        }
    }
    eprintln!("{matched} of {shapes} skinned shapes rest where drawn; {unnamed} name bones not in their file");
    eprintln!("some that do not: {worst:?}");
    assert!(shapes > 0 && matched * 10 >= (shapes - unnamed) * 9);
}

/// Body parts are skinned to the people's skeleton: posed at rest with
/// `characters\_male\skeleton.nif`, the male upper body stands where its
/// own file draws it.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn bodies_rest_on_the_skeleton() {
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let archives: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")))
        .map(|p| fnv_bsa::Archive::open(p).unwrap())
        .collect();
    let read = |path: &str| {
        archives
            .iter()
            .find_map(|a| a.read_path(path).ok().flatten())
            .and_then(|d| Nif::parse(&d).ok())
            .unwrap_or_else(|| panic!("{path}"))
    };
    let skeleton = fnv_nif::skin::Skeleton::new(&read("meshes\\characters\\_male\\skeleton.nif"));
    eprintln!("{} bones in the skeleton", skeleton.len());
    for part in [
        "meshes\\characters\\_male\\upperbody.nif",
        "meshes\\characters\\_male\\femaleupperbody.nif",
    ] {
        for b in fnv_nif::flatten(&read(part)) {
            let Some(skin) = &b.skin else { continue };
            let bones = skeleton.bind(skin).expect("every bone is in the skeleton");
            let mut err = 0.0f32;
            for (v, p) in b.positions.iter().enumerate() {
                let mut out = [0.0f32; 3];
                for k in 0..4 {
                    let (i, w) = (skin.indices[v][k] as usize, skin.weights[v][k]);
                    let q = bones[i].then(&skin.offsets[i]).point(*p);
                    for (o, x) in out.iter_mut().zip(q) {
                        *o += w * x;
                    }
                }
                err = err.max((0..3).map(|k| (out[k] - p[k]).abs()).fold(0.0, f32::max));
            }
            eprintln!("{part} {}: {} bones, worst {err}", b.name, skin.bones.len());
            assert!(err < 2.0, "{part}");
        }
    }
}
