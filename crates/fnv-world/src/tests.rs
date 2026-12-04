use super::*;
use fnv_esm::Plugin;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

fn record(sig: &[u8; 4], id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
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

fn refr(id: u32, base: u32) -> Vec<u8> {
    let mut body = sub(b"NAME", &base.to_le_bytes());
    body.extend(sub(b"DATA", &[0; 24]));
    record(b"REFR", id, &body)
}

/// A placed object at a world position.
fn refr_at(id: u32, base: u32, x: f32, y: f32) -> Vec<u8> {
    let mut data = Vec::new();
    for v in [x, y, 0.0, 0.0, 0.0, 0.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut body = sub(b"NAME", &base.to_le_bytes());
    body.extend(sub(b"DATA", &data));
    record(b"REFR", id, &body)
}

/// A worldspace 0x20 whose persistent cell 0x30 holds 0x31 (standing in
/// grid cell 0x21 at (3, -2)) and 0x32 (over no cell).
fn world_with_persistent_references() -> Plugin {
    let mut f = header(&[]);
    // As in the game's files: it carries a grid position of (0, 0).
    let mut at_origin = sub(b"DATA", &[2]);
    at_origin.extend(sub(b"XCLC", &[0; 12]));
    let mut persistent = record(b"CELL", 0x30, &at_origin);
    let mut kids = refr_at(0x31, 0x100, 3.5 * 4096.0, -1.5 * 4096.0);
    kids.extend(refr_at(0x32, 0x100, 90.0 * 4096.0, 0.0));
    persistent.extend(group(0x30, 6, &group(0x30, 8, &kids)));

    let mut xclc = 3i32.to_le_bytes().to_vec();
    xclc.extend_from_slice(&(-2i32).to_le_bytes());
    xclc.extend_from_slice(&[0; 4]);
    let mut cell_body = sub(b"DATA", &[2]);
    cell_body.extend(sub(b"XCLC", &xclc));
    let mut ext = record(b"CELL", 0x21, &cell_body);
    ext.extend(group(0x21, 6, &group(0x21, 9, &refr(0x22, 0x100))));

    let mut world = record(b"WRLD", 0x20, &sub(b"EDID", b"World\0"));
    persistent.extend(group(0, 4, &group(0, 5, &ext)));
    world.extend(group(0x20, 1, &persistent));
    f.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    Plugin::from_bytes(f).unwrap()
}

#[test]
fn persistent_references_of_a_worldspace_are_listed_with_their_grid_cell() {
    let mut lo = LoadOrder::new();
    lo.add("Base.esm", world_with_persistent_references())
        .unwrap();
    let idx = CellIndex::build(&lo).unwrap();
    let ids = |c: u32| {
        idx.refs(GlobalFormId(c))
            .iter()
            .map(|r| r.0 .0)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(0x21), vec![0x22, 0x31], "drawn with the cell under it");
    assert_eq!(ids(0x30), vec![0x32], "over no cell: stays where it is");
    // It still belongs to the persistent cell.
    assert_eq!(idx.cell_of(GlobalFormId(0x31)), Some(GlobalFormId(0x30)));
    assert_eq!(idx.reference_count(), 3);
    assert!(
        idx.exterior(GlobalFormId(0x20), 0, 0).is_none(),
        "the persistent cell is not a grid cell"
    );
}

fn header(masters: &[&str]) -> Vec<u8> {
    let mut h = sub(b"HEDR", &[0; 12]);
    for m in masters {
        h.extend(sub(b"MAST", format!("{m}\0").as_bytes()));
        h.extend(sub(b"DATA", &[0; 8]));
    }
    record(b"TES4", 0, &h)
}

/// Base.esm: an interior cell 0x10 with refs 0x11, 0x12; a worldspace 0x20
/// with exterior cell 0x21 at (3, -2) holding ref 0x22 and LAND 0x23.
fn base() -> Plugin {
    let mut f = header(&[]);
    let interior = record(b"CELL", 0x10, &sub(b"DATA", &[1]));
    let mut kids = refr(0x11, 0x100);
    kids.extend(refr(0x12, 0x100));
    let mut block = interior;
    block.extend(group(0x10, 6, &group(0x10, 9, &kids)));
    f.extend(group(
        u32::from_le_bytes(*b"CELL"),
        0,
        &group(0, 2, &group(0, 3, &block)),
    ));

    let mut xclc = 3i32.to_le_bytes().to_vec();
    xclc.extend_from_slice(&(-2i32).to_le_bytes());
    xclc.extend_from_slice(&[0; 4]);
    let mut cell_body = sub(b"DATA", &[2]);
    cell_body.extend(sub(b"XCLC", &xclc));
    let mut ext = record(b"CELL", 0x21, &cell_body);
    let mut ext_kids = refr(0x22, 0x100);
    ext_kids.extend(record(b"LAND", 0x23, &sub(b"DATA", &0u32.to_le_bytes())));
    ext.extend(group(0x21, 6, &group(0x21, 9, &ext_kids)));
    let mut world = record(b"WRLD", 0x20, &sub(b"EDID", b"World\0"));
    world.extend(group(0x20, 1, &group(0, 4, &group(0, 5, &ext))));
    f.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    Plugin::from_bytes(f).unwrap()
}

/// Mod.esp moves ref 0x12 from the interior to the exterior cell.
fn moving_mod() -> Plugin {
    let mut f = header(&["Base.esm"]);
    let mut cell = record(b"CELL", 0x21, &sub(b"DATA", &[2]));
    cell.extend(group(0x21, 6, &group(0x21, 9, &refr(0x12, 0x100))));
    let mut world = record(b"WRLD", 0x20, &[]);
    world.extend(group(0x20, 1, &group(0, 4, &group(0, 5, &cell))));
    f.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    Plugin::from_bytes(f).unwrap()
}

#[test]
fn indexes_cells_grid_land_and_overrides() {
    let mut lo = LoadOrder::new();
    lo.add("Base.esm", base()).unwrap();
    let idx = CellIndex::build(&lo).unwrap();
    let ids = |c: u32| {
        idx.refs(GlobalFormId(c))
            .iter()
            .map(|r| r.0 .0)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(0x10), vec![0x11, 0x12]);
    assert_eq!(ids(0x21), vec![0x22]);
    assert_eq!(
        idx.exterior(GlobalFormId(0x20), 3, -2),
        Some(GlobalFormId(0x21))
    );
    assert!(idx.exterior(GlobalFormId(0x20), 0, 0).is_none());
    assert!(idx.land(GlobalFormId(0x21)).is_some());
    assert_eq!(idx.interiors(), &[GlobalFormId(0x10)]);

    lo.add("Mod.esp", moving_mod()).unwrap();
    let idx = CellIndex::build(&lo).unwrap();
    let ids = |c: u32| {
        idx.refs(GlobalFormId(c))
            .iter()
            .map(|r| r.0 .0)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(0x10), vec![0x11], "moved reference leaves its old cell");
    assert_eq!(ids(0x21), vec![0x12, 0x22]);
    assert_eq!(idx.reference_count(), 3);
}

/// A door reference at `position` leading to door `to`, arriving at
/// (1, 2, 3).
fn door(id: u32, position: [f32; 3], to: u32) -> Vec<u8> {
    let mut data = Vec::new();
    for v in position.into_iter().chain([0.0; 3]) {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut xtel = to.to_le_bytes().to_vec();
    for v in [1.0f32, 2.0, 3.0, 0.0, 0.0, 0.0] {
        xtel.extend_from_slice(&v.to_le_bytes());
    }
    xtel.extend_from_slice(&0u32.to_le_bytes());
    let mut body = sub(b"NAME", &0x100u32.to_le_bytes());
    body.extend(sub(b"XTEL", &xtel));
    body.extend(sub(b"DATA", &data));
    record(b"REFR", id, &body)
}

/// Doors.esp: door 0x30 in the interior 0x10 and door 0x31 in the
/// exterior cell 0x21 lead to each other; door 0x32 in the exterior
/// leads to a reference that does not exist.
fn doors_mod() -> Plugin {
    let mut f = header(&["Base.esm"]);
    let mut interior = record(b"CELL", 0x10, &sub(b"DATA", &[1]));
    interior.extend(group(
        0x10,
        6,
        &group(0x10, 8, &door(0x30, [10.0, 0.0, 0.0], 0x31)),
    ));
    f.extend(group(
        u32::from_le_bytes(*b"CELL"),
        0,
        &group(0, 2, &group(0, 3, &interior)),
    ));
    let mut kids = door(0x31, [5000.0, 0.0, 0.0], 0x30);
    kids.extend(door(0x32, [5100.0, 0.0, 0.0], 0x99));
    let mut cell = record(b"CELL", 0x21, &sub(b"DATA", &[2]));
    cell.extend(group(0x21, 6, &group(0x21, 8, &kids)));
    let mut world = record(b"WRLD", 0x20, &[]);
    world.extend(group(0x20, 1, &group(0, 4, &group(0, 5, &cell))));
    f.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    Plugin::from_bytes(f).unwrap()
}

#[test]
fn doors_lead_between_spaces() {
    let mut lo = LoadOrder::new();
    lo.add("Base.esm", base()).unwrap();
    lo.add("Doors.esp", doors_mod()).unwrap();
    let idx = CellIndex::build(&lo).unwrap();
    let (world, interior) = (
        Space::World(GlobalFormId(0x20)),
        Space::Interior(GlobalFormId(0x10)),
    );
    assert_eq!(idx.space_of(GlobalFormId(0x21)), Some(world));
    assert_eq!(idx.space_of(GlobalFormId(0x10)), Some(interior));
    assert_eq!(idx.space_of(GlobalFormId(0x77)), None);
    assert_eq!(idx.cell_of(GlobalFormId(0x30)), Some(GlobalFormId(0x10)));
    assert_eq!(idx.door_count(), 3);

    // Outside, both doors are listed; only one leads somewhere.
    assert_eq!(idx.doors(world).len(), 2);
    let near: Vec<_> = idx
        .destinations_near(world, [5050.0, 0.0, 0.0], 100.0)
        .collect();
    assert_eq!(near.len(), 1);
    assert_eq!(near[0].door.reference, GlobalFormId(0x31));
    assert_eq!(
        (near[0].cell, near[0].space),
        (GlobalFormId(0x10), interior)
    );
    assert_eq!(near[0].door.teleport.position, [1.0, 2.0, 3.0]);
    // Too far from any door: nothing to prepare.
    assert_eq!(
        idx.destinations_near(world, [0.0, 0.0, 0.0], 100.0).count(),
        0
    );
    // From inside, the door leads back out to the exterior cell.
    let out: Vec<_> = idx
        .destinations_near(interior, [0.0, 0.0, 0.0], 100.0)
        .collect();
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].cell, out[0].space), (GlobalFormId(0x21), world));
}

