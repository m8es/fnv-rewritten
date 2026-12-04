use super::*;

fn sized(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u32).to_le_bytes().to_vec();
    v.extend_from_slice(s.as_bytes());
    v
}

/// A file with one NiNode named "Root" and one unknown block.
fn tiny() -> Vec<u8> {
    let mut f = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    f.extend_from_slice(&VERSION_20_2_0_7.to_le_bytes());
    f.push(1);
    f.extend_from_slice(&11u32.to_le_bytes());
    f.extend_from_slice(&2u32.to_le_bytes()); // blocks
    f.extend_from_slice(&34u32.to_le_bytes());
    for s in ["me\0", "\0", "\0"] {
        f.push(s.len() as u8);
        f.extend_from_slice(s.as_bytes());
    }
    f.extend_from_slice(&2u16.to_le_bytes());
    f.extend(sized("NiNode"));
    f.extend(sized("SomethingNew"));
    f.extend_from_slice(&0u16.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());

    let mut node = Vec::new();
    node.extend_from_slice(&0i32.to_le_bytes()); // name = string 0
    node.extend_from_slice(&0u32.to_le_bytes()); // extra data
    node.extend_from_slice(&(-1i32).to_le_bytes()); // controller
    node.extend_from_slice(&14u32.to_le_bytes()); // flags
    for v in [
        1.0f32, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0,
    ] {
        node.extend_from_slice(&v.to_le_bytes());
    }
    node.extend_from_slice(&0u32.to_le_bytes()); // properties
    node.extend_from_slice(&(-1i32).to_le_bytes()); // collision
    node.extend_from_slice(&1u32.to_le_bytes()); // children
    node.extend_from_slice(&1i32.to_le_bytes());
    node.extend_from_slice(&0u32.to_le_bytes()); // effects
    let other = vec![9u8; 5];

    f.extend_from_slice(&(node.len() as u32).to_le_bytes());
    f.extend_from_slice(&(other.len() as u32).to_le_bytes());
    f.extend_from_slice(&1u32.to_le_bytes()); // strings
    f.extend_from_slice(&4u32.to_le_bytes());
    f.extend(sized("Root"));
    f.extend_from_slice(&0u32.to_le_bytes()); // groups
    f.extend(node);
    f.extend(other);
    f.extend_from_slice(&1u32.to_le_bytes());
    f.extend_from_slice(&0i32.to_le_bytes());
    f
}

#[test]
fn parses_header_nodes_and_keeps_unknown_blocks() {
    let nif = Nif::parse(&tiny()).unwrap();
    assert_eq!(nif.header.bs_version, 34);
    assert_eq!(nif.header.author, "me");
    assert_eq!(nif.roots, vec![0]);
    let Block::Node(n) = &nif.blocks[0] else {
        panic!()
    };
    assert_eq!(nif.string(n.av.net.name), Some("Root"));
    assert_eq!(n.av.transform.translation, [1.0, 2.0, 3.0]);
    assert_eq!(n.av.transform.scale, 2.0);
    assert_eq!(n.children, vec![1]);
    assert!(
        matches!(&nif.blocks[1], Block::Raw { kind, bytes } if kind == "SomethingNew" && bytes.len() == 5)
    );
}

#[test]
fn detects_size_mismatch_and_bad_files() {
    let mut f = tiny();
    // The size table follows the last type name and the two type indices.
    // Shrink the node's declared size by 4: decoding must run out of bytes.
    let pos = f.windows(12).position(|w| w == b"SomethingNew").unwrap() + 12 + 4;
    let size = u32::from_le_bytes(f[pos..pos + 4].try_into().unwrap());
    f[pos..pos + 4].copy_from_slice(&(size - 4).to_le_bytes());
    assert!(Nif::parse(&f).is_err());
    assert_eq!(Nif::parse(b"hello world\n").unwrap_err(), Error::NotNif);
}

#[test]
fn strips_become_triangles_with_consistent_winding() {
    let t: Vec<_> = strip_to_triangles(&[0, 1, 2, 3, 3, 4]).collect();
    assert_eq!(t, vec![[0, 1, 2], [1, 3, 2]]); // degenerate ones dropped
}

#[test]
fn corrupted_meshes_never_panic() {
    fnv_testkit::fuzz(0xBEEF, 30_000, &[tiny()], |d| {
        if let Ok(nif) = Nif::parse(&d) {
            let _ = crate::flatten(&nif);
        }
    });
}

#[test]
fn editor_markers_are_recognised_by_name() {
    let mut nif = Nif::parse(&tiny()).unwrap();
    assert!(!crate::mesh::editor_only(&nif, Some(0)));
    for (name, hidden) in [
        ("EditorMarker", true),
        ("editormarker01", true),
        ("EditorMarke", false),
        ("MyEditorMarker", false),
    ] {
        nif.header.strings[0] = name.into();
        assert_eq!(crate::mesh::editor_only(&nif, Some(0)), hidden, "{name}");
    }
    assert!(!crate::mesh::editor_only(&nif, None));
}

