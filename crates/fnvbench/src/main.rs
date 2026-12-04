//! fnvbench: time the engine's hot paths.
//!
//! ```text
//! fnvbench [--iters N] [--save FILE] [--compare FILE] [--only TEXT]
//! ```
//!
//! Synthetic workloads always run. With `FNV_DATA` set, real-data workloads
//! run too (parsing FalloutNV.esm, flattening every mesh and decoding every
//! texture in the archives; with `FNV_EXE` as well, starting the game state
//! and ticking its quest scripts). `--save` writes a baseline; `--compare` fails
//! (exit code 1) if any benchmark's median or 95th percentile got more than
//! 5% slower than the baseline. Baselines are only meaningful on the machine
//! that recorded them.

#![forbid(unsafe_code)]

use fnv_profile::{regressed, Summary};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

/// A named workload. `setup` runs once; `run` is timed `iters` times and
/// returns a number that is printed so the work can't be optimised away.
struct Bench {
    name: &'static str,
    run: Box<dyn FnMut() -> u64>,
}

fn synthetic() -> Vec<Bench> {
    let mut v = Vec::new();

    // 1024×1024 BC1 and BC3 decode (the CPU texture fallback).
    let mut rng = fnv_testkit::Rng::new(1);
    let bc1: Vec<u8> = (0..256 * 256 * 8).map(|_| rng.next_u64() as u8).collect();
    let bc3: Vec<u8> = (0..256 * 256 * 16).map(|_| rng.next_u64() as u8).collect();
    v.push(Bench {
        name: "dds/bc1_decode_1024",
        run: Box::new(move || {
            fnv_dds::decode::to_rgba8(fnv_dds::Format::Bc1, 1024, 1024, &bc1).len() as u64
        }),
    });
    v.push(Bench {
        name: "dds/bc3_decode_1024",
        run: Box::new(move || {
            fnv_dds::decode::to_rgba8(fnv_dds::Format::Bc3, 1024, 1024, &bc3).len() as u64
        }),
    });

    // Parse a synthetic plugin of 50,000 small records.
    let plugin = synthetic_plugin(50_000);
    v.push(Bench {
        name: "esm/parse_50k_records",
        run: Box::new(move || {
            let p = fnv_esm::Plugin::from_bytes(plugin.clone()).expect("synthetic plugin is valid");
            let mut n = 0u64;
            p.for_each_record(|_, r| {
                n += r.subrecords()?.len() as u64;
                Ok(())
            })
            .expect("synthetic plugin is valid");
            n
        }),
    });

    // Character animation: 300 characters on a 70-bone skeleton chain,
    // each posed by a 70-track clip with linear quaternion keys.
    let (skeleton, clip) = synthetic_character(70);
    let mut pose = fnv_nif::skin::SkeletonPose::default();
    let mut t = 0.0f32;
    v.push(Bench {
        name: "anim/300_characters_pose",
        run: Box::new(move || {
            let mut n = 0u64;
            for c in 0..300 {
                t += 1.0 / 60.0;
                clip.pose_into(&skeleton, t + c as f32 * 0.01, &mut pose);
                n += skeleton
                    .posed_bone("B69", &pose)
                    .map_or(0, |x| x.t[0] as u64);
            }
            n
        }),
    });

    // The per-frame thread pool's own cost: 300 tiny items handed out and
    // collected each frame (what posing characters adds besides the work).
    let pool = fnv_jobs::frame::FramePool::with_default_threads(
        |item: &std::sync::atomic::AtomicU64, add: &u64| {
            item.fetch_add(*add, std::sync::atomic::Ordering::Relaxed);
        },
    );
    let items: Vec<std::sync::Arc<std::sync::atomic::AtomicU64>> = (0..300)
        .map(|_| std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)))
        .collect();
    v.push(Bench {
        name: "jobs/frame_pool_300_items",
        run: Box::new(move || {
            pool.run(&items, 1);
            items[0].load(std::sync::atomic::Ordering::Relaxed)
        }),
    });

    // Skinned-mesh physics: 100 characters, each with a 3-strand cape of 8
    // bones, stepped through one 60 fps frame (2 sub-steps at 100 steps
    // per second, 10 iterations), as the framework's defaults have it.
    let mut cape = String::from(
        "<system><bone-default><mass>1</mass></bone-default><bone name='Spine'><mass>0</mass></bone>",
    );
    for strand in 0..3 {
        for b in 0..8 {
            cape.push_str(&format!("<bone name='S{strand}B{b}'/>"));
        }
    }
    cape.push_str("<generic-constraint-default><linearLowerLimit x='0' y='0' z='0'/><linearUpperLimit x='0' y='0' z='0'/><angularStiffness x='50' y='50' z='50'/><angularDamping x='0.5' y='0.5' z='0.5'/></generic-constraint-default>");
    for strand in 0..3 {
        for b in 0..8 {
            let parent = if b == 0 {
                "Spine".to_string()
            } else {
                format!("S{strand}B{}", b - 1)
            };
            cape.push_str(&format!(
                "<generic-constraint bodyA='{parent}' bodyB='S{strand}B{b}'/>"
            ));
        }
    }
    cape.push_str("</system>");
    let system = fnv_physics::smp::parse(cape.as_bytes()).expect("benchmark cape reads");
    let settings = fnv_physics::rig::Settings::default();
    let bone = |name: &str| {
        let (strand, b) = match name.strip_prefix('S').and_then(|r| r.split_once('B')) {
            Some((s, b)) => (s.parse::<f32>().ok()?, b.parse::<f32>().ok()? + 1.0),
            None => (1.0, 0.0),
        };
        Some(fnv_physics::sim::Pose {
            position: [(strand - 1.0) * 10.0, -5.0, 120.0 - b * 8.0],
            ..fnv_physics::sim::Pose::IDENTITY
        })
    };
    let mut rigs: Vec<fnv_physics::rig::Rig> = (0..100)
        .map(|_| {
            fnv_physics::rig::Rig::new(
                &system,
                &bone,
                fnv_physics::rig::DEFAULT_SCALE,
                &settings,
                &[],
            )
        })
        .collect();
    v.push(Bench {
        name: "physics/100_capes_one_frame",
        run: Box::new(move || {
            for rig in &mut rigs {
                rig.step(1.0 / 60.0, &bone, &settings);
            }
            rigs.iter().map(|r| r.world.bodies.len() as u64).sum()
        }),
    });

    // Job system: 20,000 tiny jobs through 4 workers.
    let jobs = fnv_jobs::JobSystem::new(4);
    v.push(Bench {
        name: "jobs/20k_tiny_jobs",
        run: Box::new(move || {
            let hs: Vec<_> = (0..20_000u64)
                .map(|i| jobs.submit(fnv_jobs::Priority::Normal, move || i))
                .collect();
            hs.into_iter().map(|h| h.wait().unwrap_or(0)).sum()
        }),
    });
    v
}