#[test]
fn collects_the_lights_that_are_on() {
    // Lights.esp: a light record (radius 300, colour 255/128/0, fade 2),
    // one that is off by default and one without reach, each placed once
    // in the interior 0x10; the good one also placed disabled.
    let light = |id: u32, radius: u32, flags: u32| {
        let mut data = vec![0; 4];
        data.extend_from_slice(&radius.to_le_bytes());
        data.extend_from_slice(&[255, 128, 0, 0]);
        data.extend_from_slice(&flags.to_le_bytes());
        data.extend_from_slice(&[0; 16]);
        let mut body = sub(b"DATA", &data);
        body.extend(sub(b"FNAM", &2.0f32.to_le_bytes()));
        record(b"LIGH", id, &body)
    };
    let placed = |id: u32, base: u32, x: f32, flags: u32| {
        let mut data = x.to_le_bytes().to_vec();
        data.extend_from_slice(&[0; 20]);
        let mut body = sub(b"NAME", &base.to_le_bytes());
        body.extend(sub(b"DATA", &data));
        let mut v = b"REFR".to_vec();
        v.extend_from_slice(&(body.len() as u32).to_le_bytes());
        v.extend_from_slice(&flags.to_le_bytes());
        v.extend_from_slice(&id.to_le_bytes());
        v.extend_from_slice(&[0; 8]);
        v.extend(body);
        v
    };
    let mut f = header(&["Base.esm"]);
    let mut lights = light(0x50, 300, 0);
    lights.extend(light(0x51, 300, fnv_records::light_flags::OFF_BY_DEFAULT));
    lights.extend(light(0x52, 0, 0));
    f.extend(group(u32::from_le_bytes(*b"LIGH"), 0, &lights));
    let mut kids = placed(0x60, 0x50, 7.0, 0);
    kids.extend(placed(0x61, 0x51, 8.0, 0));
    kids.extend(placed(0x62, 0x52, 9.0, 0));
    kids.extend(placed(0x63, 0x50, 10.0, fnv_esm::flags::INITIALLY_DISABLED));
    let mut interior = record(b"CELL", 0x10, &sub(b"DATA", &[1]));
    interior.extend(group(0x10, 6, &group(0x10, 9, &kids)));
    f.extend(group(
        u32::from_le_bytes(*b"CELL"),
        0,
        &group(0, 2, &group(0, 3, &interior)),
    ));
    let mut lo = LoadOrder::new();
    lo.add("Base.esm", base()).unwrap();
    lo.add("Lights.esp", Plugin::from_bytes(f).unwrap())
        .unwrap();
    let idx = CellIndex::build(&lo).unwrap();
    let found = scene::cell_lights(&lo, &idx, GlobalFormId(0x10)).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        (found[0].position, found[0].radius),
        ([7.0, 0.0, 0.0], 300.0)
    );
    // Full red is 1 in linear light, doubled by the fade; blue is off.
    assert_eq!((found[0].color[0], found[0].color[2]), (2.0, 0.0));
    // 128 of 255 is about 0.216 in linear light.
    assert!((found[0].color[1] - 2.0 * 0.2158).abs() < 1e-3);
    // A cell without lights, and one that does not exist.
    assert!(scene::cell_lights(&lo, &idx, GlobalFormId(0x21))
        .unwrap()
        .is_empty());
    assert!(scene::cell_lights(&lo, &idx, GlobalFormId(0x99))
        .unwrap()
        .is_empty());
}

