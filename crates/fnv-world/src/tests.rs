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
    world.extend(group(0x20, 1, &ext));
    f.extend(group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    Plugin::from_bytes(f).unwrap()
}

/// Mod.esp moves ref 0x12 from the interior to the exterior cell.
fn moving_mod() -> Plugin {
    let mut f = header(&["Base.esm"]);
    let mut cell = record(b"CELL", 0x21, &sub(b"DATA", &[2]));
    cell.extend(group(0x21, 6, &group(0x21, 9, &refr(0x12, 0x100))));
    let mut world = record(b"WRLD", 0x20, &[]);
    world.extend(group(0x20, 1, &cell));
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
