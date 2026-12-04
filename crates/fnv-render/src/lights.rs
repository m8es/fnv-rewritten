//! Point lights and how they reach the shaders.
//!
//! Every frame the lights of the scene that matter most to the camera
//! (the nearest, up to [`MAX_POINT_LIGHTS`]) are packed into one uniform
//! buffer. A surface is not lit by looping over all of them: the picture
//! is divided into [`TILES_X`] by [`TILES_Y`] tiles, and for each tile
//! the buffer holds a bit mask of the lights whose reach can touch it on
//! screen. A pixel only works out the lights of its tile, which in a
//! street of lamps or a lit interior is a handful instead of dozens.
//!
//! Which tiles a light touches is worked out here on the CPU from the
//! light's sphere: its centre projected to the screen, widened by its
//! radius as seen at the sphere's nearest depth, which is never too small.
//! A light whose sphere reaches the camera's own plane touches every
//! tile; one wholly behind the camera touches none.
//!
//! The buffer's layout (`frame.wgsl`, `PointLights`): the count and the
//! tile grid, the picture's size, the lights, then the masks, two tiles
//! (each a low and a high word) per four-word entry.

use glam::{Mat4, Vec3};

/// A light placed in the world that shines in every direction.
///
/// Its light is full at the light and fades with the square of the
/// distance to nothing at `radius`: with `s` the vector to the light
/// divided by the radius, a surface gets `1 - min(s·s, 1)` of the colour,
/// times the cosine between its normal and the direction to the light.
/// This is the original's own curve, read from its lighting pixel
/// shaders (which take the light's position with the radius beside it
/// and compute exactly this for each of their point lights). Those
/// shaders do not use the light record's falloff exponent. Flicker and
/// pulse are not applied here yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    pub position: Vec3,
    /// How far it reaches, in world units.
    pub radius: f32,
    /// Linear colour, brightness included.
    pub color: Vec3,
}

/// Most point lights the shaders take in one frame; the nearest to the
/// camera are used. One bit each in a tile's mask.
pub const MAX_POINT_LIGHTS: usize = 64;

/// The picture's tiles, across and down.
pub const TILES_X: usize = 16;
pub const TILES_Y: usize = 9;

const HEADER_BYTES: usize = 32;
const LIGHTS_BYTES: usize = MAX_POINT_LIGHTS * 32;
/// Bytes of the point-light buffer.
pub(crate) const BYTES: usize = HEADER_BYTES + LIGHTS_BYTES + TILES_X * TILES_Y * 8;

/// The tiles a light's reach can touch on screen: first and last column,
/// first and last row (inclusive). `None` if it cannot touch any.
pub fn tiles_touched(view_proj: &Mat4, light: &PointLight) -> Option<[usize; 4]> {
    let clip = *view_proj * light.position.extend(1.0);
    // Clip w is the distance in front of the camera's plane.
    if clip.w < -light.radius {
        return None;
    }
    let nearest = clip.w - light.radius;
    if nearest <= 1e-3 {
        // The sphere reaches the camera's plane: it can be anywhere.
        return Some([0, TILES_X - 1, 0, TILES_Y - 1]);
    }
    // How much a world unit at depth 1 covers of the screen, per axis.
    let scale = [
        view_proj.row(0).truncate().length(),
        view_proj.row(1).truncate().length(),
    ];
    let centre = [clip.x / clip.w, clip.y / clip.w];
    let reach = [
        light.radius * scale[0] / nearest,
        light.radius * scale[1] / nearest,
    ];
    // The centre itself is projected at its own depth, further than the
    // nearest point: widen by how far that can shift it.
    let widen = clip.w / nearest;
    let span = |c: f32, r: f32, tiles: usize, flip: bool| -> Option<(usize, usize)> {
        let (lo, hi) = (c * widen.min(1e6) - r, c * widen.min(1e6) + r);
        let (lo, hi) = (lo.min(c - r), hi.max(c + r));
        if hi < -1.0 || lo > 1.0 {
            return None;
        }
        // Screen position 0..1 (rows count down from the top).
        let (a, b) = if flip {
            ((1.0 - hi) / 2.0, (1.0 - lo) / 2.0)
        } else {
            ((lo + 1.0) / 2.0, (hi + 1.0) / 2.0)
        };
        let tile = |v: f32| ((v.clamp(0.0, 1.0) * tiles as f32) as usize).min(tiles - 1);
        Some((tile(a), tile(b)))
    };
    let (x0, x1) = span(centre[0], reach[0], TILES_X, false)?;
    let (y0, y1) = span(centre[1], reach[1], TILES_Y, true)?;
    Some([x0, x1, y0, y1])
}