#[test]
fn editor_markers_are_recognised_like_the_game_does() {
    use crate::scene::is_marker;
    use fnv_esm::RecordType as T;
    let id = GlobalFormId;
    // XMarker, XMarkerHeading and MapMarker are built-in statics.
    for marker in [0x3B, 0x34, 0x10] {
        assert!(is_marker(id(marker), T::Stat, Some("MarkerX.nif")));
    }
    assert!(!is_marker(id(0x0010_0000), T::Stat, Some("MarkerX.nif")));
    assert!(is_marker(id(0x04), T::Door, Some("Marker_Prison.nif")));
    assert!(!is_marker(id(0x3B), T::Door, Some("door.nif")));
    assert!(is_marker(
        id(0x0050_0000),
        T::Acti,
        Some("editormarker.NIF")
    ));
    assert!(!is_marker(
        id(0x0050_0000),
        T::Acti,
        Some("clutter\\lever.nif")
    ));
    assert!(is_marker(id(0x0050_0000), T::Ligh, None));
    assert!(is_marker(id(0x0050_0000), T::Ligh, Some(" ")));
    assert!(!is_marker(
        id(0x0050_0000),
        T::Ligh,
        Some("lights\\lamp.nif")
    ));
    assert!(is_marker(id(0x0050_0000), T::Idlm, Some("idle.nif")));
    assert!(!is_marker(id(0x3B), T::Misc, Some("MarkerX.nif")));
}