#[test]
fn alpha_flags_give_blend_factors() {
    // The usual 0x12ED: blend with source alpha / inverse source alpha, and test.
    let normal = Alpha {
        flags: 0x12ED,
        threshold: 0,
    };
    assert!(normal.blend() && normal.test());
    assert_eq!(
        (normal.src(), normal.dst()),
        (BlendFactor::SrcAlpha, BlendFactor::InvSrcAlpha)
    );
    // Additive glow (light beams): source alpha / one.
    let glow = Alpha {
        flags: 0x100D,
        threshold: 0,
    };
    assert_eq!(
        (glow.src(), glow.dst()),
        (BlendFactor::SrcAlpha, BlendFactor::One)
    );
    // Undefined factor numbers fall back to One.
    let odd = Alpha {
        flags: 0xF << 1,
        threshold: 0,
    };
    assert_eq!(odd.src(), BlendFactor::One);
}

/// Little-endian bytes of a list of 32-bit values.
fn words(v: &[Word]) -> Vec<u8> {
    v.iter()
        .flat_map(|w| match *w {
            Word::I(i) => i.to_le_bytes(),
            Word::F(f) => f.to_le_bytes(),
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Word {
    I(i32),
    F(f32),
}
use Word::{F, I};

/// A file from blocks and strings, with block 0 as the root.
fn file(blocks: &[(&str, Vec<u8>)], strings: &[&str]) -> Vec<u8> {
    file_of_stream(34, blocks, strings)
}

/// The same, for a given Bethesda stream version.
fn file_of_stream(bs_version: u32, blocks: &[(&str, Vec<u8>)], strings: &[&str]) -> Vec<u8> {
    let mut f = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    f.extend_from_slice(&VERSION_20_2_0_7.to_le_bytes());
    f.push(1);
    f.extend_from_slice(&11u32.to_le_bytes());
    f.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
    f.extend_from_slice(&bs_version.to_le_bytes());
    for s in ["\0", "\0", "\0"] {
        f.push(s.len() as u8);
        f.extend_from_slice(s.as_bytes());
    }
    f.extend_from_slice(&(blocks.len() as u16).to_le_bytes());
    for (kind, _) in blocks {
        f.extend(sized(kind));
    }
    for i in 0..blocks.len() {
        f.extend_from_slice(&(i as u16).to_le_bytes());
    }
    for (_, b) in blocks {
        f.extend_from_slice(&(b.len() as u32).to_le_bytes());
    }
    f.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    f.extend_from_slice(&64u32.to_le_bytes());
    for s in strings {
        f.extend(sized(s));
    }
    f.extend_from_slice(&0u32.to_le_bytes()); // groups
    for (_, b) in blocks {
        f.extend_from_slice(b);
    }
    f.extend_from_slice(&1u32.to_le_bytes());
    f.extend_from_slice(&0i32.to_le_bytes());
    f
}

/// A door-like file: an "Open" clip turning node "Door" about Z from 0
/// to -1.5 radians over one second with quadratic keys (flat tangents),
/// and moving it up 10 units with linear keys; text keys start and end.
fn animated_door() -> Vec<u8> {
    let sequence = words(&[
        I(0), // name: "Open"
        I(1), // controlled blocks
        I(1), // grow by
        I(1), // interpolator
        I(-1),
    ])
    .into_iter()
    .chain([0u8]) // priority
    .chain(words(&[I(1), I(-1), I(2), I(-1), I(-1)])) // node "Door", controller type
    .chain(words(&[
        F(1.0), // weight
        I(3),   // text keys
        I(2),   // clamp
        F(1.0), // frequency
        F(0.0),
        F(1.0),
        I(-1), // manager
        I(-1), // accum root
    ]))
    .chain([0u8, 0]) // no notes
    .collect();
    let unset = F(f32::MAX);
    let interpolator = words(&[
        unset,
        unset,
        unset,
        unset,
        unset,
        unset,
        unset,
        F(2.0), // scale set
        I(2),   // data
    ]);
    let axis = |end: f32| {
        vec![
            I(2),
            I(2), // quadratic
            F(0.0),
            F(0.0),
            F(0.0),
            F(0.0),
            F(1.0),
            F(end),
            F(0.0),
            F(0.0),
        ]
    };
    let mut data = vec![I(1), I(4)];
    data.extend(axis(0.0));
    data.extend(axis(0.0));
    data.extend(axis(-1.5));
    data.extend([
        I(2),
        I(1), // linear translation
        F(0.0),
        F(0.0),
        F(0.0),
        F(0.0),
        F(1.0),
        F(0.0),
        F(0.0),
        F(10.0),
    ]);
    data.push(I(0)); // no scale keys
    let text = words(&[I(-1), I(2), F(0.0), I(3), F(1.0), I(4)]);
    file(
        &[
            ("NiControllerSequence", sequence),
            ("NiTransformInterpolator", interpolator),
            ("NiTransformData", words(&data)),
            ("NiTextKeyExtraData", text),
        ],
        &["Open", "Door", "NiTransformController", "start", "end"],
    )
}

#[test]
fn reads_and_samples_an_animation_clip() {
    let nif = Nif::parse(&animated_door()).unwrap();
    let clips = nif.clips();
    assert_eq!(clips.len(), 1);
    let clip = &clips[0];
    assert_eq!(
        (clip.name, clip.start, clip.stop, clip.cycle),
        ("Open", 0.0, 1.0, 2)
    );
    assert_eq!(clip.tracks.len(), 1);
    let (node, interpolator) = clip.tracks[0];
    assert_eq!(node, "Door");
    let Block::TextKeys(t) = &nif.blocks[3] else {
        panic!()
    };
    let names: Vec<_> = t.keys.iter().map(|(_, s)| nif.string(*s)).collect();
    assert_eq!(names, [Some("start"), Some("end")]);

    let angle = |time: f32| {
        let m = nif.sample(interpolator, time).rotation.unwrap();
        // The node's X axis, turned: (cos a, sin a).
        m[1][0].atan2(m[0][0])
    };
    assert!(angle(0.0).abs() < 1e-6);
    assert!((angle(1.0) + 1.5).abs() < 1e-5);
    // Flat tangents: half way in time is half way in angle, and the curve
    // eases in (a quarter of the way in time is less than a quarter).
    assert!((angle(0.5) + 0.75).abs() < 1e-5);
    assert!(angle(0.25) > -1.5 * 0.25);
    // Past the end it holds.
    assert!((angle(5.0) + 1.5).abs() < 1e-5);

    let pose = nif.sample(interpolator, 0.5);
    assert_eq!(pose.translation, Some([0.0, 0.0, 5.0]));
    assert_eq!(pose.scale, Some(2.0), "the interpolator's own scale");
}

#[test]
fn either_largest_float_marks_an_interpolator_value_unset() {
    // Some meshes mark unset values with the most negative float.
    let low = F(-f32::MAX);
    let b = words(&[low, low, low, low, low, low, low, F(1.0), I(-1)]);
    let nif = Nif::parse(&file(&[("NiTransformInterpolator", b)], &[])).unwrap();
    let Block::TransformInterpolator(i) = &nif.blocks[0] else {
        panic!()
    };
    assert_eq!(
        (i.translation, i.rotation, i.scale),
        (None, None, Some(1.0))
    );
    assert_eq!(nif.sample(i, 0.0).rotation, None);
}

#[test]
fn quaternion_keys_turn_the_short_way() {
    use crate::anim::quat_to_matrix;
    // A quarter turn about Z, stored with the sign flipped: the same
    // rotation; sampling must not go the long way round.
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let m = quat_to_matrix([h, 0.0, 0.0, h]);
    assert!((m[1][0] - 1.0).abs() < 1e-6, "x turns to y");
    // Keys of the wrong length still give a rotation.
    let long = quat_to_matrix([2.0 * h, 0.0, 0.0, 2.0 * h]);
    assert!(long
        .iter()
        .flatten()
        .zip(m.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 1e-6));
    assert_eq!(
        quat_to_matrix([0.0; 4]),
        quat_to_matrix([1.0, 0.0, 0.0, 0.0])
    );
    let mut data = vec![I(2), I(1), F(0.0), F(1.0), F(0.0), F(0.0), F(0.0)];
    data.extend([F(1.0), F(-h), F(0.0), F(0.0), F(-h)]);
    data.extend([I(0), I(0)]);
    let nif = Nif::parse(&file(&[("NiTransformData", words(&data))], &[])).unwrap();
    let Block::Keyframes(k) = &nif.blocks[0] else {
        panic!()
    };
    let m = k.sample(0.5).rotation.unwrap();
    let angle = m[1][0].atan2(m[0][0]);
    assert!(
        (angle - std::f32::consts::FRAC_PI_4).abs() < 1e-5,
        "{angle}"
    );
}

/// A character-like clip "Idle" moving node "Bip01" along X from 0 to
/// 10 over one second with a compressed B-spline of 4 control points.
fn spline_clip() -> Vec<u8> {
    let sequence = words(&[I(0), I(1), I(1), I(1), I(-1)])
        .into_iter()
        .chain([0u8])
        .chain(words(&[I(1), I(-1), I(-1), I(-1), I(-1)]))
        .chain(words(&[
            F(1.0),
            I(-1),
            I(0), // loop
            F(1.0),
            F(0.0),
            F(1.0),
            I(-1),
            I(-1),
        ]))
        .chain([0u8, 0])
        .collect();
    let unset = F(f32::MAX);
    let interpolator = words(&[
        F(0.0),
        F(1.0),
        I(2), // data
        I(3), // basis
        unset,
        unset,
        unset,
        unset,
        unset,
        unset,
        unset,
        F(1.0),
        I(0),      // translation from compact value 0
        I(0xFFFF), // no rotation track
        I(-1),     // no scale track
        F(0.0),
        F(10.0), // translation: offset 0, half range 10
        F(0.0),
        F(0.0),
        F(0.0),
        F(0.0),
    ]);
    let mut data = words(&[I(0), I(12)]);
    for x in [0i16, 10923, 21845, 32767] {
        for v in [x, 0, 0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
    }
    file(
        &[
            ("NiControllerSequence", sequence),
            ("NiBSplineCompTransformInterpolator", interpolator),
            ("NiBSplineData", data),
            ("NiBSplineBasisData", words(&[I(4)])),
        ],
        &["Idle", "Bip01"],
    )
}

#[test]
fn samples_compressed_spline_tracks() {
    let nif = Nif::parse(&spline_clip()).unwrap();
    let clips = nif.clips();
    let (node, track) = clips[0].tracks[0];
    assert_eq!((clips[0].name, node), ("Idle", "Bip01"));
    let x = |t| nif.sample(track, t).translation.unwrap()[0];
    assert!(x(0.0).abs() < 1e-3);
    assert!((x(1.0) - 10.0).abs() < 1e-3);
    // Evenly spaced control points: the middle of the clip is the middle.
    assert!((x(0.5) - 5.0).abs() < 1e-3, "{}", x(0.5));
    // Times outside the clip hold its ends.
    assert!((x(7.0) - 10.0).abs() < 1e-3);
    let pose = nif.sample(track, 0.5);
    assert_eq!((pose.rotation, pose.scale), (None, Some(1.0)));
}

#[test]
fn sequence_notes_follow_the_stream_version() {
    // An empty sequence; its notes: a list (stream 34), one link
    // (stream 25), nothing (stream 21).
    let base: Vec<u8> = words(&[I(0), I(0), I(1), F(1.0), I(-1), I(0), F(1.0), F(0.0)])
        .into_iter()
        .chain(words(&[F(1.0), I(-1), I(-1)]))
        .collect();
    let with = |tail: &[u8]| [base.as_slice(), tail].concat();
    let notes = |stream, bytes: Vec<u8>| {
        let nif = Nif::parse(&file_of_stream(
            stream,
            &[("NiControllerSequence", bytes)],
            &["A"],
        ))
        .unwrap();
        match &nif.blocks[0] {
            Block::ControllerSequence(s) => s.notes.clone(),
            _ => panic!(),
        }
    };
    assert_eq!(notes(34, with(&[1, 0, 7, 0, 0, 0])), vec![7]);
    assert_eq!(notes(25, with(&[5, 0, 0, 0])), vec![5]);
    assert_eq!(
        notes(25, with(&[0xFF, 0xFF, 0xFF, 0xFF])),
        Vec::<u32>::new()
    );
    assert_eq!(notes(21, base.clone()), Vec::<u32>::new());
}

#[test]
fn bad_key_types_are_errors() {
    // Scale keys cannot be XYZ rotations; 9 is no key type at all.
    for kind in [4, 9] {
        let data = words(&[I(0), I(0), I(1), I(kind), F(0.0), F(1.0)]);
        assert!(Nif::parse(&file(&[("NiTransformData", data)], &[])).is_err());
    }
}

#[test]
fn corrupted_animations_never_panic() {
    fnv_testkit::fuzz(0xD00E, 30_000, &[animated_door(), spline_clip()], |d| {
        if let Ok(nif) = Nif::parse(&d) {
            for clip in nif.clips() {
                for (_, i) in &clip.tracks {
                    for t in [-1.0, 0.0, 0.3, 1.0, 9.0] {
                        let _ = nif.sample(*i, t);
                    }
                }
            }
        }
    });
}

#[test]
fn older_meshes_store_node_flags_in_two_bytes() {
    let node = |flags: &[u8]| {
        let mut b = words(&[I(0), I(0), I(-1)]); // name, no extra data, no controller
        b.extend_from_slice(flags);
        b.extend(words(&[
            F(1.0),
            F(2.0),
            F(3.0),
            F(1.0),
            F(0.0),
            F(0.0),
            F(0.0),
            F(1.0),
            F(0.0),
            F(0.0),
            F(0.0),
            F(1.0),
            F(1.0),
            I(0),  // properties
            I(-1), // collision
            I(0),  // children
            I(0),  // effects
        ]));
        b
    };
    let old = file_of_stream(21, &[("NiNode", node(&[1, 0]))], &["Box"]);
    let nif = Nif::parse(&old).unwrap();
    let Block::Node(n) = &nif.blocks[0] else {
        panic!()
    };
    assert!(n.av.hidden());
    assert_eq!(n.av.transform.translation, [1.0, 2.0, 3.0]);
    // The same bytes in a current file are a decoding error.
    assert!(Nif::parse(&file(&[("NiNode", node(&[1, 0]))], &["Box"])).is_err());
}

/// A root with a still "Frame" triangle and a "Door" node (moved 10 along
/// X) holding a "Leaf" triangle 5 along Y in the door's space.
fn door_scene() -> Nif {
    let tri = Block::GeometryData(GeometryData {
        vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        triangles: vec![[0, 1, 2]],
        ..Default::default()
    });
    let named = |name: u32, translation: [f32; 3]| AvObject {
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
    let geometry = |name: u32, translation: [f32; 3]| {
        Block::Geometry(Geometry {
            strips: false,
            av: named(name, translation),
            data: Some(3),
            skin: None,
        })
    };
    let node = |name: u32, translation: [f32; 3], children: Vec<u32>| {
        Block::Node(Node {
            kind: "NiNode".into(),
            av: named(name, translation),
            children,
            effects: Vec::new(),
            extra: Vec::new(),
        })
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
            strings: ["Root", "Frame", "Door", "Leaf"].map(String::from).to_vec(),
        },
        blocks: vec![
            node(0, [100.0, 0.0, 0.0], vec![1, 2]),
            geometry(1, [0.0, 0.0, 0.0]),
            node(2, [10.0, 0.0, 0.0], vec![4]),
            tri,
            geometry(3, [0.0, 5.0, 0.0]),
        ],
        roots: vec![0],
    }
}

#[test]
fn meshes_split_into_still_and_moving_parts() {
    let nif = door_scene();
    // Without moving nodes everything is still, in mesh space.
    let all = crate::flatten(&nif);
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].positions[0], [10.0, 5.0, 0.0]);

    let parts = crate::split(&nif, &["door"]);
    assert_eq!(parts.still.len(), 1);
    assert_eq!(parts.still[0].name, "Frame");
    assert_eq!(parts.moving.len(), 1);
    let door = &parts.moving[0];
    assert_eq!((door.node.as_str(), door.parent), ("Door", None));
    assert_eq!(
        door.batches[0].positions[0],
        [0.0, 5.0, 0.0],
        "in the door's space"
    );

    // At rest the door sits where flattening put it.
    let rest = door.place(&crate::anim::Pose::default());
    assert_eq!(rest.point(door.batches[0].positions[0]), [10.0, 5.0, 0.0]);
    // Turned a quarter about Z, its corner (1, 5) swings to (-5, 1) + 10.
    let pose = crate::anim::Pose {
        rotation: Some([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]),
        ..Default::default()
    };
    assert_eq!(door.place(&pose).point([1.0, 5.0, 0.0]), [5.0, 1.0, 0.0]);
    // The root never moves, even if named.
    assert!(crate::split(&nif, &["Root"]).moving.is_empty());
}

/// A skinned triangle's skinning blocks: a dismember instance with two
/// bones, skin data giving each bone its vertices, and one partition with
/// a vertex map, two weights per vertex and a strip.
fn skinned() -> Vec<u8> {
    let identity = [
        F(1.0),
        F(0.0),
        F(0.0),
        F(0.0),
        F(1.0),
        F(0.0),
        F(0.0),
        F(0.0),
        F(1.0),
    ];
    let mut instance = words(&[I(1), I(2), I(-1), I(2), I(5), I(6), I(1)]);
    instance.extend_from_slice(&1u16.to_le_bytes()); // flags
    instance.extend_from_slice(&32u16.to_le_bytes()); // body part
    let mut data = words(&identity);
    data.extend(words(&[F(0.0), F(0.0), F(0.0), F(1.0), I(2)]));
    data.push(1); // has weights
    for (bone, offset) in [(0u16, 10.0f32), (1, -10.0)] {
        data.extend(words(&identity));
        data.extend(words(&[F(offset), F(0.0), F(0.0), F(1.0)]));
        data.extend(words(&[F(0.0), F(0.0), F(0.0), F(50.0)]));
        data.extend_from_slice(&2u16.to_le_bytes());
        for v in [bone, 2] {
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
        }
    }
    let mut partition = words(&[I(1)]);
    for v in [3u16, 1, 2, 1, 2] {
        // vertices, triangles, bones, strips, weights per vertex
        partition.extend_from_slice(&v.to_le_bytes());
    }
    for b in [0u16, 1] {
        partition.extend_from_slice(&b.to_le_bytes());
    }
    partition.push(1); // vertex map
    for v in [2u16, 0, 1] {
        partition.extend_from_slice(&v.to_le_bytes());
    }
    partition.push(1); // weights
    for w in [1.0f32, 0.0, 0.5, 0.5, 0.25, 0.75] {
        partition.extend_from_slice(&w.to_le_bytes());
    }
    partition.extend_from_slice(&3u16.to_le_bytes()); // strip length
    partition.push(1); // faces
    for v in [0u16, 1, 2] {
        partition.extend_from_slice(&v.to_le_bytes());
    }
    partition.push(1); // bone indices
    partition.extend_from_slice(&[0, 1, 0, 1, 1, 0]);
    file(
        &[
            ("BSDismemberSkinInstance", instance),
            ("NiSkinData", data),
            ("NiSkinPartition", partition),
        ],
        &[],
    )
}

#[test]
fn reads_skinning_blocks() {
    let nif = Nif::parse(&skinned()).unwrap();
    let Block::SkinInstance(i) = &nif.blocks[0] else {
        panic!()
    };
    assert_eq!(
        (i.data, i.partition, i.skeleton_root),
        (Some(1), Some(2), None)
    );
    assert_eq!(i.bones, vec![5, 6]);
    assert_eq!(i.body_parts, vec![(1, 32)]);
    let Block::SkinData(d) = &nif.blocks[1] else {
        panic!()
    };
    assert_eq!(d.bones.len(), 2);
    assert_eq!(d.bones[1].transform.translation, [-10.0, 0.0, 0.0]);
    assert_eq!(d.bones[1].sphere[3], 50.0);
    assert_eq!(d.bones[0].weights, vec![(0, 0.5), (2, 0.5)]);
    let Block::SkinPartition(p) = &nif.blocks[2] else {
        panic!()
    };
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].bones, vec![0, 1]);
    assert_eq!(p[0].vertex_map, vec![2, 0, 1]);
    assert_eq!(p[0].weights_per_vertex, 2);
    assert_eq!(p[0].weights[3], 0.5);
    assert_eq!(p[0].bone_indices, vec![0, 1, 0, 1, 1, 0]);
    assert_eq!(p[0].triangles, vec![[0, 1, 2]]);
}

