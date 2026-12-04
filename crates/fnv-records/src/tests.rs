use super::*;
use fnv_esm::{LoadOrder, Plugin};

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

fn record(sig: &[u8; 4], flags: u32, id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&[0; 8]);
    v.extend_from_slice(body);
    v
}

/// A load order of Base.esm + Mod.esp (master Base.esm) holding `records`
/// in Mod.esp, so form IDs with index 0 resolve to Base and 1 to Mod.
fn load(records: &[Vec<u8>]) -> LoadOrder {
    let mut hedr = 1.34f32.to_le_bytes().to_vec();
    hedr.extend_from_slice(&[0; 8]);
    let mut lo = LoadOrder::new();
    lo.add(
        "Base.esm",
        Plugin::from_bytes(record(b"TES4", 1, 0, &sub(b"HEDR", &hedr))).unwrap(),
    )
    .unwrap();
    let mut h = sub(b"HEDR", &hedr);
    h.extend(sub(b"MAST", b"Base.esm\0"));
    h.extend(sub(b"DATA", &[0; 8]));
    let mut file = record(b"TES4", 0, 0, &h);
    for r in records {
        file.extend_from_slice(r);
    }
    lo.add("Mod.esp", Plugin::from_bytes(file).unwrap())
        .unwrap();
    lo
}

fn first(lo: &LoadOrder) -> (&LoadedPlugin, Record<'_>) {
    let p = lo.plugin(1).unwrap();
    let mut off = None;
    p.plugin
        .for_each_record(|_, r| {
            off.get_or_insert(r.offset);
            Ok(())
        })
        .unwrap();
    (p, p.plugin.record_at(off.unwrap()).unwrap())
}

#[test]
fn parses_static_with_model_and_bounds() {
    let mut body = sub(b"EDID", b"RockA\0");
    let mut obnd = Vec::new();
    for v in [-10i16, -20, -5, 10, 20, 30] {
        obnd.extend_from_slice(&v.to_le_bytes());
    }
    body.extend(sub(b"OBND", &obnd));
    body.extend(sub(b"MODL", b"Landscape\\Rocks\\RockA.NIF\0"));
    let lo = load(&[record(b"STAT", 0, 0x0100_0800, &body)]);
    let (p, r) = first(&lo);
    let o = BaseObject::parse(&r, p).unwrap();
    assert_eq!(o.kind, Some(RecordType::Stat));
    assert_eq!(o.bounds.unwrap().max, [10, 20, 30]);
    assert_eq!(
        o.mesh_path().as_deref(),
        Some("meshes\\Landscape\\Rocks\\RockA.NIF")
    );
}

