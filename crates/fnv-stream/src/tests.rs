//! Streams a synthetic world: every cell holds one cube at its centre.
//! Needs any graphics adapter (software ones included); skips without.

use super::*;
use fnv_nif::Batch;
use fnv_render::{Gpu, Lighting, MeshInstances, OrbitCamera};
use std::sync::atomic::{AtomicUsize, Ordering};

fn cube() -> Batch {
    let mut b = Batch::default();
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    for (n, u, v) in faces {
        let base = b.positions.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            b.positions.push(std::array::from_fn(|k| {
                500.0 * (n[k] + su * u[k] + sv * v[k])
            }));
            b.normals.push(n);
            b.uvs.push([0.0, 0.0]);
        }
        b.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    b
}

/// A loader for the synthetic world, counting how often it runs. Column
/// 50 is empty and column 60 fails to load.
fn world_loader(loads: Arc<AtomicUsize>) -> Arc<Loader> {
    Arc::new(move |(x, y): Grid| {
        loads.fetch_add(1, Ordering::SeqCst);
        match x {
            50 => return Ok(None),
            60 => return Err(format!("cell {x},{y} is broken")),
            _ => {}
        }
        let at = [glam::Mat4::from_translation(glam::Vec3::new(
            (x as f32 + 0.5) * CELL_SIZE,
            (y as f32 + 0.5) * CELL_SIZE,
            0.0,
        ))];
        let batches = [cube()];
        Ok(Some(fnv_render::prepare(
            &[MeshInstances {
                batches: &batches,
                transforms: &at,
            }],
            &mut |_| None,
        )))
    })
}

/// A renderer for one test at a time. Tests run on parallel threads, and
/// several devices at once on a CI machine's software adapter have
/// crashed the process inside the graphics stack (an access violation on
/// Windows); the game itself only ever has one device.
struct OneAtATime {
    renderer: Renderer,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for OneAtATime {
    type Target = Renderer;

    fn deref(&self) -> &Renderer {
        &self.renderer
    }
}

fn renderer() -> Option<OneAtATime> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding the turn must not fail the rest.
    let turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match Gpu::headless() {
        Ok(gpu) => {
            eprintln!("rendering on {}", gpu.adapter_name());
            Some(OneAtATime {
                renderer: Renderer::new(gpu, fnv_render::renderer::COLOR_FORMAT),
                _turn: turn,
            })
        }
        Err(e) => {
            eprintln!("no adapter, skipping: {e}");
            None
        }
    }
}

#[test]
fn grid_positions() {
    assert_eq!(grid_of(0.0, 0.0), (0, 0));
    assert_eq!(grid_of(4095.9, -0.1), (0, -1));
    assert_eq!(grid_of(-4096.0, 8192.0), (-1, 2));
    assert_eq!(rings((0, 0), (2, -3)), 3);
}

#[test]
fn loads_what_is_near_and_drops_what_is_far() {
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let mut s = Streamer::new(Arc::new(JobSystem::new(2)), 1, world_loader(loads.clone()));

    // The first frame only asks; nothing is drawn yet and nothing blocks.
    let first = s.update(&r, (0, 0), u64::MAX);
    assert_eq!(first.requested, 9);
    assert_eq!(first.ready + first.pending, 9);

    let settled = s.settle(&r, (0, 0));
    assert_eq!((settled.ready, settled.pending), (9, 0));
    assert_eq!((s.models().len(), loads.load(Ordering::SeqCst)), (9, 9));

    // One cell east: three new cells; the column left behind is within the
    // margin and stays.
    let moved = s.settle(&r, (1, 0));
    assert_eq!((moved.ready, loads.load(Ordering::SeqCst)), (12, 12));
    // Back again: nothing is loaded twice.
    let back = s.settle(&r, (0, 0));
    assert_eq!((back.ready, back.requested), (12, 0));
    assert_eq!(loads.load(Ordering::SeqCst), 12);

    // Far away: everything from before is dropped.
    let far = s.update(&r, (10, 10), u64::MAX);
    assert_eq!((far.dropped, far.requested), (12, 9));
    let far = s.settle(&r, (10, 10));
    assert_eq!(far.ready, 9);
    assert!(s.errors().is_empty());

    // The loaded cells draw as one scene.
    let models = s.models();
    let cam = OrbitCamera::framing(
        glam::Vec3::new(9.0 * CELL_SIZE, 9.0 * CELL_SIZE, -500.0),
        glam::Vec3::new(12.0 * CELL_SIZE, 12.0 * CELL_SIZE, 500.0),
    );
    let image = r.render_scene_to_rgba(&models, &cam, 96, 96, &Lighting::default());
    let distinct: std::collections::HashSet<&[u8]> = image.chunks_exact(4).collect();
    assert!(distinct.len() > 2, "the cubes should show");
    let drawn: u64 = models.iter().map(|m| m.drawn().instances).sum();
    assert_eq!(drawn, 9);
}

