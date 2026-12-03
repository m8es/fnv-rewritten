//! Terrain meshes from `LAND` records.
//!
//! An exterior cell is 4096 units square and its terrain a 33×33 vertex grid
//! (128 units apart) starting at the cell's south-west corner. The 32×32
//! quads split into four 16×16 quadrants, each with its own base texture:
//! 0 south-west, 1 south-east, 2 north-west, 3 north-east.

use fnv_esm::GlobalFormId;
use fnv_nif::Batch;
use fnv_records::{Land, LAND_GRID};

pub const CELL_SIZE: f32 = 4096.0;
const STEP: f32 = CELL_SIZE / (LAND_GRID as f32 - 1.0);
/// Texture repeats across one quadrant. Visual tuning value; checked on the
/// owner's PC at Milestone 3.
pub const UV_REPEATS_PER_QUADRANT: f32 = 4.0;

/// Four batches (one per quadrant) for the cell at grid (`cell_x`, `cell_y`).
/// `texture` maps a quadrant's base `LTEX` (or `None` for the default) to a
/// diffuse texture path. Cells without height data sit at `default_height`.
pub fn land_batches(
    land: &Land,
    cell_x: i32,
    cell_y: i32,
    default_height: f32,
    texture: &mut dyn FnMut(Option<GlobalFormId>) -> Option<String>,
) -> Vec<Batch> {
    let n = LAND_GRID;
    let origin = [cell_x as f32 * CELL_SIZE, cell_y as f32 * CELL_SIZE];
    let height = |x: usize, y: usize| land.height(x, y).unwrap_or(default_height);
    let normal = |x: usize, y: usize| -> [f32; 3] {
        if let Some(n3) = land.normals.as_ref().and_then(|v| v.get(y * n + x)) {
            let v = n3.map(|c| c as f32 / 127.0);
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if len > 0.0 {
                return v.map(|c| c / len);
            }
        }
        // Central differences when the record has no normals.
        let (x0, x1, y0, y1) = (
            x.saturating_sub(1),
            (x + 1).min(n - 1),
            y.saturating_sub(1),
            (y + 1).min(n - 1),
        );
        let dx = (height(x1, y) - height(x0, y)) / ((x1 - x0).max(1) as f32 * STEP);
        let dy = (height(x, y1) - height(x, y0)) / ((y1 - y0).max(1) as f32 * STEP);
        let v = [-dx, -dy, 1.0];
        let len = (v[0] * v[0] + v[1] * v[1] + 1.0).sqrt();
        v.map(|c| c / len)
    };

    let mut out = Vec::with_capacity(4);
    for q in 0..4usize {
        let (qx, qy) = ((q % 2) * 16, (q / 2) * 16);
        let mut b = Batch {
            name: format!("land {cell_x},{cell_y} q{q}"),
            ..Default::default()
        };
        for y in qy..=qy + 16 {
            for x in qx..=qx + 16 {
                b.positions.push([
                    origin[0] + x as f32 * STEP,
                    origin[1] + y as f32 * STEP,
                    height(x, y),
                ]);
                b.normals.push(normal(x, y));
                let s = UV_REPEATS_PER_QUADRANT / 16.0;
                b.uvs.push([(x - qx) as f32 * s, (y - qy) as f32 * s]);
                let c = land
                    .colors
                    .as_ref()
                    .and_then(|v| v.get(y * n + x))
                    .copied()
                    .unwrap_or([255; 3]);
                b.colors.push([
                    c[0] as f32 / 255.0,
                    c[1] as f32 / 255.0,
                    c[2] as f32 / 255.0,
                    1.0,
                ]);
            }
        }
        for y in 0..16u32 {
            for x in 0..16u32 {
                let i = y * 17 + x;
                b.indices.extend([i, i + 1, i + 18, i, i + 18, i + 17]);
            }
        }
        b.material.textures[0] = texture(land.base[q]);
        out.push(b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(h: f32) -> Land {
        Land {
            heights: Some(vec![h; LAND_GRID * LAND_GRID].into_boxed_slice()),
            ..Default::default()
        }
    }

    #[test]
    fn quadrants_cover_the_cell_and_share_edges() {
        let mut land = flat(100.0);
        land.base[3] = Some(GlobalFormId(7));
        let mut asked = Vec::new();
        let b = land_batches(&land, 2, -1, 0.0, &mut |t| {
            asked.push(t);
            t.map(|_| "landscape\\dirt.dds".to_string())
        });
        assert_eq!(b.len(), 4);
        for q in &b {
            assert_eq!(q.positions.len(), 17 * 17);
            assert_eq!(q.indices.len(), 16 * 16 * 6);
            assert!(q.indices.iter().all(|&i| (i as usize) < q.positions.len()));
        }
        // South-west corner and north-east corner of the cell.
        assert_eq!(b[0].positions[0], [8192.0, -4096.0, 100.0]);
        assert_eq!(*b[3].positions.last().unwrap(), [12288.0, 0.0, 100.0]);
        // Quadrants 0 and 1 share the x = 2048 edge.
        assert_eq!(b[0].positions[16], b[1].positions[0]);
        assert_eq!(
            b[3].material.textures[0].as_deref(),
            Some("landscape\\dirt.dds")
        );
        assert_eq!(asked, vec![None, None, None, Some(GlobalFormId(7))]);
    }

    #[test]
    fn normals_fall_back_to_the_height_slope() {
        let mut land = flat(0.0);
        // Rises 128 units per vertex eastwards: a 45° slope facing west-up.
        let h: Vec<f32> = (0..LAND_GRID * LAND_GRID)
            .map(|i| (i % LAND_GRID) as f32 * STEP)
            .collect();
        land.heights = Some(h.into_boxed_slice());
        let b = land_batches(&land, 0, 0, 0.0, &mut |_| None);
        let n = b[0].normals[17 * 8 + 8];
        assert!(
            (n[0] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4 && n[1].abs() < 1e-4,
            "{n:?}"
        );
        // No height data: flat at the default height.
        let none = land_batches(&Land::default(), 0, 0, -2048.0, &mut |_| None);
        assert!(none[2].positions.iter().all(|p| p[2] == -2048.0));
    }
}