#[test]
fn corrupted_skins_never_panic() {
    fnv_testkit::fuzz(0x5C1A, 30_000, &[skinned()], |d| {
        let _ = Nif::parse(&d);
    });
}

#[test]
fn skinned_shapes_follow_their_bones() {
    use crate::anim::quat_to_matrix;
    use crate::skin::*;
    let at = |translation: [f32; 3]| Transform {
        translation,
        ..Default::default()
    };
    let node = |name: u32, t: Transform, children: Vec<u32>| {
        Block::Node(Node {
            kind: "NiNode".into(),
            av: AvObject {
                net: ObjectNet {
                    name: Some(name),
                    ..Default::default()
                },
                transform: t,
                ..Default::default()
            },
            children,
            effects: Vec::new(),
            extra: Vec::new(),
        })
    };
    // Bones at x = 10 and x = -10; the skin data maps the skin's space
    // into each bone's space at rest (so the inverse of where it stands).
    let bone = |x: f32, weights: Vec<(u16, f32)>| SkinBone {
        transform: at([-x, 0.0, 0.0]),
        sphere: [0.0; 4],
        weights,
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
            strings: ["Root", "B0", "B1", "Body"].map(String::from).to_vec(),
        },
        blocks: vec![
            node(0, Transform::default(), vec![1, 2, 3]),
            node(1, at([10.0, 0.0, 0.0]), vec![]),
            node(2, at([-10.0, 0.0, 0.0]), vec![]),
            Block::Geometry(Geometry {
                strips: false,
                av: AvObject {
                    net: ObjectNet {
                        name: Some(3),
                        ..Default::default()
                    },
                    // Where the shape's node puts it does not matter to
                    // the skin, which uses its own transform.
                    transform: at([0.0, 0.0, 7.0]),
                    ..Default::default()
                },
                data: Some(4),
                skin: Some(5),
            }),
            Block::GeometryData(GeometryData {
                vertices: vec![[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0], [0.0, 5.0, 0.0]],
                triangles: vec![[0, 1, 2]],
                ..Default::default()
            }),
            Block::SkinInstance(SkinInstance {
                data: Some(6),
                partition: None,
                skeleton_root: Some(0),
                bones: vec![1, 2],
                body_parts: Vec::new(),
            }),
            Block::SkinData(SkinData {
                transform: Transform::default(),
                bones: vec![
                    bone(10.0, vec![(0, 1.0), (2, 0.25)]),
                    bone(-10.0, vec![(1, 1.0), (2, 0.75)]),
                ],
            }),
        ],
        roots: vec![0],
    };
    let batches = crate::flatten(&nif);
    let b = &batches[0];
    let skin = b.skin.as_ref().expect("bound");
    assert_eq!(skin.bones, ["B0", "B1"]);
    assert_eq!(skin.indices[2], [1, 0, 0, 0], "heaviest first");
    assert_eq!(skin.weights[2], [0.75, 0.25, 0.0, 0.0]);
    let rest = node_rest(&nif);
    let bone_world: Vec<Xf> = [1usize, 2].iter().map(|&i| rest[i].unwrap()).collect();
    let pose = |bones: &[Xf], v: usize| -> [f32; 3] {
        let mut out = [0.0; 3];
        for k in 0..4 {
            let w = skin.weights[v][k];
            let p = bones[skin.indices[v][k] as usize]
                .then(&skin.offsets[skin.indices[v][k] as usize])
                .point(b.positions[v]);
            for (o, q) in out.iter_mut().zip(p) {
                *o += w * q;
            }
        }
        out
    };
    // At rest the skin puts every vertex where its data says, in the
    // skin's space: the shape node's own offset (7 up) is not used, as in
    // the game.
    let raw = [[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0], [0.0, 5.0, 0.0]];
    for (v, want) in raw.iter().enumerate() {
        let p = pose(&bone_world, v);
        assert!(
            p.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4),
            "{p:?}"
        );
    }
    // Turning bone 1 a quarter about Z swings vertex 2 (three quarters
    // bone 1, a quarter bone 0) round it; vertex 1 sits on the bone.
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let mut moved = bone_world.clone();
    moved[1] = moved[1].then(&Xf::of(&Transform {
        rotation: quat_to_matrix([h, 0.0, 0.0, h]),
        ..Default::default()
    }));
    let p = pose(&moved, 2);
    assert!(
        (p[0] + 11.25).abs() < 1e-4 && (p[1] - 8.75).abs() < 1e-4,
        "{p:?}"
    );
    let p = pose(&moved, 1);
    assert!((p[0] + 10.0).abs() < 1e-4 && p[1].abs() < 1e-4, "{p:?}");
}