#[test]
fn parses_reference_placement_and_enable_parent() {
    let mut data = Vec::new();
    for v in [100.0f32, -200.0, 50.5, 0.0, 0.0, 1.5] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut body = sub(b"NAME", &0x0000_1234u32.to_le_bytes()); // base from Base.esm
    body.extend(sub(b"XSCL", &2.0f32.to_le_bytes()));
    let mut xesp = 0x0100_0900u32.to_le_bytes().to_vec(); // parent in Mod.esp
    xesp.extend_from_slice(&[1, 0, 0, 0]);
    body.extend(sub(b"XESP", &xesp));
    // Lock level 75 with a key from Mod.esp, leveled.
    let mut xloc = vec![75, 0, 0, 0];
    xloc.extend_from_slice(&0x0100_0A00u32.to_le_bytes());
    xloc.extend_from_slice(&[4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    body.extend(sub(b"XLOC", &xloc));
    body.extend(sub(b"XLKR", &0x0100_0B00u32.to_le_bytes()));
    body.extend(sub(b"DATA", &data));
    let lo = load(&[record(
        b"REFR",
        fnv_esm::flags::INITIALLY_DISABLED | fnv_esm::flags::DESTROYED,
        0x0100_0801,
        &body,
    )]);
    let (p, r) = first(&lo);
    let pl = Placed::parse(&r, p).unwrap();
    assert_eq!(pl.base, Some(GlobalFormId(0x0000_1234)));
    assert_eq!(pl.position, [100.0, -200.0, 50.5]);
    assert_eq!(pl.rotation[2], 1.5);
    assert_eq!(pl.scale, 2.0);
    assert_eq!(pl.enable_parent, Some((GlobalFormId(0x0100_0900), true)));
    assert!(pl.initially_disabled && pl.destroyed && !pl.persistent);
    assert_eq!(pl.linked, Some(GlobalFormId(0x0100_0B00)));
    assert_eq!(
        pl.lock,
        Some(PlacedLock {
            level: 75,
            key: Some(GlobalFormId(0x0100_0A00)),
            leveled: true,
        })
    );
}

#[test]
fn reads_the_short_lock_form() {
    let body = sub(b"XLOC", &[30, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let lo = load(&[record(b"REFR", 0, 0x0100_0801, &body)]);
    let (p, r) = first(&lo);
    let lock = Placed::parse(&r, p).unwrap().lock.unwrap();
    assert_eq!((lock.level, lock.key, lock.leveled), (30, None, false));
    let body = sub(b"XLOC", &[0; 16]);
    let lo = load(&[record(b"REFR", 0, 0x0100_0801, &body)]);
    let (p, r) = first(&lo);
    assert!(Placed::parse(&r, p).is_err());
}

#[test]
fn rejects_wrong_sizes() {
    let body = sub(b"DATA", &[0; 20]);
    let lo = load(&[record(b"REFR", 0, 0x0100_0801, &body)]);
    let (p, r) = first(&lo);
    assert!(Placed::parse(&r, p).is_err());
}

#[test]
fn parses_cell_grid_and_lighting() {
    let mut body = sub(b"EDID", b"Wasteland\0");
    body.extend(sub(b"DATA", &[0x02]));
    let mut xclc = (-3i32).to_le_bytes().to_vec();
    xclc.extend_from_slice(&7i32.to_le_bytes());
    xclc.extend_from_slice(&[0; 4]);
    body.extend(sub(b"XCLC", &xclc));
    let mut xcll = vec![10, 20, 30, 0, 40, 50, 60, 0, 70, 80, 90, 0];
    for v in [100.0f32, 5000.0] {
        xcll.extend_from_slice(&v.to_le_bytes());
    }
    xcll.extend_from_slice(&45i32.to_le_bytes());
    xcll.extend_from_slice(&90i32.to_le_bytes());
    for v in [1.0f32, 6000.0, 1.0] {
        xcll.extend_from_slice(&v.to_le_bytes());
    }
    body.extend(sub(b"XCLL", &xcll));
    body.extend(sub(b"XCLW", &(-100.0f32).to_le_bytes()));
    let lo = load(&[record(b"CELL", 0, 0x0100_0802, &body)]);
    let (p, r) = first(&lo);
    let c = Cell::parse(&r, p).unwrap();
    assert!(!c.is_interior());
    assert_eq!(c.grid, Some((-3, 7)));
    let l = c.lighting.unwrap();
    assert_eq!(
        (l.ambient, l.fog_color, l.fog_far, l.directional_rotation_z),
        ([10, 20, 30], [70, 80, 90], 5000.0, 90)
    );
    assert_eq!(c.water_height, Some(-100.0));
}

#[test]
fn lighting_templates_fill_in_the_parts_a_cell_inherits() {
    // A template: every colour byte 200, every number 9.
    let mut data = vec![200u8; 12];
    for v in [9.0f32, 9.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend_from_slice(&9i32.to_le_bytes());
    data.extend_from_slice(&9i32.to_le_bytes());
    for v in [9.0f32, 9.0, 9.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut body = sub(b"EDID", b"DimVault\0");
    body.extend(sub(b"DATA", &data));
    let lo = load(&[record(b"LGTM", 0, 0x0100_0803, &body)]);
    let (_, r) = first(&lo);
    let template = LightingTemplate::parse(&r).unwrap();
    assert_eq!(template.editor_id.as_deref(), Some("DimVault"));
    assert_eq!(template.lighting.ambient, [200; 3]);
    // A template with the wrong amount of data is an error.
    let bad = load(&[record(b"LGTM", 0, 0x0100_0803, &sub(b"DATA", &[0; 39]))]);
    assert!(LightingTemplate::parse(&first(&bad).1).is_err());

    // A cell with its own lighting (all zero) that takes the ambient
    // colour, the far fog distance and the light's direction from the
    // template.
    let mut cell = sub(b"DATA", &[0x01]);
    cell.extend(sub(b"XCLL", &[0; 40]));
    cell.extend(sub(b"LTMP", &0x0100_0803u32.to_le_bytes()));
    let flags = inherit::AMBIENT | inherit::FOG_FAR | inherit::DIRECTIONAL_ROTATION;
    cell.extend(sub(b"LNAM", &flags.to_le_bytes()));
    let lo = load(&[record(b"CELL", 0, 0x0100_0804, &cell)]);
    let (p, r) = first(&lo);
    let c = Cell::parse(&r, p).unwrap();
    assert_eq!(c.lighting_template, Some(GlobalFormId(0x0100_0803)));
    assert_eq!(c.lighting_inherit, flags);
    let lit = c
        .lighting
        .unwrap()
        .inheriting(&template.lighting, c.lighting_inherit);
    assert_eq!((lit.ambient, lit.directional), ([200; 3], [0; 3]));
    assert_eq!((lit.fog_near, lit.fog_far), (0.0, 9.0));
    assert_eq!(
        (lit.directional_rotation_xy, lit.directional_rotation_z),
        (9, 9)
    );
    assert_eq!((lit.directional_fade, lit.fog_power), (0.0, 0.0));
    // Everything inherited is the template; nothing inherited is the cell.
    let own = c.lighting.unwrap();
    assert_eq!(own.inheriting(&template.lighting, 0x1FF), template.lighting);
    assert_eq!(own.inheriting(&template.lighting, 0), own);
}

#[test]
fn parses_a_light() {
    let mut data = (-1i32).to_le_bytes().to_vec();
    data.extend_from_slice(&512u32.to_le_bytes());
    data.extend_from_slice(&[255, 180, 90, 0]);
    data.extend_from_slice(&(light_flags::FLICKER | light_flags::SPOT).to_le_bytes());
    data.extend_from_slice(&2.0f32.to_le_bytes());
    data.extend_from_slice(&75.0f32.to_le_bytes());
    data.extend_from_slice(&[0; 8]);
    let mut body = sub(b"EDID", b"CampFire\0");
    body.extend(sub(b"MODL", b"Lights\\Fire.nif\0"));
    body.extend(sub(b"DATA", &data));
    body.extend(sub(b"FNAM", &1.5f32.to_le_bytes()));
    let lo = load(&[record(b"LIGH", 0, 0x0100_0805, &body)]);
    let light = Light::parse(&first(&lo).1).unwrap();
    assert_eq!(light.editor_id.as_deref(), Some("CampFire"));
    assert_eq!(light.model.as_deref(), Some("Lights\\Fire.nif"));
    assert_eq!((light.radius, light.color), (512, [255, 180, 90]));
    assert_eq!(light.flags, light_flags::FLICKER | light_flags::SPOT);
    assert_eq!(
        (light.falloff_exponent, light.fov, light.fade),
        (2.0, 75.0, 1.5)
    );
    // Without a fade value the light has its full brightness; data of
    // the wrong size is an error.
    let plain = load(&[record(b"LIGH", 0, 0x0100_0805, &sub(b"DATA", &data))]);
    assert_eq!(Light::parse(&first(&plain).1).unwrap().fade, 1.0);
    let short = load(&[record(b"LIGH", 0, 0x0100_0805, &sub(b"DATA", &data[..31]))]);
    assert!(Light::parse(&first(&short).1).is_err());
}

#[test]
fn decodes_heights_row_by_row() {
    let mut v = 2.0f32.to_le_bytes().to_vec(); // base offset
    let mut deltas = vec![0u8; LAND_GRID * LAND_GRID];
    deltas[0] = 1; // first vertex: 2 + 1 = 3
    deltas[1] = 2; // next in row: 5
    deltas[LAND_GRID] = (-1i8) as u8; // second row starts at 3 - 1 = 2
    deltas[LAND_GRID + 1] = 4; // 6
    v.extend(deltas);
    v.extend_from_slice(&[0; 3]);
    let h = land::decode_heights(&v).unwrap();
    assert_eq!(&h[..3], &[24.0, 40.0, 40.0]);
    assert_eq!(&h[LAND_GRID..LAND_GRID + 2], &[16.0, 48.0]);
    assert!(land::decode_heights(&v[..100]).is_err());
}

#[test]
fn parses_land_texture_layers() {
    let mut body = sub(b"DATA", &1u32.to_le_bytes());
    let mut btxt = 0x0000_0AAAu32.to_le_bytes().to_vec();
    btxt.extend_from_slice(&[2, 0, 0, 0]);
    body.extend(sub(b"BTXT", &btxt));
    let mut atxt = 0x0000_0BBBu32.to_le_bytes().to_vec();
    atxt.extend_from_slice(&[1, 0]);
    atxt.extend_from_slice(&3u16.to_le_bytes());
    body.extend(sub(b"ATXT", &atxt));
    let mut vtxt = 5u16.to_le_bytes().to_vec();
    vtxt.extend_from_slice(&[0, 0]);
    vtxt.extend_from_slice(&0.25f32.to_le_bytes());
    body.extend(sub(b"VTXT", &vtxt));
    let lo = load(&[record(b"LAND", 0, 0x0100_0803, &body)]);
    let (p, r) = first(&lo);
    let l = Land::parse(&r, p).unwrap();
    assert_eq!(l.base[2], Some(GlobalFormId(0xAAA)));
    assert_eq!(l.layers.len(), 1);
    assert_eq!((l.layers[0].quadrant, l.layers[0].layer), (1, 3));
    assert_eq!(l.layers[0].opacity, vec![(5, 0.25)]);
    assert!(l.heights.is_none());
}

#[test]
fn weather_cloud_layers() {
    let mut body = sub(b"EDID", b"Cloudy\0");
    body.extend(sub(b"DNAM", b"sky\\cloudslower.dds\0"));
    body.extend(sub(b"CNAM", b"\0"));
    body.extend(sub(b"BNAM", b"sky\\cloudsupper.dds\0"));
    body.extend(sub(b"ONAM", &[10, 20, 30, 40]));
    let mut data = vec![0u8; 15];
    data[0] = 51;
    body.extend(sub(b"DATA", &data));
    // Older 4-time cloud colours: layer l, time t = (l, t, 9).
    let pnam: Vec<u8> = (0..4u8)
        .flat_map(|l| (0..4u8).flat_map(move |t| [l, t, 9, 255]))
        .collect();
    body.extend(sub(b"PNAM", &pnam));
    let lo = load(&[record(b"WTHR", 0, 0x0100_0800, &body)]);
    let (p, r) = first(&lo);
    let w = Weather::parse(&r, p).unwrap();
    assert_eq!(w.cloud_textures[0].as_deref(), Some("sky\\cloudslower.dds"));
    assert_eq!(w.cloud_textures[1], None, "empty path means no layer");
    assert_eq!(w.cloud_textures[2], None);
    assert_eq!(w.cloud_textures[3].as_deref(), Some("sky\\cloudsupper.dds"));
    assert_eq!(w.cloud_speeds, [10, 20, 30, 40]);
    assert_eq!(w.wind_speed, 51);
    assert_eq!(w.cloud_colors[2][TimeOfDay::Sunset as usize], [2, 2, 9]);
    assert_eq!(w.cloud_colors[3][TimeOfDay::HighNoon as usize], [3, 1, 9]);
    assert_eq!(w.cloud_colors[3][TimeOfDay::Midnight as usize], [3, 3, 9]);

    // An empty DATA is an error.
    let mut empty = sub(b"EDID", b"Empty\0");
    empty.extend(sub(b"DATA", &[]));
    let lo = load(&[record(b"WTHR", 0, 0x0100_0802, &empty)]);
    let (p, r) = first(&lo);
    assert!(Weather::parse(&r, p).is_err());

    // A cloud colour table of any other size is an error, not a panic.
    let mut bad = sub(b"EDID", b"Bad\0");
    bad.extend(sub(b"PNAM", &[0; 50]));
    let lo = load(&[record(b"WTHR", 0, 0x0100_0801, &bad)]);
    let (p, r) = first(&lo);
    assert!(Weather::parse(&r, p).is_err());
}

/// Every parser, on mutated record bodies of every type it reads: errors
/// are fine, panics and overflows are not.
#[test]
fn fuzz_parsers_never_panic() {
    let f32s = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let mut stat = sub(b"EDID", b"RockA\0");
    stat.extend(sub(b"OBND", &[0; 12]));
    stat.extend(sub(b"MODL", b"Rocks\\RockA.NIF\0"));
    let mut refr = sub(b"NAME", &0x1234u32.to_le_bytes());
    refr.extend(sub(b"XSCL", &2.0f32.to_le_bytes()));
    refr.extend(sub(b"XESP", &[0, 9, 0, 1, 1, 0, 0, 0]));
    refr.extend(sub(b"DATA", &f32s(&[1.0, 2.0, 3.0, 0.0, 0.0, 1.5])));
    let mut cell = sub(b"DATA", &[0x02]);
    cell.extend(sub(
        b"XCLC",
        &[0xFD, 0xFF, 0xFF, 0xFF, 7, 0, 0, 0, 0, 0, 0, 0],
    ));
    cell.extend(sub(b"XCLL", &[7; 40]));
    cell.extend(sub(b"XCLW", &1.0f32.to_le_bytes()));
    let mut land = sub(b"DATA", &1u32.to_le_bytes());
    let mut vhgt = 2.0f32.to_le_bytes().to_vec();
    vhgt.extend(vec![1u8; LAND_GRID * LAND_GRID + 3]);
    land.extend(sub(b"VHGT", &vhgt));
    land.extend(sub(b"BTXT", &[0xAA, 0x0A, 0, 0, 2, 0, 0, 0]));
    land.extend(sub(b"ATXT", &[0xBB, 0x0B, 0, 0, 1, 0, 3, 0]));
    land.extend(sub(b"VTXT", &[5, 0, 0, 0, 0, 0, 0x80, 0x3E]));
    let mut wthr = sub(b"NAM0", &[9; 240]);
    wthr.extend(sub(b"FNAM", &[0; 24]));
    wthr.extend(sub(b"PNAM", &[3; 96]));
    wthr.extend(sub(b"ONAM", &[1, 2, 3, 4]));
    wthr.extend(sub(b"DNAM", b"sky\\a.dds\0"));
    let mut clmt = sub(b"WLST", &[1, 8, 0, 0, 50, 0, 0, 0, 0, 0, 0, 0]);
    clmt.extend(sub(b"TNAM", &[36, 48, 108, 120, 20, 3]));
    let mut ltex = sub(b"TNAM", &0x0C0Cu32.to_le_bytes());
    ltex.extend(sub(b"HNAM", &[2, 30, 30]));
    let mut txst = sub(b"TX00", b"landscape\\dirt.dds\0");
    txst.extend(sub(b"TX01", b"landscape\\dirt_n.dds\0"));
    txst.extend(sub(b"DNAM", &[1, 0]));
    let mut gmst = sub(b"EDID", b"fValue\0");
    gmst.extend(sub(b"DATA", &1.0f32.to_le_bytes()));
    let mut glob = sub(b"FNAM", b"s");
    glob.extend(sub(b"FLTV", &3.0f32.to_le_bytes()));
    let mut weap = sub(b"DATA", &[1; 15]);
    weap.extend(sub(b"DNAM", &[2; 204]));
    weap.extend(sub(b"CRDT", &[3; 16]));
    weap.extend(sub(b"NAM0", &[4; 4]));
    let mut items = sub(b"DATA", &[1; 13]);
    items.extend(sub(b"DAT2", &[2; 12]));
    items.extend(sub(b"BMDT", &[3; 8]));
    items.extend(sub(b"DNAM", &[4; 12]));
    items.extend(sub(b"ENIT", &[5; 20]));
    items.extend(sub(b"EFID", &[6; 4]));
    items.extend(sub(b"EFIT", &[7; 20]));
    let mut actor = sub(b"ACBS", &[1; 24]);
    actor.extend(sub(b"NIFZ", b"a.nif\0b.nif\0"));
    actor.extend(sub(b"RNAM", &[9]));
    actor.extend(sub(b"DATA", &[2; 11]));
    actor.extend(sub(b"DNAM", &[3; 28]));
    actor.extend(sub(b"AIDT", &[4; 20]));
    actor.extend(sub(b"SNAM", &[5; 8]));
    actor.extend(sub(b"CNTO", &[6; 8]));
    actor.extend(sub(b"XNAM", &[7; 12]));
    actor.extend(sub(b"RNAM", &[8; 4]));
    actor.extend(sub(b"MNAM", b"Title\0"));
    let mut qust = sub(b"DATA", &[1; 8]);
    qust.extend(sub(b"INDX", &[1, 0]));
    qust.extend(sub(b"QSDT", &[1]));
    qust.extend(sub(b"CNAM", b"log\0"));
    qust.extend(sub(b"SCHR", &[1; 20]));
    qust.extend(sub(b"SLSD", &[1; 24]));
    qust.extend(sub(b"SCVR", b"v\0"));
    qust.extend(sub(b"SCRO", &[2; 4]));
    qust.extend(sub(b"QOBJ", &[3; 4]));
    qust.extend(sub(b"NNAM", b"goal\0"));
    qust.extend(sub(b"QSTA", &[4; 8]));
    let mut talk = sub(b"DATA", &[1; 4]);
    talk.extend(sub(b"CTDA", &[0x24; 28]));
    talk.extend(sub(b"TRDT", &[2; 24]));
    talk.extend(sub(b"NAM1", b"line\0"));
    talk.extend(sub(b"NEXT", &[]));
    talk.extend(sub(b"PRKE", &[2, 0, 0]));
    talk.extend(sub(b"DATA", &[3; 3]));
    talk.extend(sub(b"PRKF", &[]));
    let mut wrld = sub(b"EDID", b"World\0");
    wrld.extend(sub(b"CNAM", &0x0D0Du32.to_le_bytes()));
    let mut repu = sub(b"EDID", b"RepTown\0");
    repu.extend(sub(b"FULL", b"Town\0"));
    repu.extend(sub(b"DATA", &15.0f32.to_le_bytes()));
    let mut flst = sub(b"EDID", b"List\0");
    flst.extend(sub(b"LNAM", &0x22u32.to_le_bytes()));
    let cont = sub(b"CNTO", &[0x22, 0, 0, 0, 3, 0, 0, 0]);
    let bases: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"STAT", stat),
        (b"REFR", refr),
        (b"CELL", cell),
        (b"LAND", land),
        (b"WTHR", wthr),
        (b"CLMT", clmt),
        (b"LTEX", ltex),
        (b"TXST", txst),
        (b"WRLD", wrld),
        (b"GMST", gmst),
        (b"REPU", repu),
        (b"FLST", flst),
        (b"CONT", cont),
        (b"GLOB", glob),
        (b"WEAP", weap),
        (b"AMMO", items.clone()),
        (b"ARMO", items.clone()),
        (b"ALCH", items),
        (b"QUST", qust),
        (b"DIAL", talk.clone()),
        (b"INFO", talk.clone()),
        (b"PERK", talk),
        (b"NPC_", actor.clone()),
        (b"CREA", actor.clone()),
        (b"FACT", actor.clone()),
        (b"CLAS", actor.clone()),
        (b"RACE", actor),
    ];
    let bodies: Vec<Vec<u8>> = bases.iter().map(|(_, b)| b.clone()).collect();
    let mut n = 0usize;
    fnv_testkit::fuzz(0x8EC0, 4_000, &bodies, |body| {
        // Same body under every record type, so each parser sees all shapes.
        let (sig, _) = bases[n % bases.len()];
        n += 1;
        let lo = load(&[record(sig, 0, 0x0100_0800, &body)]);
        let Some(p) = lo.plugin(1) else { return };
        let _ = p.plugin.for_each_record(|_, r| {
            let _ = BaseObject::parse(r, p);
            let _ = Placed::parse(r, p);
            let _ = Cell::parse(r, p);
            let _ = LightingTemplate::parse(r);
            let _ = Light::parse(r);
            let _ = Worldspace::parse(r, p);
            let _ = Land::parse(r, p);
            let _ = LandTexture::parse(r, p);
            let _ = TextureSet::parse(r, p);
            let _ = Weather::parse(r, p);
            let _ = Climate::parse(r, p);
            let _ = GameSetting::parse(r, p);
            let _ = Reputation::parse(r, p);
            let _ = FormList::parse(r, p);
            let _ = containers::contents(r, p);
            let _ = Global::parse(r, p);
            let _ = Weapon::parse(r, p);
            let _ = Ammo::parse(r, p);
            let _ = Armor::parse(r, p);
            let _ = Ingestible::parse(r, p);
            let _ = Npc::parse(r, p);
            let _ = Creature::parse(r, p);
            let _ = Quest::parse(r, p);
            let _ = Topic::parse(r, p);
            let _ = Response::parse(r, p);
            let _ = Perk::parse(r, p);
            let _ = ActorValueInfo::parse(r, p);
            for s in r.subrecords().unwrap_or_default() {
                let _ = Condition::parse(p, &s);
            }
            let _ = Class::parse(r, p);
            let _ = Faction::parse(r, p);
            let _ = Race::parse(r, p);
            Ok(())
        });
    });
}

#[test]
fn containers_and_form_lists() {
    let mut cont = sub(b"CNTO", &[0x22, 0, 0, 0, 3, 0, 0, 0]);
    cont.extend(sub(b"CNTO", &[0, 0, 0, 0, 1, 0, 0, 0]));
    cont.extend(sub(b"CNTO", &[0x23, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]));
    let mut flst = sub(b"EDID", b"List\0");
    flst.extend(sub(b"LNAM", &0x22u32.to_le_bytes()));
    flst.extend(sub(b"LNAM", &0x0100_0023u32.to_le_bytes()));
    let lo = load(&[
        record(b"CONT", 0, 0x0100_0800, &cont),
        record(b"FLST", 0, 0x0100_0801, &flst),
        record(b"CONT", 0, 0x0100_0802, &sub(b"CNTO", &[0; 6])),
        record(b"FLST", 0, 0x0100_0803, &sub(b"LNAM", &[0; 3])),
    ]);
    let p = lo.plugin(1).unwrap();
    let mut seen = 0;
    p.plugin
        .for_each_record(|_, r| {
            match r.form_id.0 & 0xFFF {
                0x800 => assert_eq!(
                    containers::contents(r, p).unwrap(),
                    [(GlobalFormId(0x22), 3), (GlobalFormId(0x23), -1)],
                    "the entry without an item is left out"
                ),
                0x801 => {
                    let list = FormList::parse(r, p).unwrap();
                    assert_eq!(list.editor_id.as_deref(), Some("List"));
                    assert_eq!(list.forms, [GlobalFormId(0x22), GlobalFormId(0x0100_0023)]);
                }
                0x802 => assert!(containers::contents(r, p).is_err()),
                0x803 => assert!(FormList::parse(r, p).is_err()),
                _ => return Ok(()),
            }
            seen += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, 4);
}

#[test]
fn reputation() {
    let mut b = sub(b"EDID", b"RepTown\0");
    b.extend(sub(b"FULL", b"Town\0"));
    b.extend(sub(b"DATA", &15.0f32.to_le_bytes()));
    let lo = load(&[record(b"REPU", 0, 0x0100_0800, &b)]);
    let (p, r) = first(&lo);
    let rep = Reputation::parse(&r, p).unwrap();
    assert_eq!(
        (rep.editor_id.as_deref(), rep.name.as_deref(), rep.max),
        (Some("RepTown"), Some("Town"), 15.0)
    );
    let lo = load(&[record(b"REPU", 0, 0x0100_0800, &sub(b"DATA", &[0; 8]))]);
    let (p, r) = first(&lo);
    assert!(Reputation::parse(&r, p).is_err());
}

#[test]
fn game_settings_take_their_type_from_the_editor_id() {
    let gmst = |id: &[u8], data: &[u8]| {
        let mut b = sub(b"EDID", id);
        b.extend(sub(b"DATA", data));
        record(b"GMST", 0, 0x0100_0800, &b)
    };
    let parse = |r: Vec<u8>| {
        let lo = load(&[r]);
        let (p, r) = first(&lo);
        GameSetting::parse(&r, p)
    };
    let f = parse(gmst(b"fJumpHeightMin\0", &64.0f32.to_le_bytes())).unwrap();
    assert_eq!(
        (f.editor_id.as_str(), f.value.clone()),
        ("fJumpHeightMin", SettingValue::Float(64.0))
    );
    assert_eq!(f.as_f32(), Some(64.0));
    assert_eq!(
        parse(gmst(b"iLevel\0", &(-3i32).to_le_bytes()))
            .unwrap()
            .value,
        SettingValue::Int(-3)
    );
    assert_eq!(
        parse(gmst(b"bFlag\0", &[1, 0, 0, 0])).unwrap().value,
        SettingValue::Bool(true)
    );
    assert_eq!(
        parse(gmst(b"sName\0", b"Courier\0")).unwrap().value,
        SettingValue::String("Courier".into())
    );
    assert!(parse(gmst(b"fShort\0", &[0, 0])).is_err(), "wrong size");
    assert!(
        parse(gmst(b"xOdd\0", &[0; 4])).is_err(),
        "unknown type letter"
    );
}

#[test]
fn globals_store_floats_with_a_declared_type() {
    let mut b = sub(b"EDID", b"GameHour\0");
    b.extend(sub(b"FNAM", b"f"));
    b.extend(sub(b"FLTV", &8.5f32.to_le_bytes()));
    let lo = load(&[record(b"GLOB", 0, 0x0100_0800, &b)]);
    let (p, r) = first(&lo);
    let g = Global::parse(&r, p).unwrap();
    assert_eq!((g.kind, g.value), (GlobalKind::Float, 8.5));
    let mut bad = sub(b"FNAM", b"q");
    bad.extend(sub(b"FLTV", &[0; 4]));
    let lo = load(&[record(b"GLOB", 0, 0x0100_0801, &bad)]);
    let (p, r) = first(&lo);
    assert!(Global::parse(&r, p).is_err());
}

#[test]
fn weapons_read_data_handling_and_criticals() {
    let mut data = 100i32.to_le_bytes().to_vec(); // value
    data.extend_from_slice(&250i32.to_le_bytes()); // health
    data.extend_from_slice(&3.5f32.to_le_bytes()); // weight
    data.extend_from_slice(&18i16.to_le_bytes()); // damage
    data.push(13); // clip
    let mut dnam = vec![0u8; 204];
    let put = |d: &mut Vec<u8>, o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
    put(&mut dnam, 0, &[3]);
    put(&mut dnam, 36, &0x0100_0901u32.to_le_bytes()); // projectile in Mod.esp
    put(&mut dnam, 42, &[1]);
    put(&mut dnam, 64, &2.5f32.to_le_bytes());
    put(&mut dnam, 104, &41i32.to_le_bytes()); // Guns
    put(&mut dnam, 116, &0.0f32.to_le_bytes()); // limb multiplier 0 -> 1
    put(&mut dnam, 120, &(-1i32).to_le_bytes());
    put(&mut dnam, 200, &25u32.to_le_bytes());
    let mut crdt = 22u16.to_le_bytes().to_vec();
    crdt.extend_from_slice(&[0, 0]);
    crdt.extend_from_slice(&1.5f32.to_le_bytes());
    crdt.extend_from_slice(&[1, 0, 0, 0]);
    crdt.extend_from_slice(&0x0000_0777u32.to_le_bytes());
    let mut body = sub(b"EDID", b"Weap9mm\0");
    body.extend(sub(b"FULL", b"9mm Pistol\0"));
    body.extend(sub(b"NAM0", &0x0000_0555u32.to_le_bytes()));
    body.extend(sub(b"DATA", &data));
    body.extend(sub(b"DNAM", &dnam));
    body.extend(sub(b"CRDT", &crdt));
    let lo = load(&[record(b"WEAP", 0, 0x0100_0800, &body)]);
    let (p, r) = first(&lo);
    let w = Weapon::parse(&r, p).unwrap();
    assert_eq!(
        (w.value, w.health, w.weight, w.damage, w.clip_size),
        (100, 250, 3.5, 18, 13)
    );
    assert_eq!(w.name.as_deref(), Some("9mm Pistol"));
    assert_eq!(w.ammo, Some(GlobalFormId(0x555)));
    assert_eq!(w.projectile, Some(GlobalFormId(0x0100_0901)));
    assert_eq!(
        (w.animation_type, w.projectiles_per_shot, w.shots_per_second),
        (3, 1, 2.5)
    );
    assert_eq!(
        (w.skill, w.limb_damage_multiplier, w.resistance),
        (41, 1.0, None)
    );
    assert_eq!(w.skill_requirement, 25);
    assert_eq!(
        w.critical,
        Critical {
            damage: 22,
            chance_multiplier: 1.5,
            effect_on_death_only: true,
            effect: Some(GlobalFormId(0x777))
        }
    );

    // An older, shorter DNAM: the rest is zero, skill falls back to Unarmed.
    let mut short = sub(b"DNAM", &[0u8; 100]);
    short.extend(sub(b"DATA", &data));
    let lo = load(&[record(b"WEAP", 0, 0x0100_0801, &short)]);
    let (p, r) = first(&lo);
    let w = Weapon::parse(&r, p).unwrap();
    assert_eq!((w.skill, w.skill_requirement), (45, 0));
    // Longer than any known layout: an error.
    let long = sub(b"DNAM", &[0u8; 205]);
    let lo = load(&[record(b"WEAP", 0, 0x0100_0802, &long)]);
    let (p, r) = first(&lo);
    assert!(Weapon::parse(&r, p).is_err());
}

#[test]
fn ammo_armour_and_consumables() {
    // AMMO with a short (12-byte) DAT2.
    let mut data = 1000.0f32.to_le_bytes().to_vec();
    data.extend_from_slice(&[2, 0, 0, 0]);
    data.extend_from_slice(&3i32.to_le_bytes());
    data.push(30);
    let mut dat2 = 1u32.to_le_bytes().to_vec();
    dat2.extend_from_slice(&0x0000_0AAAu32.to_le_bytes());
    dat2.extend_from_slice(&0.05f32.to_le_bytes());
    let mut ammo = sub(b"EDID", b"Ammo10mm\0");
    ammo.extend(sub(b"DATA", &data));
    ammo.extend(sub(b"DAT2", &dat2));
    ammo.extend(sub(b"RCIL", &0x0000_0BBBu32.to_le_bytes()));
    // ARMO with the old 4-byte DNAM and with the current one.
    let mut armo = sub(b"BMDT", &[4, 0, 0, 0, 1, 0, 0, 0]);
    armo.extend(sub(b"DATA", &[50, 0, 0, 0, 100, 0, 0, 0, 0, 0, 0x70, 0x41]));
    let mut dnam = 12i16.to_le_bytes().to_vec();
    dnam.extend_from_slice(&1u16.to_le_bytes());
    dnam.extend_from_slice(&6.0f32.to_le_bytes());
    dnam.extend_from_slice(&[0; 4]);
    armo.extend(sub(b"DNAM", &dnam));
    let mut old_armo = sub(b"DNAM", &dnam[..4]);
    old_armo.extend(sub(b"DATA", &[0; 12]));
    // ALCH with two effects.
    let mut enit = 75i32.to_le_bytes().to_vec();
    enit.extend_from_slice(&[0, 0, 0, 0]);
    enit.extend_from_slice(&0u32.to_le_bytes());
    enit.extend_from_slice(&0.25f32.to_le_bytes());
    enit.extend_from_slice(&0x0000_0CCCu32.to_le_bytes());
    let efit = |m: u32, av: i32| {
        let mut v = m.to_le_bytes().to_vec();
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(&6u32.to_le_bytes());
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(&av.to_le_bytes());
        v
    };
    let mut alch = sub(b"DATA", &0.5f32.to_le_bytes());
    alch.extend(sub(b"ENIT", &enit));
    alch.extend(sub(b"EFID", &0x0000_014Eu32.to_le_bytes()));
    alch.extend(sub(b"EFIT", &efit(5, 16)));
    alch.extend(sub(b"EFID", &0x0000_0200u32.to_le_bytes()));
    alch.extend(sub(b"EFIT", &efit(1, -1)));
    let lo = load(&[
        record(b"AMMO", 0, 0x0100_0800, &ammo),
        record(b"ARMO", 0, 0x0100_0801, &armo),
        record(b"ARMO", 0, 0x0100_0802, &old_armo),
        record(b"ALCH", 0, 0x0100_0803, &alch),
    ]);
    let p = lo.plugin(1).unwrap();
    let mut recs = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            recs.push(r.offset);
            Ok(())
        })
        .unwrap();
    let rec = |i: usize| p.plugin.record_at(recs[i]).unwrap();
    let a = Ammo::parse(&rec(0), p).unwrap();
    assert_eq!(
        (a.speed, a.flags, a.value, a.clip_rounds),
        (1000.0, 2, 3, 30)
    );
    assert_eq!(
        (a.projectile, a.weight, a.consumed_ammo),
        (Some(GlobalFormId(0xAAA)), 0.05, None)
    );
    assert_eq!(a.effects, vec![GlobalFormId(0xBBB)]);
    let ar = Armor::parse(&rec(1), p).unwrap();
    assert_eq!(
        (
            ar.biped_slots,
            ar.general_flags,
            ar.value,
            ar.health,
            ar.weight
        ),
        (4, 1, 50, 100, 15.0)
    );
    assert_eq!(
        (ar.damage_resistance, ar.flags, ar.damage_threshold),
        (12, 1, 6.0)
    );
    let old = Armor::parse(&rec(2), p).unwrap();
    assert_eq!((old.damage_resistance, old.damage_threshold), (12, 0.0));
    let c = Ingestible::parse(&rec(3), p).unwrap();
    assert_eq!((c.weight, c.value, c.addiction_chance), (0.5, 75, 0.25));
    assert_eq!(c.consume_sound, Some(GlobalFormId(0xCCC)));
    assert_eq!(c.effects.len(), 2);
    assert_eq!(
        (
            c.effects[0].magnitude,
            c.effects[0].duration,
            c.effects[0].actor_value
        ),
        (5, 6, Some(16))
    );
    assert_eq!(c.effects[1].actor_value, None);

    // Effect data before any effect is an error.
    let orphan = sub(b"EFIT", &efit(1, 1));
    let lo = load(&[record(b"ALCH", 0, 0x0100_0804, &orphan)]);
    let (p, r) = first(&lo);
    assert!(Ingestible::parse(&r, p).is_err());
}

#[test]
fn npcs_classes_factions_and_races() {
    let mut acbs = 0x80u32.to_le_bytes().to_vec(); // levels with the player
    acbs.extend_from_slice(&50u16.to_le_bytes());
    acbs.extend_from_slice(&100u16.to_le_bytes());
    acbs.extend_from_slice(&1500i16.to_le_bytes());
    acbs.extend_from_slice(&1u16.to_le_bytes());
    acbs.extend_from_slice(&30u16.to_le_bytes());
    acbs.extend_from_slice(&100u16.to_le_bytes());
    acbs.extend_from_slice(&(-250.0f32).to_le_bytes());
    acbs.extend_from_slice(&35i16.to_le_bytes());
    acbs.extend_from_slice(&0u16.to_le_bytes());
    let mut data = 120i32.to_le_bytes().to_vec();
    data.extend_from_slice(&[5, 6, 7, 3, 4, 8, 2]);
    let mut aidt = vec![1, 2, 50, 50, 0, 0, 0, 0];
    aidt.extend_from_slice(&0x400u32.to_le_bytes());
    aidt.extend_from_slice(&[41u8, 50, 1, 1]);
    aidt.extend_from_slice(&500i32.to_le_bytes());
    let mut npc = sub(b"EDID", b"Raider\0");
    npc.extend(sub(b"ACBS", &acbs));
    npc.extend(sub(b"DATA", &data));
    npc.extend(sub(b"DNAM", &(0..28).collect::<Vec<u8>>()));
    npc.extend(sub(b"AIDT", &aidt));
    npc.extend(sub(b"SNAM", &[0x11, 0, 0, 0, 2, 0, 0, 0]));
    npc.extend(sub(b"CNTO", &[0x22, 0, 0, 0, 3, 0, 0, 0]));
    npc.extend(sub(b"PKID", &0x33u32.to_le_bytes()));
    npc.extend(sub(b"RNAM", &0x44u32.to_le_bytes()));
    let mut clas = vec![];
    for av in [41i32, 38, -1, 44] {
        clas.extend_from_slice(&av.to_le_bytes());
    }
    clas.extend_from_slice(&[0; 8]);
    clas.extend_from_slice(&[(-1i8) as u8, 0, 0, 0]);
    let mut class = sub(b"DATA", &clas);
    class.extend(sub(b"ATTR", &[1, 2, 3, 4, 5, 6, 7]));
    let mut fact = sub(b"DATA", &[1]);
    fact.extend(sub(
        b"XNAM",
        &[0x55, 0, 0, 0, 0xF6, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0],
    ));
    fact.extend(sub(b"RNAM", &0i32.to_le_bytes()));
    fact.extend(sub(b"MNAM", b"Recruit\0"));
    fact.extend(sub(b"RNAM", &1i32.to_le_bytes()));
    fact.extend(sub(b"FNAM", b"Sergeant\0"));
    let mut race_data = vec![41u8, 5];
    for _ in 0..6 {
        race_data.extend_from_slice(&[(-1i8) as u8, 0]);
    }
    race_data.extend_from_slice(&[0, 0]);
    for v in [1.0f32, 0.95, 1.0, 0.9] {
        race_data.extend_from_slice(&v.to_le_bytes());
    }
    race_data.extend_from_slice(&1u32.to_le_bytes());
    let mut race = sub(b"DATA", &race_data);
    // Head parts, then body parts, each men then women; hair and eyes.
    for (marker, sex, index, model) in [
        (Some(b"NAM0"), b"MNAM", 0u32, "Head.nif"),
        (None, b"FNAM", 7, "EyeRightF.nif"),
        (Some(b"NAM1"), b"MNAM", 0, "UpperBody.nif"),
        (None, b"FNAM", 2, "FemaleRightHand.nif"),
    ] {
        if let Some(m) = marker {
            race.extend(sub(m, &[]));
        }
        race.extend(sub(sex, &[]));
        race.extend(sub(b"INDX", &index.to_le_bytes()));
        race.extend(sub(b"MODL", format!("{model}\0").as_bytes()));
    }
    race.extend(sub(b"HNAM", &[0x10, 0, 0, 1, 0x11, 0, 0, 1]));
    race.extend(sub(b"ENAM", &[0x12, 0, 0, 1]));
    let lo = load(&[
        record(b"NPC_", 0, 0x0100_0800, &npc),
        record(b"CLAS", 0, 0x0100_0801, &class),
        record(b"FACT", 0, 0x0100_0802, &fact),
        record(b"RACE", 0, 0x0100_0803, &race),
    ]);
    let p = lo.plugin(1).unwrap();
    let mut recs = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            recs.push(r.offset);
            Ok(())
        })
        .unwrap();
    let rec = |i: usize| p.plugin.record_at(recs[i]).unwrap();
    let n = Npc::parse(&rec(0), p).unwrap();
    let race = Race::parse(&rec(3), p).unwrap();
    assert_eq!(race.head[0][0].as_deref(), Some("Head.nif"));
    assert_eq!(race.head[1][7].as_deref(), Some("EyeRightF.nif"));
    assert_eq!(race.body[0][0].as_deref(), Some("UpperBody.nif"));
    assert_eq!(race.body[1][2].as_deref(), Some("FemaleRightHand.nif"));
    assert_eq!((race.hair.len(), race.eyes.len()), (2, 1));
    assert!(n.common.levels_with_player());
    assert_eq!(
        (
            n.common.level,
            n.common.calc_level,
            n.common.karma,
            n.common.disposition_base
        ),
        (1500, (1, 30), -250.0, 35)
    );
    assert_eq!((n.base_health, n.special), (120, [5, 6, 7, 3, 4, 8, 2]));
    assert_eq!((n.skill_values[0], n.skill_offsets[13]), (0, 27));
    assert_eq!(
        (
            n.common.ai.aggression,
            n.common.ai.services,
            n.common.ai.teaches,
            n.common.ai.aggro_radius
        ),
        (1, 0x400, Some(41), 500)
    );
    assert_eq!(n.common.factions, vec![(GlobalFormId(0x11), 2)]);
    assert_eq!(n.common.inventory, vec![(GlobalFormId(0x22), 3)]);
    assert_eq!(
        (n.common.packages.len(), n.race),
        (1, Some(GlobalFormId(0x44)))
    );
    let c = Class::parse(&rec(1), p).unwrap();
    assert_eq!(
        (c.tag_skills, c.teaches, c.attribute_weights),
        (vec![41, 38, 44], None, [1, 2, 3, 4, 5, 6, 7])
    );
    let f = Faction::parse(&rec(2), p).unwrap();
    assert_eq!(f.flags, [1, 0]);
    assert_eq!(f.relations[0].modifier, -10);
    assert_eq!(f.ranks.len(), 2);
    assert_eq!(
        (
            f.ranks[0].male_title.as_deref(),
            f.ranks[1].female_title.as_deref()
        ),
        (Some("Recruit"), Some("Sergeant"))
    );
    let r = Race::parse(&rec(3), p).unwrap();
    assert_eq!(
        (r.skill_boosts, r.height, r.flags),
        (vec![(41, 5)], [1.0, 0.95], 1)
    );

    // A rank title before any rank is an error.
    let orphan = sub(b"MNAM", b"Nobody\0");
    let lo = load(&[record(b"FACT", 0, 0x0100_0804, &orphan)]);
    let (p, r) = first(&lo);
    assert!(Faction::parse(&r, p).is_err());
}

#[test]
fn creatures_share_the_actor_fields() {
    let mut data = vec![4u8, 50, 0, 25];
    data.extend_from_slice(&40i16.to_le_bytes());
    data.extend_from_slice(&[0, 0]);
    data.extend_from_slice(&12i16.to_le_bytes());
    data.extend_from_slice(&[5, 5, 5, 1, 1, 5, 5]);
    let mut body = sub(b"EDID", b"Gecko\0");
    body.extend(sub(b"ACBS", &[0; 24]));
    body.extend(sub(b"DATA", &data));
    body.extend(sub(b"RNAM", &[64]));
    body.extend(sub(b"BNAM", &0.8f32.to_le_bytes()));
    body.extend(sub(b"MODL", b"Creatures\\Gecko\\Skeleton.nif\0"));
    body.extend(sub(b"NIFZ", b"Gecko.nif\0GeckoEyes.nif\0\0"));
    body.extend(sub(b"SNAM", &[0x11, 0, 0, 0, 0, 0, 0, 0]));
    let lo = load(&[record(b"CREA", 0, 0x0100_0800, &body)]);
    let (p, r) = first(&lo);
    let c = Creature::parse(&r, p).unwrap();
    assert_eq!(c.common.editor_id.as_deref(), Some("Gecko"));
    assert_eq!(
        (c.kind, c.combat_skill, c.stealth_skill, c.health, c.damage),
        (4, 50, 25, 40, 12)
    );
    assert_eq!((c.attack_reach, c.base_scale), (64, 0.8));
    assert_eq!(c.body_parts, vec!["Gecko.nif", "GeckoEyes.nif"]);
    assert_eq!(c.common.factions, vec![(GlobalFormId(0x11), 0)]);
}

#[test]
fn quests_group_stages_entries_and_objectives() {
    let mut data = vec![1u8, 60, 0, 0];
    data.extend_from_slice(&5.0f32.to_le_bytes());
    let mut body = sub(b"EDID", b"VMS01\0");
    body.extend(sub(b"DATA", &data));
    body.extend(sub(b"CTDA", &[0; 28])); // quest condition
    body.extend(sub(b"INDX", &10i16.to_le_bytes()));
    body.extend(sub(b"QSDT", &[1]));
    body.extend(sub(b"CTDA", &[0; 28])); // entry condition: not counted
    body.extend(sub(b"CNAM", b"Found the ghouls.\0"));
    body.extend(sub(b"SCHR", &[0; 20]));
    body.extend(sub(b"SCDA", &[0x10, 0, 2, 0]));
    body.extend(sub(b"SCTX", b"SetStage VMS01 20"));
    body.extend(sub(b"SCRO", &0x0100_0900u32.to_le_bytes()));
    body.extend(sub(b"SCRO", &0u32.to_le_bytes()));
    body.extend(sub(b"QSDT", &[0]));
    body.extend(sub(b"INDX", &20i16.to_le_bytes()));
    body.extend(sub(b"QOBJ", &10i32.to_le_bytes()));
    body.extend(sub(b"NNAM", b"Enter the facility.\0"));
    body.extend(sub(b"QSTA", &[0x34, 0x12, 0, 0, 1, 0, 0, 0]));
    let lo = load(&[record(b"QUST", 0, 0x0100_0800, &body)]);
    let (p, r) = first(&lo);
    let q = Quest::parse(&r, p).unwrap();
    assert_eq!(
        (q.flags, q.priority, q.delay, q.conditions.len()),
        (1, 60, Some(5.0), 1)
    );
    assert_eq!(
        q.stages
            .iter()
            .map(|s| (s.index, s.entries.len()))
            .collect::<Vec<_>>(),
        vec![(10, 2), (20, 0)]
    );
    let e = &q.stages[0].entries[0];
    assert_eq!((e.flags, e.text.as_deref()), (1, Some("Found the ghouls.")));
    assert_eq!(
        e.conditions.len(),
        1,
        "the CTDA after QSDT belongs to the entry"
    );
    let script = e.result.as_ref().unwrap();
    assert_eq!(
        (script.bytecode.len(), script.source.as_deref()),
        (4, Some("SetStage VMS01 20"))
    );
    assert_eq!(script.refs.len(), 2);
    assert!(q.stages[0].entries[1].result.is_none());
    assert_eq!(q.objectives[0].text.as_deref(), Some("Enter the facility."));
    assert_eq!(q.objectives[0].targets, vec![(GlobalFormId(0x1234), 1)]);

    // Log data before any entry, and the old 2-byte DATA.
    let lo = load(&[
        record(b"QUST", 0, 0x0100_0801, &sub(b"CNAM", b"x\0")),
        record(b"QUST", 0, 0x0100_0802, &sub(b"DATA", &[4, 9])),
    ]);
    let p = lo.plugin(1).unwrap();
    let mut out = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            out.push(Quest::parse(r, p));
            Ok(())
        })
        .unwrap();
    assert!(out[0].is_err());
    let old = out[1].as_ref().unwrap();
    assert_eq!((old.flags, old.priority, old.delay), (4, 9, None));
}