/// A door mesh built in memory: a still "Frame" triangle and a "Leaf"
/// node (one unit along X) holding a triangle, with an "Open" clip that
/// turns the leaf a quarter about Z over two seconds.
fn door_mesh() -> fnv_nif::Nif {
    use fnv_nif::anim::{ControlledBlock, ControllerSequence, Curve, Key, KeyKind, Keyframes};
    use fnv_nif::anim::{RotationKeys, TransformInterpolator};
    use fnv_nif::*;
    let tri = Block::GeometryData(GeometryData {
        vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        triangles: vec![[0, 1, 2]],
        ..Default::default()
    });
    let av = |name: u32, translation: [f32; 3]| AvObject {
        net: ObjectNet {
            name: Some(name),
            ..Default::default()
        },
        transform: Transform {
            translation,
            ..Default::default()
        },
        ..Default::default()
    };
    let shape = |name| {
        Block::Geometry(Geometry {
            strips: false,
            av: av(name, [0.0; 3]),
            data: Some(3),
            skin: None,
        })
    };
    let node = |name, translation, children| {
        Block::Node(Node {
            kind: "NiNode".into(),
            av: av(name, translation),
            children,
            effects: Vec::new(),
            extra: Vec::new(),
        })
    };
    let z = |end: f32| Curve {
        kind: KeyKind::Linear,
        keys: vec![
            Key {
                time: 0.0,
                value: 0.0,
                in_tangent: 0.0,
                out_tangent: 0.0,
                tbc: [0.0; 3],
            },
            Key {
                time: 2.0,
                value: end,
                in_tangent: 0.0,
                out_tangent: 0.0,
                tbc: [0.0; 3],
            },
        ],
    };
    let keys = Keyframes {
        rotation: RotationKeys::Xyz(Box::new([z(0.0), z(0.0), z(std::f32::consts::FRAC_PI_2)])),
        translation: Curve::default(),
        scale: Curve::default(),
    };
    Nif {
        header: Header {
            version: VERSION_20_2_0_7,
            user_version: 11,
            bs_version: 34,
            author: String::new(),
            process_script: String::new(),
            export_script: String::new(),
            block_types: Vec::new(),
            strings: ["Root", "Frame", "Leaf", "Open"].map(String::from).to_vec(),
        },
        blocks: vec![
            node(0, [0.0; 3], vec![1, 2]),
            shape(1),
            node(2, [1.0, 0.0, 0.0], vec![4]),
            tri,
            shape(2),
            Block::ControllerSequence(ControllerSequence {
                name: Some(3),
                blocks: vec![ControlledBlock {
                    interpolator: Some(6),
                    controller: None,
                    priority: 0,
                    node_name: Some(2),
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
                stop: 2.0,
                manager: None,
                accum_root: None,
                notes: Vec::new(),
            }),
            Block::TransformInterpolator(TransformInterpolator {
                translation: None,
                rotation: None,
                scale: None,
                data: Some(7),
            }),
            Block::Keyframes(keys),
        ],
        roots: vec![0],
    }
}

#[test]
fn animated_meshes_pose_their_moving_parts() {
    use crate::animated::AnimatedMesh;
    let mesh = AnimatedMesh::new(door_mesh()).expect("the clip moves geometry");
    assert_eq!((mesh.still.len(), mesh.parts.len()), (1, 1));
    assert!(mesh.has_clip("open") && !mesh.has_clip("Close"));
    assert_eq!(mesh.clip_length("Open"), Some(2.0));
    let corner = |pose: &[fnv_nif::Xf]| pose[0].point([1.0, 0.0, 0.0]);
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
    // At rest the leaf's corner is one unit further along X; fully open it
    // has turned a quarter about the hinge at (1, 0, 0).
    assert!(close(corner(&mesh.pose(None, 0.0)), [2.0, 0.0, 0.0]));
    assert!(close(
        corner(&mesh.pose(Some("Open"), 0.0)),
        [2.0, 0.0, 0.0]
    ));
    assert!(close(
        corner(&mesh.pose(Some("Open"), 2.0)),
        [1.0, 1.0, 0.0]
    ));
    // Held at the end, and an unknown clip is rest.
    assert!(close(
        corner(&mesh.pose(Some("open"), 9.0)),
        [1.0, 1.0, 0.0]
    ));
    assert!(close(
        corner(&mesh.pose(Some("Spin"), 1.0)),
        [2.0, 0.0, 0.0]
    ));

    // In the world: a placement turned a quarter (engine convention: +X
    // goes to -Y) and moved, after the open pose.
    let at = transform::Placement::new(
        [100.0, 0.0, 0.0],
        [0.0, 0.0, std::f32::consts::FRAC_PI_2],
        2.0,
        false,
    );
    let open = &mesh.pose(Some("Open"), 2.0)[0];
    let placed = at.then(open);
    assert!(close(
        placed.point([1.0, 0.0, 0.0]),
        at.point(open.point([1.0, 0.0, 0.0]))
    ));
    assert!((placed.scale - 2.0).abs() < 1e-6);
}

#[test]
fn doors_line_up_the_far_side_with_the_near_side() {
    use crate::portal::Link;
    use std::f32::consts::FRAC_PI_2;
    let door = |reference: u32, position: [f32; 3], to: u32, at: [f32; 3], heading: f32| Door {
        reference: GlobalFormId(reference),
        cell: GlobalFormId(0),
        position,
        teleport: fnv_records::Teleport {
            door: GlobalFormId(to),
            position: at,
            rotation: [0.0, 0.0, heading],
            no_alarm: false,
        },
    };
    // Outside: a wall at x = 100, the door's origin at a hinge 30 to the
    // side; arriving outside at (50, 0) facing away (west, heading -90°).
    // Inside: the door's plane at y = 500, origin at a hinge 30 to the
    // other side; arriving at (0, 560) facing into the room (north).
    let outer = door(1, [100.0, 30.0, 0.0], 2, [0.0, 560.0, 20.0], 0.0);
    let inner = door(2, [-30.0, 500.0, 20.0], 1, [50.0, 0.0, 0.0], -FRAC_PI_2);
    let to = Space::Interior(GlobalFormId(9));
    let link = Link::between(&outer, &inner, to);
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
    // The middle of the outer doorway is the middle of the inner one.
    assert!(
        close(link.point([100.0, 0.0, 0.0]), [0.0, 500.0, 20.0]),
        "{:?}",
        link.point([100.0, 0.0, 0.0])
    );
    // Ten units further in, and ten to the walker's left (north outside,
    // west inside).
    assert!(close(link.point([110.0, 0.0, 0.0]), [0.0, 510.0, 20.0]));
    assert!(close(link.point([100.0, 10.0, 0.0]), [-10.0, 500.0, 20.0]));
    // The other door's link is the way back, and the matrix agrees.
    let back = Link::between(&inner, &outer, Space::World(GlobalFormId(8)));
    for p in [[100.0, 0.0, 0.0], [130.0, -40.0, 7.0]] {
        assert!(close(back.point(link.point(p)), p));
        assert!(close(link.inverse().point(link.point(p)), p));
        let m = link.to_cols_array();
        let by_matrix: [f32; 3] =
            std::array::from_fn(|i| m[i] * p[0] + m[4 + i] * p[1] + m[8 + i] * p[2] + m[12 + i]);
        assert!(close(by_matrix, link.point(p)));
    }
}

fn acbs(flags: u32, template_flags: u16) -> Vec<u8> {
    let mut d = flags.to_le_bytes().to_vec();
    d.extend_from_slice(&[0; 18]);
    d.extend_from_slice(&template_flags.to_le_bytes());
    sub(b"ACBS", &d)
}

fn cnto(item: u32) -> Vec<u8> {
    let mut d = item.to_le_bytes().to_vec();
    d.extend_from_slice(&1i32.to_le_bytes());
    sub(b"CNTO", &d)
}

fn armo(id: u32, slots: u32, male: &str, female: &str) -> Vec<u8> {
    let mut bmdt = slots.to_le_bytes().to_vec();
    bmdt.extend_from_slice(&[0; 4]);
    let mut body = sub(b"BMDT", &bmdt);
    body.extend(sub(b"MODL", format!("{male}\0").as_bytes()));
    body.extend(sub(b"MOD3", format!("{female}\0").as_bytes()));
    record(b"ARMO", id, &body)
}

/// A race 0x400 (men: head, upper body, both hands; women: head and
/// upper body), hair 0x410, armours 0x420 (upper body) and 0x421 (head
/// and hair), and characters: 0x500 a man in 0x420; 0x501 a woman taking
/// her traits and inventory from 0x500; 0x502 a woman in 0x421 whose
/// template is herself (a loop).
fn people() -> Plugin {
    let mut f = header(&[]);
    let mut race = sub(b"EDID", b"Human\0");
    race.extend(sub(b"NAM0", &[]));
    for (sex, head) in [(b"MNAM", "Head.nif"), (b"FNAM", "FemaleHead.nif")] {
        race.extend(sub(sex, &[]));
        race.extend(sub(b"INDX", &0u32.to_le_bytes()));
        race.extend(sub(b"MODL", format!("{head}\0").as_bytes()));
    }
    race.extend(sub(b"NAM1", &[]));
    race.extend(sub(b"MNAM", &[]));
    for (i, part) in ["Body.nif", "LeftHand.nif", "RightHand.nif"]
        .iter()
        .enumerate()
    {
        race.extend(sub(b"INDX", &(i as u32).to_le_bytes()));
        race.extend(sub(b"MODL", format!("{part}\0").as_bytes()));
    }
    race.extend(sub(b"FNAM", &[]));
    race.extend(sub(b"INDX", &0u32.to_le_bytes()));
    race.extend(sub(b"MODL", b"FemaleBody.nif\0"));
    let mut records = record(b"RACE", 0x400, &race);
    records.extend(record(b"HAIR", 0x410, &sub(b"MODL", b"Hair\\Short.nif\0")));
    records.extend(armo(
        0x420,
        1 << 2,
        "Armor\\Vest.nif",
        "Armor\\FemaleVest.nif",
    ));
    records.extend(armo(
        0x421,
        0b11,
        "Armor\\Helmet.nif",
        "Armor\\FemaleHelmet.nif",
    ));

    let mut man = acbs(0, 0);
    man.extend(sub(b"MODL", b"Characters\\_Male\\Skeleton.nif\0"));
    man.extend(sub(b"RNAM", &0x400u32.to_le_bytes()));
    man.extend(sub(b"HNAM", &0x410u32.to_le_bytes()));
    man.extend(sub(b"HCLR", &[10, 20, 30, 0]));
    man.extend(sub(b"NAM6", &1.25f32.to_le_bytes()));
    man.extend(cnto(0x420));
    records.extend(record(b"NPC_", 0x500, &man));

    let mut copy = acbs(1, 1 | 1 << 8);
    copy.extend(sub(b"TPLT", &0x500u32.to_le_bytes()));
    copy.extend(sub(b"RNAM", &0x400u32.to_le_bytes()));
    records.extend(record(b"NPC_", 0x501, &copy));

    let mut woman = acbs(1, 1);
    woman.extend(sub(b"TPLT", &0x502u32.to_le_bytes()));
    woman.extend(sub(b"RNAM", &0x400u32.to_le_bytes()));
    woman.extend(sub(b"HNAM", &0x410u32.to_le_bytes()));
    // Worn twice: the second is skipped, its slots are taken.
    woman.extend(cnto(0x421));
    woman.extend(cnto(0x421));
    records.extend(record(b"NPC_", 0x502, &woman));
    // 0x503 takes its skeleton from a levelled list 0x600 whose first
    // entry is 0x500.
    let mut lvlo = 1i16.to_le_bytes().to_vec();
    lvlo.extend_from_slice(&[0; 2]);
    lvlo.extend_from_slice(&0x500u32.to_le_bytes());
    lvlo.extend_from_slice(&1i16.to_le_bytes());
    lvlo.extend_from_slice(&[0; 2]);
    records.extend(record(b"LVLN", 0x600, &sub(b"LVLO", &lvlo)));
    let mut listed = acbs(0, 1 << 6);
    listed.extend(sub(b"TPLT", &0x600u32.to_le_bytes()));
    listed.extend(sub(b"MODL", b"marker_creature.nif\0"));
    records.extend(record(b"NPC_", 0x503, &listed));
    f.extend(group(0, 0, &records));
    Plugin::from_bytes(f).unwrap()
}

#[test]
fn characters_are_drawn_from_race_hair_and_worn_armour() {
    use crate::actor::{appearance, DEFAULT_SKELETON};
    let mut lo = LoadOrder::new();
    lo.add("People.esm", people()).unwrap();
    let look = |id| appearance(&lo, GlobalFormId(id)).unwrap().unwrap();

    let man = look(0x500);
    assert!(!man.female);
    assert_eq!(man.skeleton, "meshes\\Characters\\_Male\\Skeleton.nif");
    // The vest covers the upper body: the race's is not drawn.
    let paths = |parts: &[crate::actor::Part]| {
        parts
            .iter()
            .map(|p| (p.path.clone(), p.on_head))
            .collect::<Vec<_>>()
    };
    let part = |p: &str, on_head| (p.to_string(), on_head);
    assert_eq!(
        paths(&man.parts),
        [
            part("meshes\\LeftHand.nif", false),
            part("meshes\\RightHand.nif", false),
            part("meshes\\Head.nif", true),
            part("meshes\\Hair\\Short.nif", true),
            part("meshes\\Armor\\Vest.nif", false),
        ]
    );
    assert!(!man.hat());
    assert_eq!(man.hair_color, [10, 20, 30]);
    assert_eq!(man.height, 1.25);
    assert_eq!(man.covered, crate::actor::slot::UPPER_BODY);

    // Traits and inventory from the man; her own flag says woman, but
    // sex is a trait. No skeleton of her own: the default.
    let copy = look(0x501);
    assert_eq!(copy.parts, man.parts);
    assert!(!copy.female);
    assert_eq!(copy.skeleton, DEFAULT_SKELETON);

    // The helmet hides head and hair; a woman's body and the women's
    // armour model; her template loop ends.
    let woman = look(0x502);
    assert!(woman.female);
    assert_eq!(
        paths(&woman.parts),
        [
            part("meshes\\FemaleBody.nif", false),
            part("meshes\\Armor\\FemaleHelmet.nif", true)
        ]
    );

    assert_eq!(look(0x503).skeleton, man.skeleton);

    // Not a character.
    assert!(appearance(&lo, GlobalFormId(0x400)).unwrap().is_none());
    assert!(appearance(&lo, GlobalFormId(0x999)).unwrap().is_none());
}

#[test]
fn head_parts_land_in_the_models_axes_at_the_head_bone() {
    use crate::actor::head_frame;
    use fnv_nif::Xf;
    // A head bone turned a quarter about Y (as people's are), standing
    // 100 units up.
    let bone = Xf {
        m: [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        t: [0.0, 0.0, 100.0],
    };
    let at = |xf: Xf, v| xf.point(v);
    // Exported under the bone: the root undoes the bone's rotation, and
    // the flattened geometry is already in the model's axes.
    let undo = Xf {
        m: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        t: [0.0; 3],
    };
    assert_eq!(
        at(head_frame(&bone, &bone, &undo), [1.0, 2.0, 3.0]),
        [1.0, 2.0, 103.0]
    );
    // In the model's axes with a plain root.
    assert_eq!(
        at(head_frame(&bone, &bone, &Xf::IDENTITY), [1.0, 2.0, 3.0]),
        [1.0, 2.0, 103.0]
    );
    // A root turned half about Z whose shapes turn back: the root's turn
    // still applies to the flattened geometry.
    let half = Xf {
        m: [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]],
        t: [0.0; 3],
    };
    assert_eq!(
        at(head_frame(&bone, &bone, &half), [1.0, 2.0, 3.0]),
        [-1.0, -2.0, 103.0]
    );
}

#[test]
fn bone_transforms_round_trip_through_physics_poses() {
    use crate::actor::{from_physics, to_physics};
    // A turn about an oblique axis, scaled by 1.5, moved.
    let (s, c) = (0.7f32.sin(), 0.7f32.cos());
    let about_z = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
    let about_x = [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]];
    let r = fnv_nif::Xf {
        m: about_z,
        t: [0.0; 3],
    }
    .then(&fnv_nif::Xf {
        m: about_x,
        t: [0.0; 3],
    });
    let xf = fnv_nif::Xf {
        m: r.m.map(|row| row.map(|v| v * 1.5)),
        t: [1.0, 2.0, 3.0],
    };
    let pose = to_physics(&xf);
    let v = [0.3, -0.4, 0.5];
    let by_pose = fnv_physics::sim::rotate(pose.rotation, v);
    let by_matrix = r.point(v);
    for i in 0..3 {
        assert!(
            (by_pose[i] - by_matrix[i]).abs() < 1e-5,
            "{by_pose:?} {by_matrix:?}"
        );
    }
    let back = from_physics(&pose, 1.5);
    for (a, b) in back.m.iter().flatten().zip(xf.m.iter().flatten()) {
        assert!((a - b).abs() < 1e-5);
    }
    assert_eq!(back.t, xf.t);
}