#[test]
fn posing_blends_bones_by_weight() {
    use crate::skin::{posed, SkinBinding};
    let shift = |x: f32| Xf {
        t: [x, 0.0, 0.0],
        ..Xf::IDENTITY
    };
    let batch = Batch {
        positions: vec![[1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [5.0, 0.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        skin: Some(SkinBinding {
            bones: vec!["a".into(), "b".into()],
            // Bone b's offset turns 90° about Z, so its normal and
            // position turn too.
            offsets: vec![
                Xf::IDENTITY,
                Xf {
                    m: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                    t: [0.0; 3],
                },
            ],
            indices: vec![[0, 0, 0, 0], [0, 1, 0, 0], [0, 0, 0, 0]],
            weights: vec![[1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], [0.0; 4]],
        }),
        ..Batch::default()
    };
    let out = posed(&batch, &[shift(10.0), shift(20.0)]).unwrap();
    assert_eq!(out.positions[0], [11.0, 2.0, 3.0]);
    // Half of (11, 2, 3) and half of (-2 + 20, 1, 3).
    assert_eq!(out.positions[1], [14.5, 1.5, 3.0]);
    // No bone moves it.
    assert_eq!(out.positions[2], [5.0, 0.0, 0.0]);
    assert_eq!(out.normals[1], [0.0, 0.0, 1.0]);
    // Wrong bone count, or no binding at all.
    assert!(posed(&batch, &[shift(1.0)]).is_none());
    assert!(posed(&Batch::default(), &[]).is_none());
}

#[test]
fn dismemberment_caps_are_recognised_by_body_part() {
    use crate::skin::SkinInstance;
    let skin = |parts: &[u16]| SkinInstance {
        data: None,
        partition: None,
        skeleton_root: None,
        bones: vec![],
        body_parts: parts.iter().map(|&p| (1, p)).collect(),
    };
    assert!(skin(&[105, 103]).is_cap());
    assert!(skin(&[201]).is_cap());
    assert!(!skin(&[0, 3000]).is_cap());
    assert!(
        !skin(&[7, 105]).is_cap(),
        "a body part with a cap partition is drawn"
    );
    assert!(!skin(&[]).is_cap(), "plain skins are not caps");
}

#[test]
fn skeletons_pose_children_with_their_parents() {
    use crate::skin::{Skeleton, SkinBinding};
    let node = |name: u32, translation: [f32; 3], children: Vec<u32>| {
        Block::Node(Node {
            kind: "NiNode".into(),
            av: AvObject {
                net: ObjectNet {
                    name: Some(name),
                    ..Default::default()
                },
                transform: Transform {
                    translation,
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
            strings: ["Root", "Pelvis", "Hand"].map(String::from).to_vec(),
        },
        blocks: vec![
            // The root's own transform is ignored, as when placed.
            node(0, [100.0, 0.0, 0.0], vec![1]),
            node(1, [0.0, 0.0, 10.0], vec![2]),
            node(2, [5.0, 0.0, 0.0], vec![]),
        ],
        roots: vec![0],
    };
    let skeleton = Skeleton::new(&nif);
    assert_eq!(skeleton.len(), 3);
    assert_eq!(skeleton.bone("HAND").unwrap().t, [5.0, 0.0, 10.0]);
    // Turn the pelvis a quarter about Z: the hand swings round with it.
    let quarter = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let pose = skeleton.pose(&|name| {
        (name == "Pelvis").then_some(crate::anim::Pose {
            rotation: Some(quarter),
            ..Default::default()
        })
    });
    let hand = skeleton.posed_bone("hand", &pose).unwrap();
    assert!((hand.t[0]).abs() < 1e-6 && (hand.t[1] - 5.0).abs() < 1e-6 && hand.t[2] == 10.0);
    let binding = SkinBinding {
        bones: vec!["Hand".into(), "Pelvis".into()],
        offsets: vec![Xf::IDENTITY; 2],
        indices: vec![],
        weights: vec![],
    };
    let bound = skeleton.bind_posed(&binding, &pose).unwrap();
    assert_eq!(bound[0], hand);
    assert_eq!(bound[1].m, quarter);
    // Physics moves the pelvis up 3: the hand comes along.
    let mut moved = pose.clone();
    let pelvis = skeleton.posed_bone("Pelvis", &pose).unwrap();
    let up = Xf {
        t: [pelvis.t[0], pelvis.t[1], pelvis.t[2] + 3.0],
        ..pelvis
    };
    assert!(skeleton.place_bone(&mut moved, "Pelvis", up));
    let hand_now = skeleton.posed_bone("Hand", &moved).unwrap();
    assert!((hand_now.t[2] - 13.0).abs() < 1e-5 && (hand_now.t[1] - 5.0).abs() < 1e-5);
    assert!(!skeleton.place_bone(&mut moved, "Tail", up));
    // A worn item's own bone, under the hand: added while worn.
    let cape = vec![
        (
            "Hand".to_string(),
            Some("Pelvis".to_string()),
            Transform::default(),
        ),
        (
            "Tail".to_string(),
            Some("Hand".to_string()),
            Transform {
                translation: [0.0, 0.0, -4.0],
                ..Default::default()
            },
        ),
        (
            "Orphan".to_string(),
            Some("Nowhere".to_string()),
            Transform::default(),
        ),
    ];
    let worn = skeleton.merged(&cape).unwrap();
    assert_eq!(worn.len(), 4);
    assert_eq!(worn.bone("tail").unwrap().t, [5.0, 0.0, 6.0]);
    assert!(worn.bone("Orphan").is_none());
    let posed = worn.pose(&|n| {
        (n == "Pelvis").then_some(crate::anim::Pose {
            rotation: Some(quarter),
            ..Default::default()
        })
    });
    let tail = worn.posed_bone("Tail", &posed).unwrap();
    assert!((tail.t[1] - 5.0).abs() < 1e-5 && (tail.t[2] - 6.0).abs() < 1e-5);
    // Nothing missing: no new skeleton.
    assert!(skeleton.merged(&cape[..1]).is_none());
    assert_eq!(Skeleton::nodes_of(&nif).len(), 3);
    // A bone the skeleton lacks.
    let missing = SkinBinding {
        bones: vec!["Tail".into()],
        ..binding
    };
    assert!(skeleton.bind_posed(&missing, &pose).is_none());
    assert!(skeleton.bind(&missing).is_none());
}

#[test]
fn root_strings_are_found_by_exact_name() {
    // A root node (stream 34: four flag bytes) with extra data blocks 1, 2.
    let mut root = words(&[I(0), I(2), I(1), I(2), I(-1)]);
    root.extend_from_slice(&[0, 0, 0, 0]);
    root.extend(words(&[
        F(0.0),
        F(0.0),
        F(0.0),
        F(1.0),
        F(0.0),
        F(0.0),
        F(0.0),
        F(1.0),
        F(0.0),
        F(0.0),
        F(0.0),
        F(1.0),
        F(1.0),
        I(0),
        I(-1),
        I(0),
        I(0),
    ]));
    let nif = Nif::parse(&file(
        &[
            ("NiNode", root),
            ("NiStringExtraData", words(&[I(1), I(2)])),
            ("NiStringExtraData", words(&[I(3), I(4)])),
        ],
        &[
            "Scene Root",
            "HDT Skinned Mesh Physics Object",
            "nvse\\plugins\\cape.xml",
            "Prn",
            "Bip01 Head",
        ],
    ))
    .unwrap();
    assert_eq!(
        nif.root_string("HDT Skinned Mesh Physics Object"),
        Some("nvse\\plugins\\cape.xml")
    );
    assert_eq!(nif.root_string("Prn"), Some("Bip01 Head"));
    assert_eq!(nif.root_string("hdt skinned mesh physics object"), None);
}