#[test]
fn conditions_decode_type_operand_and_reference() {
    // "Greater or equal", or-next, against a value.
    let mut c = vec![0x61u8, 0, 0, 0];
    c.extend_from_slice(&50.0f32.to_le_bytes());
    c.extend_from_slice(&14u32.to_le_bytes()); // GetActorValue
    c.extend_from_slice(&41u32.to_le_bytes());
    c.extend_from_slice(&0u32.to_le_bytes());
    c.extend_from_slice(&2u32.to_le_bytes());
    c.extend_from_slice(&0x0100_0900u32.to_le_bytes());
    // "Equal" against a global, in the old 20-byte form.
    let mut g = vec![0x04u8, 0, 0, 0];
    g.extend_from_slice(&0x0000_0AAAu32.to_le_bytes());
    g.extend_from_slice(&[0; 12]);
    let mut body = sub(b"CTDA", &c);
    body.extend(sub(b"CTDA", &g));
    body.extend(sub(b"CTDA", &[0xC0; 28])); // comparison 6: invalid
    let lo = load(&[record(b"QUST", 0, 0x0100_0800, &body)]);
    let (p, r) = first(&lo);
    let subs = r.subrecords().unwrap();
    let a = Condition::parse(p, &subs[0]).unwrap();
    assert_eq!(
        (a.comparison, a.or_next, a.operand),
        (Comparison::GreaterOrEqual, true, Operand::Value(50.0))
    );
    assert_eq!((a.function, a.params, a.run_on), (14, [41, 0], 2));
    assert_eq!(a.reference, Some(GlobalFormId(0x0100_0900)));
    assert!(a.compare(50.0, 50.0) && !a.compare(49.0, 50.0));
    let b = Condition::parse(p, &subs[1]).unwrap();
    assert_eq!(
        (b.operand, b.reference),
        (Operand::Global(Some(GlobalFormId(0xAAA))), None)
    );
    assert!(Condition::parse(p, &subs[2]).is_err());
}

