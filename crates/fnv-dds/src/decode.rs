//! CPU decoding of DDS surfaces to RGBA8 (row-major, 4 bytes per pixel).
//!
//! BC1 colour blocks: two RGB565 endpoints then 2-bit indices. When the first
//! endpoint is not greater than the second, the block has three colours and
//! index 3 is transparent black. BC2 adds explicit 4-bit alpha, BC3/BC4/BC5
//! use 8-bit interpolated channels (two endpoints, 3-bit indices).

use crate::Format;

fn rgb565(c: u16) -> [u8; 3] {
    let r = (c >> 11) & 31;
    let g = (c >> 5) & 63;
    let b = c & 31;
    [
        ((r << 3) | (r >> 2)) as u8,
        ((g << 2) | (g >> 4)) as u8,
        ((b << 3) | (b >> 2)) as u8,
    ]
}

fn mix(a: [u8; 3], b: [u8; 3], wa: u16, wb: u16) -> [u8; 3] {
    let d = wa + wb;
    std::array::from_fn(|i| ((a[i] as u16 * wa + b[i] as u16 * wb + d / 2) / d) as u8)
}

/// Decode one BC1 colour block into 16 RGBA pixels. `force_four` uses the
/// four-colour mode regardless of endpoint order (BC2/BC3 colour blocks).
fn color_block(b: &[u8], force_four: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let palette: [[u8; 4]; 4] = if force_four || c0 > c1 {
        let p2 = mix(p0, p1, 2, 1);
        let p3 = mix(p0, p1, 1, 2);
        [
            [p0[0], p0[1], p0[2], 255],
            [p1[0], p1[1], p1[2], 255],
            [p2[0], p2[1], p2[2], 255],
            [p3[0], p3[1], p3[2], 255],
        ]
    } else {
        let p2 = mix(p0, p1, 1, 1);
        [
            [p0[0], p0[1], p0[2], 255],
            [p1[0], p1[1], p1[2], 255],
            [p2[0], p2[1], p2[2], 255],
            [0, 0, 0, 0],
        ]
    };
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| palette[((idx >> (2 * i)) & 3) as usize])
}

/// Decode one 8-byte interpolated channel block (BC3 alpha, BC4, BC5).
fn channel_block(b: &[u8]) -> [u8; 16] {
    let (a0, a1) = (b[0] as u16, b[1] as u16);
    let mut pal = [0u8; 8];
    pal[0] = a0 as u8;
    pal[1] = a1 as u8;
    if a0 > a1 {
        for i in 1..7u16 {
            pal[i as usize + 1] = (((7 - i) * a0 + i * a1 + 3) / 7) as u8;
        }
    } else {
        for i in 1..5u16 {
            pal[i as usize + 1] = (((5 - i) * a0 + i * a1 + 2) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let bits = b[2..8]
        .iter()
        .rev()
        .fold(0u64, |acc, &x| (acc << 8) | x as u64);
    std::array::from_fn(|i| pal[((bits >> (3 * i)) & 7) as usize])
}

fn mask_channel(px: u32, mask: u32) -> Option<u8> {
    if mask == 0 {
        return None;
    }
    let shift = mask.trailing_zeros();
    // 64-bit so a full 32-bit mask (seen in corrupt files) can't overflow.
    let max = (mask >> shift) as u64;
    let v = ((px & mask) >> shift) as u64;
    Some(((v * 255 + max / 2) / max) as u8)
}

/// Decode a `w`×`h` surface. Missing bytes decode as transparent black, so
/// a short buffer never panics.
pub fn to_rgba8(format: Format, w: u32, h: u32, data: &[u8]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; w * h * 4];
    match format {
        Format::Uncompressed {
            bytes_per_pixel,
            masks,
        } => {
            let bpp = bytes_per_pixel as usize;
            for (i, px) in data.chunks_exact(bpp).take(w * h).enumerate() {
                let mut v = 0u32;
                for (k, &byte) in px.iter().enumerate() {
                    v |= (byte as u32) << (8 * k);
                }
                let r = mask_channel(v, masks[0]).unwrap_or(0);
                // Luminance formats have only the red mask: replicate it.
                let g = mask_channel(v, masks[1]).unwrap_or(r);
                let b = mask_channel(v, masks[2]).unwrap_or(r);
                let a = mask_channel(v, masks[3]).unwrap_or(255);
                out[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, a]);
            }
        }
        f => {
            let bb = f.block_bytes().unwrap_or(16);
            let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
            for by in 0..bh {
                for bx in 0..bw {
                    let start = (by * bw + bx) * bb;
                    let Some(block) = data.get(start..start + bb) else {
                        continue;
                    };
                    let px: [[u8; 4]; 16] = match f {
                        Format::Bc1 => color_block(block, false),
                        Format::Bc2 => {
                            let mut c = color_block(&block[8..], true);
                            for (i, p) in c.iter_mut().enumerate() {
                                let a = (block[i / 2] >> (4 * (i % 2))) & 0xF;
                                p[3] = a * 17;
                            }
                            c
                        }
                        Format::Bc3 => {
                            let mut c = color_block(&block[8..], true);
                            let a = channel_block(&block[..8]);
                            for (p, a) in c.iter_mut().zip(a) {
                                p[3] = a;
                            }
                            c
                        }
                        Format::Bc4 => channel_block(block).map(|v| [v, v, v, 255]),
                        Format::Bc5 => {
                            let r = channel_block(&block[..8]);
                            let g = channel_block(&block[8..]);
                            std::array::from_fn(|i| [r[i], g[i], 0, 255])
                        }
                        Format::Uncompressed { .. } => unreachable!(),
                    };
                    for (i, p) in px.iter().enumerate() {
                        let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                        if x < w && y < h {
                            out[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(p);
                        }
                    }
                }
            }
        }
    }
    out
}