#[test]
fn uploads_stay_within_the_frame_budget() {
    let Some(r) = renderer() else { return };
    let mut s = Streamer::new(
        Arc::new(JobSystem::new(2)),
        2,
        world_loader(Arc::new(AtomicUsize::new(0))),
    );
    // A budget smaller than any cell: exactly one cell a frame.
    let mut frames_with_uploads = 0;
    loop {
        let u = s.update(&r, (0, 0), 1);
        assert!(u.uploaded <= 1, "more than the budget allows");
        frames_with_uploads += u.uploaded;
        if u.pending == 0 {
            assert_eq!(u.ready, 25);
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(frames_with_uploads, 25);
}

#[test]
fn empty_and_broken_cells_are_remembered() {
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let mut s = Streamer::new(Arc::new(JobSystem::new(2)), 0, world_loader(loads.clone()));
    assert_eq!(s.settle(&r, (50, 0)).ready, 0);
    assert_eq!(s.settle(&r, (60, 3)).ready, 0);
    assert_eq!(s.errors(), [((60, 3), "cell 60,3 is broken".to_string())]);
    // Asking again does not load them again.
    s.settle(&r, (60, 3));
    assert_eq!(loads.load(Ordering::SeqCst), 2);
}

#[test]
fn far_cells_stay_cached_within_the_memory_budget() {
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let mut s = Streamer::new(Arc::new(JobSystem::new(2)), 0, world_loader(loads.clone()));
    let here = s.settle(&r, (0, 0));
    let cell = here.loaded_bytes;
    assert!(cell > 0 && here.ready == 1);

    // Room for three cells. Walking away keeps the cells behind in memory
    // but out of the picture.
    s.set_memory_budget(cell * 3);
    s.settle(&r, (5, 0));
    let third = s.settle(&r, (10, 0));
    assert_eq!((third.ready, third.cached, third.dropped), (1, 2, 0));
    assert_eq!(third.loaded_bytes, cell * 3);
    assert_eq!(s.models().len(), 1);

    // Coming back to a cached cell needs no load.
    let before = loads.load(Ordering::SeqCst);
    let back = s.update(&r, (5, 0), u64::MAX);
    assert_eq!((back.requested, back.ready, back.cached), (0, 1, 2));
    assert_eq!(loads.load(Ordering::SeqCst), before);

    // A fourth cell goes over the budget: the farthest cached one is
    // freed, never one that is drawn.
    let fourth = s.settle(&r, (12, 0));
    assert_eq!((fourth.ready, fourth.cached), (1, 2));
    assert_eq!(fourth.loaded_bytes, cell * 3);
    let again = s.update(&r, (0, 0), u64::MAX);
    assert_eq!(again.requested, 1, "(0, 0) was the one freed");

    // Without a budget, cached cells are freed at once.
    s.set_memory_budget(0);
    let none = s.settle(&r, (0, 0));
    assert_eq!((none.ready, none.cached, none.loaded_bytes), (1, 0, cell));
}

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

fn record(sig: &[u8; 4], id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(&[0; 4]);
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&[0; 8]);
    v.extend_from_slice(body);
    v
}

fn group(label: u32, kind: i32, children: &[u8]) -> Vec<u8> {
    let mut v = b"GRUP".to_vec();
    v.extend_from_slice(&((children.len() + 24) as u32).to_le_bytes());
    v.extend_from_slice(&label.to_le_bytes());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(&[0; 8]);
    v.extend_from_slice(children);
    v
}

/// A door reference at `x` on the X axis leading to door `to`.
fn door(id: u32, x: f32, to: u32) -> Vec<u8> {
    let mut data = x.to_le_bytes().to_vec();
    data.extend_from_slice(&[0; 20]);
    let mut xtel = to.to_le_bytes().to_vec();
    xtel.extend_from_slice(&[0; 28]);
    let mut body = sub(b"NAME", &0x100u32.to_le_bytes());
    body.extend(sub(b"XTEL", &xtel));
    body.extend(sub(b"DATA", &data));
    record(b"REFR", id, &body)
}

/// A world 0x20 with one cell 0x21 holding two doors: at x = 5000 into
/// interior 0x10, at x = 50000 into interior 0x11.
fn doors_index() -> fnv_world::CellIndex {
    let mut f = record(b"TES4", 0, &sub(b"HEDR", &[0; 12]));
    let mut interiors = Vec::new();
    for (cell, inside, outside) in [(0x10, 0x30, 0x31), (0x11, 0x32, 0x33)] {
        interiors.extend(record(b"CELL", cell, &sub(b"DATA", &[1])));
        interiors.extend(group(cell, 6, &group(cell, 8, &door(inside, 0.0, outside))));
    }
    f.extend(group(
        u32::from_le_bytes(*b"CELL"),
        0,
        &group(0, 2, &group(0, 3, &interiors)),
    ));
    let mut kids = door(0x31, 5000.0, 0x30);
    kids.extend(door(0x33, 50000.0, 0x32));
    // The exterior cell is at grid (1, 0), where the first door stands.
    let mut cell_body = sub(b"DATA", &[2]);
    cell_body.extend(sub(b"XCLC", &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    let mut cell = record(b"CELL", 0x21, &cell_body);
    cell.extend(group(0x21, 6, &group(0x21, 8, &kids)));
    let mut world = record(b"WRLD", 0x20, &[]);
    world.extend(group(0x20, 1, &group(0, 4, &group(0, 5, &cell))));
    f.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    let mut lo = fnv_esm::LoadOrder::new();
    lo.add("Doors.esm", fnv_esm::Plugin::from_bytes(f).unwrap())
        .unwrap();
    fnv_world::CellIndex::build(&lo).unwrap()
}

#[test]
fn interiors_behind_nearby_doors_are_loaded_ahead() {
    use crate::portals::Portals;
    use fnv_esm::GlobalFormId;
    let Some(r) = renderer() else { return };
    let index = doors_index();
    let world = fnv_world::Space::World(GlobalFormId(0x20));
    let loads = Arc::new(AtomicUsize::new(0));
    let cells = world_loader(loads.clone());
    let loader: Arc<crate::portals::InteriorLoader> =
        Arc::new(move |cell: GlobalFormId| cells((cell.0 as i32, 0)));
    let mut p = Portals::new(Arc::new(JobSystem::new(2)), 1000.0, loader);
    let (first, second) = (GlobalFormId(0x10), GlobalFormId(0x11));

    // Far from every door: nothing to do.
    let idle = p.update(&r, &index, world, [20000.0, 0.0, 0.0], u64::MAX);
    assert_eq!(idle, Update::default());

    // Within reach of the first door: its interior is loaded, the other
    // is not, and the frame did not wait for it.
    let near = [4500.0, 0.0, 0.0];
    assert_eq!(p.update(&r, &index, world, near, u64::MAX).requested, 1);
    let ready = p.settle(&r, &index, world, near);
    assert_eq!((ready.ready, loads.load(Ordering::SeqCst)), (1, 1));
    assert!(p.model(first).is_some() && p.model(second).is_none());

    // Walking off frees it; with a memory budget it stays cached, and
    // coming back loads nothing.
    let gone = p.update(&r, &index, world, [20000.0, 0.0, 0.0], u64::MAX);
    assert_eq!((gone.dropped, gone.loaded_bytes), (1, 0));
    assert!(p.model(first).is_none());
    p.set_memory_budget(u64::MAX);
    p.settle(&r, &index, world, near);
    let cached = p.update(&r, &index, world, [50000.0, 0.0, 0.0], u64::MAX);
    assert_eq!((cached.cached, cached.requested), (1, 1));
    assert!(p.model(first).is_some());
    p.settle(&r, &index, world, [50000.0, 0.0, 0.0]);
    assert!(p.model(second).is_some());
    let back = p.update(&r, &index, world, near, u64::MAX);
    assert_eq!((back.requested, back.ready, back.cached), (0, 1, 1));
    assert_eq!(loads.load(Ordering::SeqCst), 3);
    assert!(p.errors().is_empty());

    // From inside an interior, the door leads out to the world: nothing
    // for this set to load.
    let inside = fnv_world::Space::Interior(first);
    assert_eq!(
        p.update(&r, &index, inside, [0.0; 3], u64::MAX).requested,
        0
    );
}

/// The doors world as a source of cube cells and cube interiors.
struct Cubes {
    index: fnv_world::CellIndex,
    cells: Arc<Loader>,
}

impl crate::travel::WorldSource for Cubes {
    fn index(&self) -> &fnv_world::CellIndex {
        &self.index
    }

    fn cell_loader(&self, _world: fnv_esm::GlobalFormId) -> Arc<Loader> {
        self.cells.clone()
    }

    fn interior_loader(&self) -> Arc<crate::portals::InteriorLoader> {
        let cells = self.cells.clone();
        Arc::new(move |cell: fnv_esm::GlobalFormId| cells((1000 + cell.0 as i32, 0)))
    }
}

#[test]
fn a_traveller_walks_through_doors_without_waiting() {
    use crate::travel::{Limits, Travel};
    use fnv_esm::GlobalFormId;
    use fnv_world::Space;
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let source = Cubes {
        index: doors_index(),
        cells: world_loader(loads.clone()),
    };
    let (outside, inside) = (
        Space::World(GlobalFormId(0x20)),
        Space::Interior(GlobalFormId(0x10)),
    );
    let limits = Limits {
        radius: 1,
        arrival_radius: 1,
        reach: 1000.0,
        memory: u64::MAX,
    };
    let mut t = Travel::new(
        Box::new(source),
        Arc::new(JobSystem::new(2)),
        outside,
        limits,
    );

    // Outside, away from the door: nine cells, no interior, no door to use.
    let away = [4500.0, 3000.0, 0.0];
    let update = t.settle(&r, away);
    assert_eq!((update.cells.ready, update.interiors.ready), (9, 0));
    assert_eq!(t.models().len(), 9);
    assert!(t.crossing(away, 200.0).is_none());

    // Walking up to the door loads what is behind it; at the door, the
    // crossing is ready before it is used.
    let at_door = [4900.0, 0.0, 0.0];
    assert!(!t.crossing(at_door, 200.0).unwrap().ready);
    t.settle(&r, at_door);
    let crossing = t.crossing(at_door, 200.0).unwrap();
    assert_eq!((crossing.to, crossing.ready), (inside, true));
    assert_eq!(crossing.door, GlobalFormId(0x31));

    // Outside, the loaded cells are the grid cells that exist (one, in
    // this world); inside, the interior.
    assert_eq!(t.loaded_cells(), [GlobalFormId(0x21)]);
    // Crossing loads nothing: the interior is drawn from the next frame.
    let before = loads.load(Ordering::SeqCst);
    t.cross(&crossing);
    assert_eq!(t.space(), inside);
    assert_eq!(t.models().len(), 1);
    assert_eq!(loads.load(Ordering::SeqCst), before);
    assert_eq!(t.loaded_cells(), [GlobalFormId(0x10)]);

    // Inside, by the door that leads back out, the world around its
    // arrival point (the origin) is kept ready, reusing the cells that
    // were loaded outside.
    let update = t.settle(&r, crossing.position);
    assert_eq!(update.interiors.ready, 1);
    assert!(update.ahead.ready >= 9 && update.cells == Update::default());
    assert_eq!(t.models().len(), 1, "still drawing the interior");
    let back = t.crossing(crossing.position, 200.0).unwrap();
    assert_eq!((back.to, back.ready), (outside, true));
    let before = loads.load(Ordering::SeqCst);
    t.cross(&back);
    assert_eq!(t.space(), outside);
    assert!(t.models().len() >= 9);
    assert_eq!(loads.load(Ordering::SeqCst), before);
    let update = t.update(&r, back.position, u64::MAX);
    assert_eq!(update.cells.requested, 0, "everything was there already");
    assert!(t.errors().is_empty());
}

/// A door mesh in memory: a "Leaf" node holding a slab (200 thick along X,
/// 1000 wide and high) centred 1000 units along +Y, and an "Open" clip
/// turning it a quarter about Z (taking it to -X) over one second;
/// "Close" turns it back.
fn swinging_door() -> fnv_world::animated::AnimatedMesh {
    use fnv_nif::anim::*;
    use fnv_nif::*;
    let key = |time: f32, value: f32| Key {
        time,
        value,
        in_tangent: 0.0,
        out_tangent: 0.0,
        tbc: [0.0; 3],
    };
    let turn = |from: f32, to: f32| {
        let flat = || Curve {
            kind: KeyKind::Linear,
            keys: vec![key(0.0, 0.0)],
        };
        Block::Keyframes(Keyframes {
            rotation: RotationKeys::Xyz(Box::new([
                flat(),
                flat(),
                Curve {
                    kind: KeyKind::Linear,
                    keys: vec![key(0.0, from), key(1.0, to)],
                },
            ])),
            translation: Curve::default(),
            scale: Curve::default(),
        })
    };
    let sequence = |name: u32, interpolator: u32| {
        Block::ControllerSequence(ControllerSequence {
            name: Some(name),
            blocks: vec![ControlledBlock {
                interpolator: Some(interpolator),
                controller: None,
                priority: 0,
                node_name: Some(1),
                property_type: None,
                controller_type: None,
                controller_id: None,
                interpolator_id: None,
            }],
            weight: 1.0,
            text_keys: None,
            cycle: 2,
            frequency: 1.0,
            start: 0.0,
            stop: 1.0,
            manager: None,
            accum_root: None,
            notes: Vec::new(),
        })
    };
    let interpolator = |data: u32| {
        Block::TransformInterpolator(TransformInterpolator {
            translation: None,
            rotation: None,
            scale: None,
            data: Some(data),
        })
    };
    let c = cube();
    let shifted: Vec<[f32; 3]> = c
        .positions
        .iter()
        .map(|p| [p[0] / 5.0, p[1] + 1000.0, p[2]])
        .collect();
    let triangles: Vec<[u16; 3]> = c
        .indices
        .chunks_exact(3)
        .map(|t| [t[0] as u16, t[1] as u16, t[2] as u16])
        .collect();
    let node = |name: u32, children: Vec<u32>| {
        Block::Node(Node {
            kind: "NiNode".into(),
            av: AvObject {
                net: ObjectNet {
                    name: Some(name),
                    ..Default::default()
                },
                ..Default::default()
            },
            children,
            effects: Vec::new(),
            extra: Vec::new(),
        })
    };
    let nif = Nif {
        header: Header {
            version: VERSION_20_2_0_7,
            user_version: 11,
            bs_version: 34,
            author: String::new(),
            process_script: String::new(),
            export_script: String::new(),
            block_types: Vec::new(),
            strings: ["Root", "Leaf", "Open", "Close"].map(String::from).to_vec(),
        },
        blocks: vec![
            node(0, vec![1]),
            node(1, vec![2]),
            Block::Geometry(Geometry {
                strips: false,
                av: AvObject::default(),
                data: Some(3),
                skin: None,
            }),
            Block::GeometryData(GeometryData {
                vertices: shifted,
                normals: c.normals.clone(),
                triangles,
                ..Default::default()
            }),
            sequence(2, 5),
            interpolator(6),
            turn(0.0, std::f32::consts::FRAC_PI_2),
            sequence(3, 8),
            interpolator(9),
            turn(std::f32::consts::FRAC_PI_2, 0.0),
        ],
        roots: vec![0],
    };
    fnv_world::animated::AnimatedMesh::new(nif).expect("the leaf moves")
}

#[test]
fn doors_swing_open_and_closed_in_their_cell_model() {
    use crate::doors::{CellDoors, DoorMotion, DoorSlot};
    use fnv_esm::GlobalFormId;
    use fnv_render::camera::Mat4;
    let Some(r) = renderer() else { return };
    let door = Arc::new(swinging_door());
    let placement = fnv_world::transform::Placement::new([0.0; 3], [0.0; 3], 1.0, false);
    let rest: Vec<Mat4> = door
        .pose(None, 0.0)
        .iter()
        .map(|xf| Mat4::from_cols_array(&placement.then(xf).to_cols_array()))
        .collect();
    let model = r.upload(
        fnv_render::prepare(
            &[MeshInstances {
                batches: &door.parts[0],
                transforms: &rest,
            }],
            &mut |_| None,
        )
        .with_payload(crate::CellPayload {
            actors: Default::default(),
            references: Vec::new(),
            doors: CellDoors(vec![DoorSlot {
                starts_open: false,
                reference: GlobalFormId(0x42),
                mesh: door.clone(),
                placement,
                parts: vec![(0, 0)],
            }]),
        }),
    );
    // Looking down on the hinge: the closed leaf is at +Y, the open one at -X.
    let cam = fnv_render::FlyCamera {
        position: glam::Vec3::new(0.0, 0.0, 9000.0),
        yaw: 0.0,
        pitch: -std::f32::consts::FRAC_PI_2 + 0.001,
        fov_y: 0.8,
    };
    let shot = |m: &fnv_render::Model| r.render_to_rgba(m, &cam, 48, 48, &Lighting::default());
    let closed = shot(&model);
    let models = [&model];
    let mut motion = DoorMotion::default();
    assert_eq!(motion.open(&models, GlobalFormId(0x42)), Some(1.0));
    assert_eq!(
        motion.open(&models, GlobalFormId(0x43)),
        None,
        "no such door"
    );
    motion.advance(0.5);
    motion.apply(&models);
    let half = shot(&model);
    assert!(!motion.is_open(GlobalFormId(0x42)));
    motion.advance(0.6);
    motion.apply(&models);
    assert!(motion.is_open(GlobalFormId(0x42)));
    let open = shot(&model);
    assert!(closed != half && half != open && closed != open);
    // Closing part way, then the rest: back where it started.
    assert_eq!(motion.close(&models, GlobalFormId(0x42)), Some(1.0));
    motion.advance(0.25);
    motion.apply(&models);
    assert_eq!(
        motion.open(&models, GlobalFormId(0x42)),
        Some(0.25),
        "turns round"
    );
    assert_eq!(motion.close(&models, GlobalFormId(0x42)), Some(0.75));
    motion.advance(1.0);
    motion.apply(&models);
    assert_eq!(shot(&model), closed);
    // A door the game (or its placement) has open is shown fully open
    // when its cell arrives; a closed one stays at rest.
    let mut asked = Vec::new();
    let mut fresh = DoorMotion::default();
    fresh.refresh(&models, &mut |door, placed_open| {
        asked.push((door, placed_open));
        true
    });
    fresh.apply(&models);
    assert_eq!(asked, [(GlobalFormId(0x42), false)]);
    assert!(fresh.is_open(GlobalFormId(0x42)));
    assert_eq!(shot(&model), open);
    let mut shut = DoorMotion::default();
    shut.refresh(&models, &mut |_, _| false);
    assert!(!shut.is_open(GlobalFormId(0x42)));
}

#[test]
fn a_swinging_doors_opening_is_its_leaf_at_rest() {
    use crate::doors::{opening, CellDoors, DoorSlot, DOORWAY_DEPTH};
    use fnv_esm::GlobalFormId;
    let Some(r) = renderer() else { return };
    let door = Arc::new(swinging_door());
    // Placed 100 along +X.
    let placement = fnv_world::transform::Placement::new([100.0, 0.0, 0.0], [0.0; 3], 1.0, false);
    let rest = [glam::Mat4::IDENTITY];
    let model = r.upload(
        fnv_render::prepare(
            &[MeshInstances {
                batches: &door.parts[0],
                transforms: &rest,
            }],
            &mut |_| None,
        )
        .with_payload(crate::CellPayload {
            actors: Default::default(),
            references: Vec::new(),
            doors: CellDoors(vec![DoorSlot {
                starts_open: false,
                reference: GlobalFormId(7),
                mesh: door.clone(),
                placement,
                parts: vec![(0, 0)],
            }]),
        }),
    );
    let (corners, plane) = opening(&[&model], GlobalFormId(7), [-900.0, 1000.0, 0.0]).unwrap();
    // Across the slab's middle (x = 100), 500..1500 along Y, -500..500 up.
    for c in corners {
        assert!((c.x - 100.0).abs() < 1e-3, "{c}");
        assert!(
            (500.0..=1500.0).contains(&c.y) && (-500.0..=500.0).contains(&c.z),
            "{c}"
        );
    }
    let ys: Vec<f32> = corners.iter().map(|c| c.y).collect();
    assert!(ys.contains(&500.0) && ys.contains(&1500.0));
    // The plane faces away from the outside point, pushed in.
    let side = |p: glam::Vec3| plane.dot(p.extend(1.0));
    assert!(side(glam::Vec3::new(-900.0, 1000.0, 0.0)) < 0.0);
    assert!(side(glam::Vec3::new(100.0 + DOORWAY_DEPTH + 1.0, 1000.0, 0.0)) > 0.0);
    assert!(side(glam::Vec3::new(100.0 + DOORWAY_DEPTH - 1.0, 1000.0, 0.0)) < 0.0);
    assert!(opening(&[&model], GlobalFormId(8), [0.0; 3]).is_none());
}

#[test]
fn disabled_references_are_hidden_until_enabled() {
    use crate::visibility::{apply, RefSlot};
    use fnv_esm::GlobalFormId;
    use fnv_render::camera::Mat4;
    use fnv_world::scene::Placements;
    let Some(r) = renderer() else { return };
    let door = swinging_door();
    let at = |x: f32| Mat4::from_translation(fnv_render::camera::Vec3::new(x, 0.0, 0.0));
    let slot = |id: u32, at: usize, disabled| {
        RefSlot::new(Placements {
            reference: GlobalFormId(id),
            instances: vec![(0, at)],
            disabled,
        })
    };
    let model = r.upload(
        fnv_render::prepare(
            &[MeshInstances {
                batches: &door.parts[0],
                transforms: &[at(0.0), at(50.0)],
            }],
            &mut |_| None,
        )
        .with_payload(crate::CellPayload {
            actors: Default::default(),
            doors: Default::default(),
            references: vec![slot(0x10, 0, false), slot(0x11, 1, true)],
        }),
    );
    let cam = fnv_render::OrbitCamera::framing([-100.0; 3].into(), [150.0, 100.0, 100.0].into());
    let light = fnv_render::Lighting::default();
    let drawn = |m: &fnv_render::Model| {
        r.render_to_rgba(m, &cam, 32, 24, &light);
        m.drawn().instances
    };
    assert_eq!(drawn(&model), 2, "everything until visibility is applied");
    // Without a game: as the records start.
    apply(&[&model], &mut |_, starts| starts);
    assert_eq!(drawn(&model), 1);
    // A script enables the second and disables the first.
    apply(&[&model], &mut |id, _| id == GlobalFormId(0x10));
    assert_eq!(drawn(&model), 1);
    let payload = model.payload::<crate::CellPayload>().unwrap();
    assert!(payload.references[0].is_hidden() && !payload.references[1].is_hidden());
    apply(&[&model], &mut |_, _| false);
    assert_eq!(drawn(&model), 2);
}
