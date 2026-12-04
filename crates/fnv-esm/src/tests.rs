//! Tests against small synthetic plugins built in memory.

use super::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

fn record(sig: &[u8; 4], flags: u32, form_id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&form_id.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes()); // vc_info
    v.extend_from_slice(&15u16.to_le_bytes()); // form_version
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(body);
    v
}

fn group(label: [u8; 4], group_type: i32, children: &[u8]) -> Vec<u8> {
    let mut v = b"GRUP".to_vec();
    v.extend_from_slice(&((children.len() + GROUP_HEADER_LEN) as u32).to_le_bytes());
    v.extend_from_slice(&label);
    v.extend_from_slice(&group_type.to_le_bytes());
    v.extend_from_slice(&[0u8; 8]);
    v.extend_from_slice(children);
    v
}

fn header_record() -> Vec<u8> {
    let mut hedr = 1.34f32.to_le_bytes().to_vec();
    hedr.extend_from_slice(&3i32.to_le_bytes());
    hedr.extend_from_slice(&0x800u32.to_le_bytes());
    let mut body = sub(b"HEDR", &hedr);
    body.extend(sub(b"CNAM", b"tester\0"));
    body.extend(sub(b"MAST", b"FalloutNV.esm\0"));
    body.extend(sub(b"DATA", &0u64.to_le_bytes()));
    record(b"TES4", 0, 0, &body)
}

/// zlib stream (made with Python's zlib, level 9) of an `EDID "TestNPC"`
/// subrecord followed by a 41-byte `FULL` subrecord.
const COMPRESSED: [u8; 35] = [
    0x78, 0xDA, 0x73, 0x75, 0xF1, 0x74, 0xE1, 0x60, 0x08, 0x49, 0x2D, 0x2E, 0xF1, 0x0B, 0x70, 0x66,
    0x70, 0x0B, 0xF5, 0xF1, 0xD1, 0x64, 0x70, 0x4C, 0x4A, 0x26, 0x06, 0x55, 0x30, 0x00, 0x00, 0x26,
    0xCE, 0x12, 0xC2,
];

pub(crate) fn sample_plugin_bytes() -> Vec<u8> {
    sample_plugin()
}

pub(crate) fn compressed_sample() -> Vec<u8> {
    COMPRESSED.to_vec()
}

fn sample_plugin() -> Vec<u8> {
    let mut file = header_record();

    let mut weap = sub(b"EDID", b"WeapTest\0");
    weap.extend(sub(b"FULL", b"Varmint Rifle\0"));
    file.extend(group(*b"WEAP", 0, &record(b"WEAP", 0, 0x0100_0800, &weap)));

    let mut npc_body = 61u32.to_le_bytes().to_vec();
    npc_body.extend_from_slice(&COMPRESSED);
    file.extend(group(
        *b"NPC_",
        0,
        &record(b"NPC_", flags::COMPRESSED, 0x0100_0801, &npc_body),
    ));

    // A cell with a nested temporary-children group holding one reference.
    let cell_id = 0x0100_0802u32;
    let refr = record(
        b"REFR",
        0,
        0x0100_0803,
        &sub(b"NAME", &0x0001_5038u32.to_le_bytes()),
    );
    let mut cell_children = record(b"CELL", 0, cell_id, &sub(b"EDID", b"TestCell\0"));
    cell_children.extend(group(
        cell_id.to_le_bytes(),
        6,
        &group(cell_id.to_le_bytes(), 9, &refr),
    ));
    let block = group(
        0i32.to_le_bytes(),
        2,
        &group(0i32.to_le_bytes(), 3, &cell_children),
    );
    file.extend(group(*b"CELL", 0, &block));
    file
}

#[test]
fn reads_header() {
    let p = Plugin::from_bytes(sample_plugin()).unwrap();
    let h = p.header();
    assert!(!h.is_master);
    assert!((h.version - 1.34).abs() < 1e-6);
    assert_eq!(h.num_records, 3);
    assert_eq!(h.author.as_deref(), Some("tester"));
    assert_eq!(h.masters, vec!["FalloutNV.esm".to_string()]);
}