#[test]
fn topics_responses_perks_and_actor_values() {
    let mut dial = sub(b"QSTI", &0x10u32.to_le_bytes());
    dial.extend(sub(b"QSTI", &0x11u32.to_le_bytes()));
    dial.extend(sub(b"FULL", b"What happened?\0"));
    dial.extend(sub(b"PNAM", &50.0f32.to_le_bytes()));
    dial.extend(sub(b"DATA", &[0, 1]));
    let trdt = |n: u8| {
        let mut v = 3u32.to_le_bytes().to_vec();
        v.extend_from_slice(&50i32.to_le_bytes());
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(&[n, 0, 0, 0]);
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(&[1, 0, 0, 0]);
        v
    };
    let mut info = sub(b"DATA", &[0, 0, 1, 2]);
    info.extend(sub(b"QSTI", &0x10u32.to_le_bytes()));
    info.extend(sub(b"TRDT", &trdt(1)));
    info.extend(sub(b"NAM1", b"You got shot.\0"));
    info.extend(sub(b"TRDT", &trdt(2)));
    info.extend(sub(b"NAM1", b"In the head.\0"));
    info.extend(sub(b"TCLT", &0x20u32.to_le_bytes()));
    info.extend(sub(b"SCHR", &[0; 20]));
    info.extend(sub(b"SCDA", &[1, 2]));
    info.extend(sub(b"SCTX", b"begin"));
    info.extend(sub(b"NEXT", &[]));
    info.extend(sub(b"SCHR", &[0; 20]));
    info.extend(sub(b"SCDA", &[3, 4, 5]));
    info.extend(sub(b"SCRO", &0x30u32.to_le_bytes()));
    let mut perk = sub(b"FULL", b"Rapid Reload\0");
    perk.extend(sub(b"DATA", &[0, 2, 1, 1, 0]));
    perk.extend(sub(b"CTDA", &[0; 28]));
    perk.extend(sub(b"PRKE", &[2, 1, 0]));
    perk.extend(sub(b"DATA", &[30, 2, 3]));
    perk.extend(sub(b"CTDA", &[0; 28])); // effect condition: not a requirement
    perk.extend(sub(b"PRKF", &[]));
    perk.extend(sub(b"PRKE", &[1, 1, 0]));
    perk.extend(sub(b"DATA", &0x40u32.to_le_bytes()));
    perk.extend(sub(b"PRKF", &[]));
    perk.extend(sub(b"PRKE", &[0, 1, 0]));
    perk.extend(sub(b"DATA", &[0x50, 0, 0, 0, 20, 0, 0, 0]));
    perk.extend(sub(b"PRKF", &[]));
    let mut avif = sub(b"FULL", b"Guns\0");
    avif.extend(sub(b"ANAM", b"Guns\0"));
    let lo = load(&[
        record(b"DIAL", 0, 0x0100_0800, &dial),
        record(b"INFO", 0, 0x0100_0801, &info),
        record(b"PERK", 0, 0x0100_0802, &perk),
        record(b"AVIF", 0, 0x0100_0803, &avif),
    ]);
    let p = lo.plugin(1).unwrap();
    let mut recs = Vec::new();
    p.plugin
        .for_each_record(|_, r| {
            recs.push(r.offset);
            Ok(())
        })
        .unwrap();
    let rec = |i: usize| p.plugin.record_at(recs[i]).unwrap();
    let t = Topic::parse(&rec(0), p).unwrap();
    assert_eq!(
        (t.quests.len(), t.text.as_deref(), t.priority, t.flags),
        (2, Some("What happened?"), 50.0, 1)
    );
    let i = Response::parse(&rec(1), p).unwrap();
    assert_eq!((i.flags, i.quest), ([1, 2], Some(GlobalFormId(0x10))));
    assert_eq!(
        i.lines
            .iter()
            .map(|l| (l.number, l.text.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "You got shot."), (2, "In the head.")]
    );
    assert_eq!(
        (
            i.lines[0].emotion,
            i.lines[0].emotion_value,
            i.lines[0].flags
        ),
        (3, 50, 1)
    );
    assert_eq!(i.choices, vec![GlobalFormId(0x20)]);
    let (begin, end) = (i.begin.as_ref().unwrap(), i.end.as_ref().unwrap());
    assert_eq!(
        (begin.bytecode.as_slice(), begin.source.as_deref()),
        (&[1u8, 2][..], Some("begin"))
    );
    assert_eq!((end.bytecode.len(), end.refs.len()), (3, 1));
    let k = Perk::parse(&rec(2), p).unwrap();
    assert_eq!(
        (
            k.min_level,
            k.ranks,
            k.playable,
            k.hidden,
            k.conditions.len()
        ),
        (2, 1, true, false, 1)
    );
    assert_eq!(
        k.effects
            .iter()
            .map(|e| e.kind.unwrap())
            .collect::<Vec<_>>(),
        vec![
            PerkEffectKind::EntryPoint {
                entry_point: 30,
                function: 2,
                condition_tabs: 3
            },
            PerkEffectKind::Ability(Some(GlobalFormId(0x40))),
            PerkEffectKind::Quest {
                quest: Some(GlobalFormId(0x50)),
                stage: 20
            },
        ]
    );
    assert_eq!(
        ActorValueInfo::parse(&rec(3), p)
            .unwrap()
            .short_name
            .as_deref(),
        Some("Guns")
    );

    // Response text before any response line is an error.
    let lo = load(&[record(b"INFO", 0, 0x0100_0804, &sub(b"NAM1", b"x\0"))]);
    let (p, r) = first(&lo);
    assert!(Response::parse(&r, p).is_err());
}