/// A chain skeleton of `bones` nodes ("B0".."Bn") 5 units apart, and a
/// clip turning every bone back and forth with linear quaternion keys.
fn synthetic_character(bones: usize) -> (fnv_nif::skin::Skeleton, fnv_world::actor::BoundClip) {
    use fnv_nif::anim::{
        ControlledBlock, ControllerSequence, Curve, KeyKind, Keyframes, QuatKey, RotationKeys,
        TransformInterpolator,
    };
    use fnv_nif::{AvObject, Block, Header, Nif, Node, ObjectNet, Transform};
    let header = |strings: Vec<String>| Header {
        version: fnv_nif::VERSION_20_2_0_7,
        user_version: 11,
        bs_version: 34,
        author: String::new(),
        process_script: String::new(),
        export_script: String::new(),
        block_types: Vec::new(),
        strings,
    };
    let names: Vec<String> = (0..bones).map(|i| format!("B{i}")).collect();
    let skeleton = Nif {
        header: header(names.clone()),
        blocks: (0..bones)
            .map(|i| {
                Block::Node(Node {
                    kind: "NiNode".into(),
                    av: AvObject {
                        net: ObjectNet {
                            name: Some(i as u32),
                            ..Default::default()
                        },
                        transform: Transform {
                            translation: [5.0, 0.0, 0.0],
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    children: if i + 1 < bones {
                        vec![i as u32 + 1]
                    } else {
                        vec![]
                    },
                    effects: Vec::new(),
                    extra: Vec::new(),
                })
            })
            .collect(),
        roots: vec![0],
    };
    let (s, c) = (0.2f32.sin(), 0.2f32.cos());
    let keys = Keyframes {
        rotation: RotationKeys::Quaternion {
            kind: KeyKind::Linear,
            keys: vec![
                QuatKey {
                    time: 0.0,
                    value: [c, 0.0, 0.0, s],
                },
                QuatKey {
                    time: 1.0,
                    value: [c, 0.0, 0.0, -s],
                },
                QuatKey {
                    time: 2.0,
                    value: [c, 0.0, 0.0, s],
                },
            ],
        },
        translation: Curve::default(),
        scale: Curve::default(),
    };
    let mut blocks = vec![Block::ControllerSequence(ControllerSequence {
        name: Some(bones as u32),
        blocks: (0..bones)
            .map(|i| ControlledBlock {
                interpolator: Some(1 + 2 * i as u32),
                controller: None,
                priority: 0,
                node_name: Some(i as u32),
                property_type: None,
                controller_type: None,
                controller_id: None,
                interpolator_id: None,
            })
            .collect(),
        weight: 1.0,
        text_keys: None,
        cycle: 0,
        frequency: 1.0,
        start: 0.0,
        stop: 2.0,
        manager: None,
        accum_root: None,
        notes: Vec::new(),
    })];
    for i in 0..bones {
        blocks.push(Block::TransformInterpolator(TransformInterpolator {
            translation: None,
            rotation: None,
            scale: None,
            data: Some(2 + 2 * i as u32),
        }));
        blocks.push(Block::Keyframes(keys.clone()));
    }
    let mut strings = names;
    strings.push("Idle".into());
    let animation = Nif {
        header: header(strings),
        blocks,
        roots: vec![0],
    };
    let skeleton = fnv_nif::skin::Skeleton::new(&skeleton);
    let clip = fnv_world::actor::BoundClip::new(&skeleton, std::sync::Arc::new(animation))
        .expect("the synthetic clip binds");
    (skeleton, clip)
}

fn synthetic_plugin(records: u32) -> Vec<u8> {
    fn sub(out: &mut Vec<u8>, sig: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(sig);
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
    }
    fn rec(out: &mut Vec<u8>, sig: &[u8; 4], id: u32, body: &[u8]) {
        out.extend_from_slice(sig);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(body);
    }
    let mut hedr = Vec::new();
    sub(&mut hedr, b"HEDR", &[0; 12]);
    let mut file = Vec::new();
    rec(&mut file, b"TES4", 0, &hedr);
    let mut group = Vec::new();
    for i in 0..records {
        let mut body = Vec::new();
        sub(&mut body, b"EDID", format!("Item{i}\0").as_bytes());
        sub(&mut body, b"DATA", &[7; 8]);
        sub(&mut body, b"MODL", b"clutter\\thing.nif\0");
        rec(&mut group, b"MISC", 0x800 + i, &body);
    }
    file.extend_from_slice(b"GRUP");
    file.extend_from_slice(&((group.len() + 24) as u32).to_le_bytes());
    file.extend_from_slice(b"MISC");
    file.extend_from_slice(&[0; 12]);
    file.extend(group);
    file
}

/// Game-state workloads; they need the executable (`FNV_EXE`) for its
/// command tables.
fn game(esm: &std::path::Path) -> Vec<Bench> {
    let mut v = Vec::new();
    let tables = std::env::var_os("FNV_EXE")
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| fnv_script::ExeTables::from_exe(&b).ok());
    let (Some(tables), Ok(Ok(plugin))) = (tables, fnv_esm::Plugin::open(esm)) else {
        return v;
    };
    let mut lo = fnv_esm::LoadOrder::new();
    if lo.add("FalloutNV.esm", plugin).is_err() {
        return v;
    }
    // The game borrows both for as long as the benchmarks exist.
    let lo: &'static fnv_esm::LoadOrder = Box::leak(Box::new(lo));
    let tables: &'static fnv_script::ExeTables = Box::leak(Box::new(tables));
    v.push(Bench {
        name: "real/game_new_falloutnv_esm",
        run: Box::new(move || {
            fnv_game::Game::new(lo, tables).map_or(0, |g| g.quest_count() as u64)
        }),
    });
    if let Ok(mut game) = fnv_game::Game::new(lo, tables) {
        v.push(Bench {
            name: "real/game_tick_600_frames",
            run: Box::new(move || (0..600).map(|_| game.tick(1.0 / 60.0) as u64).sum()),
        });
    }
    v
}

fn real(data: &std::path::Path) -> Vec<Bench> {
    let mut v = Vec::new();
    let esm = data.join("FalloutNV.esm");
    if let Ok(bytes) = std::fs::read(&esm) {
        v.push(Bench {
            name: "real/parse_falloutnv_esm",
            run: Box::new(move || {
                let Ok(p) = fnv_esm::Plugin::from_bytes(bytes.clone()) else {
                    return 0;
                };
                let mut n = 0u64;
                let _ = p.for_each_record(|_, r| {
                    n += r.subrecords()?.len() as u64;
                    Ok(())
                });
                n
            }),
        });
    }
    if let Ok(Ok(plugin)) = fnv_esm::Plugin::open(&esm) {
        let mut lo = fnv_esm::LoadOrder::new();
        if lo.add("FalloutNV.esm", plugin).is_ok() {
            v.push(Bench {
                name: "real/cell_index_falloutnv_esm",
                run: Box::new(move || {
                    fnv_world::CellIndex::build(&lo).map_or(0, |i| i.reference_count() as u64)
                }),
            });
        }
    }
    v.extend(game(&esm));
    let archives: Vec<fnv_bsa::Archive> = std::fs::read_dir(data)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    e.path()
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("bsa"))
                })
                .filter_map(|e| fnv_bsa::Archive::open(e.path()).ok())
                .collect()
        })
        .unwrap_or_default();
    let pick = |ext: &str| -> Vec<Vec<u8>> {
        archives
            .iter()
            .flat_map(|a| {
                a.entries()
                    .iter()
                    .filter(|e| e.path.ends_with(ext))
                    .filter_map(|e| a.read(e).ok())
            })
            .collect()
    };
    let meshes = pick(".nif");
    if !meshes.is_empty() {
        v.push(Bench {
            name: "real/parse_and_flatten_meshes",
            run: Box::new(move || {
                meshes
                    .iter()
                    .filter_map(|m| fnv_nif::Nif::parse(m).ok())
                    .map(|n| {
                        fnv_nif::flatten(&n)
                            .iter()
                            .map(|b| b.indices.len() as u64)
                            .sum::<u64>()
                    })
                    .sum()
            }),
        });
    }
    let textures = pick(".dds");
    if !textures.is_empty() {
        v.push(Bench {
            name: "real/parse_and_decode_textures",
            run: Box::new(move || {
                textures
                    .iter()
                    .filter_map(|t| {
                        fnv_dds::Dds::parse(t)
                            .ok()
                            .map(|d| d.decode_rgba().len() as u64)
                    })
                    .sum()
            }),
        });
    }
    v
}

