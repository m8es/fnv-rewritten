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