#[test]
fn walks_every_record_with_group_stack() {
    let p = Plugin::from_bytes(sample_plugin()).unwrap();
    let mut seen = Vec::new();
    p.for_each_record(|stack, r| {
        seen.push((r.sig, r.form_id.0, stack.len()));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        seen,
        vec![
            (Sig(*b"WEAP"), 0x0100_0800, 1),
            (Sig(*b"NPC_"), 0x0100_0801, 1),
            (Sig(*b"CELL"), 0x0100_0802, 3),
            (Sig(*b"REFR"), 0x0100_0803, 5),
        ]
    );
}

#[test]
fn decodes_nested_group_kinds() {
    let p = Plugin::from_bytes(sample_plugin()).unwrap();
    let mut refr_stack = None;
    p.for_each_record(|stack, r| {
        if r.sig == Sig(*b"REFR") {
            refr_stack = Some(stack.to_vec());
        }
        Ok(())
    })
    .unwrap();
    let id = FormId(0x0100_0802);
    assert_eq!(
        refr_stack.unwrap(),
        vec![
            GroupKind::Top(Sig(*b"CELL")),
            GroupKind::InteriorBlock(0),
            GroupKind::InteriorSubBlock(0),
            GroupKind::CellChildren(id),
            GroupKind::CellTemporary(id),
        ]
    );
}

#[test]
fn reads_subrecords_and_strings() {
    let p = Plugin::from_bytes(sample_plugin()).unwrap();
    let mut names = Vec::new();
    p.for_each_record(|_, r| {
        if r.sig == Sig(*b"WEAP") {
            for s in r.subrecords()? {
                names.push((s.sig, s.as_zstring()));
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(
        names,
        vec![
            (Sig(*b"EDID"), "WeapTest".to_string()),
            (Sig(*b"FULL"), "Varmint Rifle".to_string()),
        ]
    );
}

#[test]
fn inflates_compressed_records() {
    let p = Plugin::from_bytes(sample_plugin()).unwrap();
    let mut checked = false;
    p.for_each_record(|_, r| {
        if r.sig == Sig(*b"NPC_") {
            assert!(r.is_compressed());
            assert_eq!(r.editor_id()?.as_deref(), Some("TestNPC"));
            let subs = r.subrecords()?;
            assert_eq!(subs[1].sig, Sig(*b"FULL"));
            assert_eq!(subs[1].data.len(), 41);
            checked = true;
        }
        Ok(())
    })
    .unwrap();
    assert!(checked);
}

#[test]
fn handles_xxxx_oversized_subrecord() {
    let big = vec![7u8; 70_000];
    let mut body = sub(b"XXXX", &(big.len() as u32).to_le_bytes());
    body.extend_from_slice(b"NVMI");
    body.extend_from_slice(&0u16.to_le_bytes());
    body.extend_from_slice(&big);
    body.extend(sub(b"EDID", b"after\0"));
    let mut file = header_record();
    file.extend(group(*b"NAVI", 0, &record(b"NAVI", 0, 0x0100_0900, &body)));

    let p = Plugin::from_bytes(file).unwrap();
    p.for_each_record(|_, r| {
        let subs = r.subrecords()?;
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].sig, Sig(*b"NVMI"));
        assert_eq!(subs[0].data.len(), 70_000);
        assert_eq!(subs[1].as_zstring(), "after");
        Ok(())
    })
    .unwrap();
}

#[test]
fn rejects_non_plugins_and_bad_sizes() {
    assert_eq!(
        Plugin::from_bytes(b"not a plugin at all, really".to_vec()).err(),
        Some(Error::NotAPlugin)
    );

    let mut file = header_record();
    let mut g = group(*b"WEAP", 0, &[]);
    g[4..8].copy_from_slice(&9999u32.to_le_bytes()); // group claims more bytes than exist
    file.extend(g);
    let p = Plugin::from_bytes(file).unwrap();
    let err = p.for_each_record(|_, _| Ok(())).unwrap_err();
    assert!(matches!(err, Error::BadSize { what: "group", .. }));
}

#[test]
fn ignores_bad_adler_like_the_game() {
    // Same stream as COMPRESSED with the trailer corrupted.
    let mut z = COMPRESSED;
    let n = z.len();
    z[n - 1] ^= 0xFF;
    let out = inflate::zlib_decompress(&z, 61).unwrap();
    assert_eq!(out.len(), 61);
}

#[test]
fn form_id_parts() {
    let f = FormId(0x0100_0ABC);
    assert_eq!(f.local_index(), 1);
    assert_eq!(f.object_id(), 0xABC);
    assert_eq!(f.to_string(), "01000ABC");
}

#[test]
fn reads_only_the_header_from_a_file() {
    let scratch = fnv_testkit::ScratchDir::new("fnv-esm");
    let path = scratch.path().join("Sample.esp");
    let bytes = sample_plugin();
    std::fs::write(&path, &bytes).unwrap();
    let full = Plugin::from_bytes(bytes.clone()).unwrap();
    let header = Plugin::read_header(&path).unwrap().unwrap();
    assert_eq!(&header, full.header());
    // A header whose size runs past the file, a short file, and a file that
    // is not a plugin are errors, not panics.
    let header_len = header_record().len();
    std::fs::write(&path, &bytes[..header_len - 1]).unwrap();
    assert!(Plugin::read_header(&path).unwrap().is_err());
    std::fs::write(&path, &bytes[..10]).unwrap();
    assert!(Plugin::read_header(&path).unwrap().is_err());
    std::fs::write(&path, b"GRUP and more bytes than a header has").unwrap();
    assert!(Plugin::read_header(&path).unwrap().is_err());
}