fn read_baseline(path: &PathBuf) -> Result<BTreeMap<String, Summary>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = BTreeMap::new();
    for line in text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [name, p50, p95, samples] = f[..] else {
            return Err(format!("bad baseline line: {line}"));
        };
        let num = |s: &str| {
            s.parse::<f64>()
                .map_err(|_| format!("bad number in: {line}"))
        };
        out.insert(
            name.to_string(),
            Summary {
                p50: num(p50)?,
                p95: num(p95)?,
                samples: num(samples)? as usize,
                ..Default::default()
            },
        );
    }
    Ok(out)
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    let (mut iters, mut save, mut compare, mut only) = (15usize, None, None, None::<String>);
    while let Some(a) = args.next() {
        let mut val = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--iters" => iters = val()?.parse().map_err(|_| "bad --iters")?,
            "--save" => save = Some(PathBuf::from(val()?)),
            "--compare" => compare = Some(PathBuf::from(val()?)),
            "--only" => only = Some(val()?),
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    let mut benches = synthetic();
    if let Some(d) = std::env::var_os("FNV_DATA") {
        benches.extend(real(std::path::Path::new(&d)));
    }
    let baseline = compare.as_ref().map(read_baseline).transpose()?;

    let mut ok = true;
    let mut lines = vec![format!(
        "# fnvbench baseline: name p50_ms p95_ms samples ({iters} iterations)"
    )];
    println!(
        "{:<34} {:>10} {:>10} {:>10}  vs baseline",
        "benchmark", "p50 ms", "p95 ms", "max ms"
    );
    let mut scratch = Vec::new();
    for b in benches
        .iter_mut()
        .filter(|b| only.as_deref().is_none_or(|o| b.name.contains(o)))
    {
        let _warm = (b.run)();
        let mut samples = Vec::with_capacity(iters);
        let mut checksum = 0u64;
        for _ in 0..iters.max(1) {
            let t = Instant::now();
            checksum = checksum.wrapping_add((b.run)());
            samples.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let s = Summary::of(&samples, &mut scratch);
        let verdict = match baseline.as_ref().and_then(|bl| bl.get(b.name)) {
            Some(base) if regressed(base, &s, 0.05, 0.05) => {
                ok = false;
                format!("SLOWER (was {:.3} / {:.3})", base.p50, base.p95)
            }
            Some(base) => format!("ok ({:+.1}%)", (s.p50 / base.p50.max(1e-9) - 1.0) * 100.0),
            None => String::new(),
        };
        println!(
            "{:<34} {:>10.3} {:>10.3} {:>10.3}  {verdict}   [{checksum}]",
            b.name, s.p50, s.p95, s.max
        );
        lines.push(format!(
            "{} {:.4} {:.4} {}",
            b.name, s.p50, s.p95, s.samples
        ));
    }
    if let Some(path) = save {
        std::fs::write(&path, lines.join("\n") + "\n")
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!("baseline written to {}", path.display());
    }
    Ok(ok)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("fnvbench: performance regressed beyond 5%");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("fnvbench: {e}");
            ExitCode::from(2)
        }
    }
}
