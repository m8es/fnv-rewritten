use super::*;

/// Build a DDS file. `fourcc` of `None` means uncompressed with `bpp`/masks.
#[allow(clippy::too_many_arguments)] // test-only builder mirroring the header fields
fn dds(
    w: u32,
    h: u32,
    mips: u32,
    fourcc: Option<&[u8; 4]>,
    bpp: u32,
    masks: [u32; 4],
    cube: bool,
    data: &[u8],
) -> Vec<u8> {
    let mut f = b"DDS ".to_vec();
    let mut hdr = [0u32; 31];
    hdr[0] = 124;
    hdr[2] = h;
    hdr[3] = w;
    hdr[6] = mips;
    hdr[18] = 32; // pixel format size
    match fourcc {
        Some(cc) => {
            hdr[19] = 0x4;
            hdr[20] = u32::from_le_bytes(*cc);
        }
        None => {
            hdr[19] = 0x40 | if masks[3] != 0 { 1 } else { 0 };
            hdr[21] = bpp;
            hdr[22..26].copy_from_slice(&masks);
        }
    }
    if cube {
        hdr[27] = 0xFE00;
    }
    for v in hdr {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(data);
    f
}

#[test]
fn bc1_four_and_three_colour_modes() {
    // Opaque block: c0 = red (0xF800) > c1 = blue (0x001F), all index 0 except pixel 1 -> 1.
    let mut block = vec![0x00, 0xF8, 0x1F, 0x00];
    block.extend_from_slice(&(1u32 << 2).to_le_bytes());
    let file = dds(4, 4, 1, Some(b"DXT1"), 0, [0; 4], false, &block);
    let d = Dds::parse(&file).unwrap();
    assert_eq!(d.format, Format::Bc1);
    let px = d.decode_rgba();
    assert_eq!(&px[0..4], &[255, 0, 0, 255]);
    assert_eq!(&px[4..8], &[0, 0, 255, 255]);

    // c0 <= c1: index 3 is transparent.
    let mut block = vec![0x1F, 0x00, 0x00, 0xF8];
    block.extend_from_slice(&3u32.to_le_bytes());
    let px = Dds::parse(&dds(4, 4, 1, Some(b"DXT1"), 0, [0; 4], false, &block))
        .unwrap()
        .decode_rgba();
    assert_eq!(px[3], 0);
}

#[test]
fn bc3_alpha_and_bc5_channels() {
    // Alpha endpoints 255 and 0 (8-value mode), every index 1 -> alpha 0.
    let mut block = vec![255, 0];
    let idx: u64 = (0..16).fold(0, |acc, i| acc | (1u64 << (3 * i)));
    block.extend_from_slice(&idx.to_le_bytes()[..6]);
    block.extend_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0, 0, 0]); // white colour
    let px = Dds::parse(&dds(4, 4, 1, Some(b"DXT5"), 0, [0; 4], false, &block))
        .unwrap()
        .decode_rgba();
    assert_eq!(&px[0..4], &[255, 255, 255, 0]);

    // BC5: red channel 200 everywhere (index 0), green 50 everywhere.
    let mut block = vec![200, 0, 0, 0, 0, 0, 0, 0];
    block.extend_from_slice(&[50, 0, 0, 0, 0, 0, 0, 0]);
    let px = Dds::parse(&dds(4, 4, 1, Some(b"ATI2"), 0, [0; 4], false, &block))
        .unwrap()
        .decode_rgba();
    assert_eq!(&px[0..4], &[200, 50, 0, 255]);
}

#[test]
fn uncompressed_bgra_and_luminance() {
    let masks = [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
    let file = dds(1, 1, 1, None, 32, masks, false, &[10, 20, 30, 40]); // B G R A
    assert_eq!(
        Dds::parse(&file).unwrap().decode_rgba(),
        vec![30, 20, 10, 40]
    );
    let lum = dds(1, 1, 1, None, 8, [0xFF, 0, 0, 0], false, &[77]);
    assert_eq!(
        Dds::parse(&lum).unwrap().decode_rgba(),
        vec![77, 77, 77, 255]
    );
}

#[test]
fn mip_chains_cubes_and_short_files() {
    // 8x8 BC1 with 4 mips: 32 + 8 + 8 + 8 bytes.
    let file = dds(8, 8, 4, Some(b"DXT1"), 0, [0; 4], false, &[0u8; 56]);
    let d = Dds::parse(&file).unwrap();
    assert_eq!(d.mip_count, 4);
    assert_eq!(
        d.levels
            .iter()
            .map(|l| (l.width, l.len))
            .collect::<Vec<_>>(),
        vec![(8, 32), (4, 8), (2, 8), (1, 8)]
    );
    // Declares 4 mips but only stores the top one: keeps what fits.
    let file = dds(8, 8, 4, Some(b"DXT1"), 0, [0; 4], false, &[0u8; 32]);
    let d = Dds::parse(&file).unwrap();
    assert_eq!(d.mip_count, 1);
    // Cube map, one mip: six faces.
    let file = dds(4, 4, 1, Some(b"DXT5"), 0, [0; 4], true, &[0u8; 96]);
    let d = Dds::parse(&file).unwrap();
    assert!(d.cube);
    assert_eq!(d.levels.len(), 6);
    assert_eq!(d.levels[5].offset, 80);
    // Not even the top level fits.
    assert!(matches!(
        Dds::parse(&dds(8, 8, 1, Some(b"DXT1"), 0, [0; 4], false, &[0u8; 10])),
        Err(Error::Truncated { .. })
    ));
    assert!(matches!(Dds::parse(b"nope"), Err(Error::NotDds)));
}

#[test]
fn corrupted_textures_never_panic() {
    let bases = vec![
        dds(8, 8, 4, Some(b"DXT1"), 0, [0; 4], false, &[0x55u8; 56]),
        dds(4, 4, 1, Some(b"DXT5"), 0, [0; 4], true, &[0xAAu8; 96]),
        dds(
            2,
            2,
            2,
            None,
            32,
            [0xFF0000, 0xFF00, 0xFF, 0xFF00_0000],
            false,
            &[7u8; 20],
        ),
    ];
    fnv_testkit::fuzz(0xDD5, 30_000, &bases, |d| {
        if let Ok(t) = Dds::parse(&d) {
            for l in &t.levels {
                let _ = decode::to_rgba8(t.format, l.width, l.height, t.level_data(l));
            }
        }
    });
}