/// Pack `lights` (at most [`MAX_POINT_LIGHTS`] are taken) and their tile
/// masks for a picture of `size` pixels seen through `view_proj`.
pub(crate) fn pack(
    lights: impl Iterator<Item = PointLight>,
    view_proj: &Mat4,
    size: (u32, u32),
    bytes: &mut [u8; BYTES],
) {
    bytes.fill(0);
    let mut masks = [0u64; TILES_X * TILES_Y];
    let mut count = 0u32;
    for (index, light) in lights.take(MAX_POINT_LIGHTS).enumerate() {
        count += 1;
        let floats = [
            light.position.x,
            light.position.y,
            light.position.z,
            light.radius,
            light.color.x,
            light.color.y,
            light.color.z,
            0.0,
        ];
        let at = HEADER_BYTES + index * 32;
        for (dst, v) in bytes[at..at + 32]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(floats)
        {
            *dst = v.to_le_bytes();
        }
        if let Some([x0, x1, y0, y1]) = tiles_touched(view_proj, &light) {
            for row in y0..=y1 {
                for mask in &mut masks[row * TILES_X + x0..=row * TILES_X + x1] {
                    *mask |= 1 << index;
                }
            }
        }
    }
    let header = [count, TILES_X as u32, TILES_Y as u32, 0];
    for (dst, v) in bytes[..16].as_chunks_mut::<4>().0.iter_mut().zip(header) {
        *dst = v.to_le_bytes();
    }
    bytes[16..20].copy_from_slice(&(size.0 as f32).to_le_bytes());
    bytes[20..24].copy_from_slice(&(size.1 as f32).to_le_bytes());
    let at = HEADER_BYTES + LIGHTS_BYTES;
    for (dst, mask) in bytes[at..].as_chunks_mut::<8>().0.iter_mut().zip(masks) {
        *dst = mask.to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{Camera, FlyCamera};

    fn looking_east() -> Mat4 {
        FlyCamera {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 1.0,
        }
        .view_projection(16.0 / 9.0)
    }

    fn lamp(position: [f32; 3], radius: f32) -> PointLight {
        PointLight {
            position: position.into(),
            radius,
            color: Vec3::ONE,
        }
    }

    #[test]
    fn a_light_touches_the_tiles_its_reach_covers() {
        let vp = looking_east();
        // Small and far, straight ahead: the middle of the picture only.
        let [x0, x1, y0, y1] = tiles_touched(&vp, &lamp([5000.0, 0.0, 0.0], 50.0)).unwrap();
        assert!((7..=8).contains(&x0) && (7..=8).contains(&x1), "{x0}..{x1}");
        assert_eq!((y0, y1), (4, 4));
        // The same light up and to the camera's left (+Y is left when
        // looking east, +Z is up): tiles in the upper left.
        let [x0, x1, y0, y1] = tiles_touched(&vp, &lamp([5000.0, 2500.0, 1500.0], 50.0)).unwrap();
        assert!(x1 < 7 && y1 < 4, "{x0}..{x1}, {y0}..{y1}");
        // Bigger reach, more tiles; always at least what the small one had.
        let [bx0, bx1, by0, by1] =
            tiles_touched(&vp, &lamp([5000.0, 2500.0, 1500.0], 1500.0)).unwrap();
        assert!(bx0 <= x0 && bx1 >= x1 && by0 <= y0 && by1 >= y1);
        assert!(bx1 - bx0 > x1 - x0);
        // Around the camera: everything. Behind it: nothing. Off to the
        // side beyond the picture: nothing.
        assert_eq!(
            tiles_touched(&vp, &lamp([10.0, 0.0, 0.0], 300.0)),
            Some([0, TILES_X - 1, 0, TILES_Y - 1])
        );
        assert_eq!(tiles_touched(&vp, &lamp([-5000.0, 0.0, 0.0], 300.0)), None);
        assert_eq!(tiles_touched(&vp, &lamp([100.0, 5000.0, 0.0], 50.0)), None);
    }

    #[test]
    fn every_lit_point_is_inside_its_lights_tiles() {
        // Points on a light's sphere, projected, always land in a tile the
        // light is assigned to (the masks may be generous, never short).
        let vp = looking_east();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        for _ in 0..500 {
            let light = lamp(
                [
                    200.0 + next() * 6000.0,
                    (next() - 0.5) * 6000.0,
                    (next() - 0.5) * 4000.0,
                ],
                20.0 + next() * 1500.0,
            );
            let tiles = tiles_touched(&vp, &light);
            for _ in 0..40 {
                let direction =
                    Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5).normalize_or(Vec3::X);
                let point = light.position + direction * light.radius * next();
                let clip = vp * point.extend(1.0);
                if clip.w <= 0.01 {
                    continue;
                }
                let (x, y) = (clip.x / clip.w, clip.y / clip.w);
                if x.abs() > 1.0 || y.abs() > 1.0 {
                    continue;
                }
                let column = (((x + 1.0) / 2.0 * TILES_X as f32) as usize).min(TILES_X - 1);
                let row = (((1.0 - y) / 2.0 * TILES_Y as f32) as usize).min(TILES_Y - 1);
                let [x0, x1, y0, y1] = tiles.expect("a visible point means tiles");
                assert!(
                    (x0..=x1).contains(&column) && (y0..=y1).contains(&row),
                    "{light:?}: point in tile {column},{row}, light in {x0}..{x1} x {y0}..{y1}"
                );
            }
        }
    }

    #[test]
    fn packs_count_size_lights_and_masks() {
        let vp = looking_east();
        let mut bytes = [0xAAu8; BYTES];
        let lights = [
            lamp([5000.0, 0.0, 0.0], 50.0),
            lamp([-5000.0, 0.0, 0.0], 50.0),
        ];
        pack(lights.into_iter(), &vp, (1600, 900), &mut bytes);
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!([word(0), word(4), word(8)], [2, 16, 9]);
        assert_eq!(
            f32::from_le_bytes(bytes[16..20].try_into().unwrap()),
            1600.0
        );
        assert_eq!(
            f32::from_le_bytes(bytes[32..36].try_into().unwrap()),
            5000.0
        );
        // The first light is in the middle tiles only; the second (behind
        // the camera) in none.
        let masks = &bytes[HEADER_BYTES + LIGHTS_BYTES..];
        let mask =
            |tile: usize| u64::from_le_bytes(masks[tile * 8..tile * 8 + 8].try_into().unwrap());
        assert_eq!(mask(4 * TILES_X + 7) | mask(4 * TILES_X + 8), 1);
        assert_eq!(mask(0), 0);
        assert!((0..TILES_X * TILES_Y).all(|t| mask(t) & 2 == 0));
    }
}
