//! Terrain meshes from `LAND` records.
//!
//! An exterior cell is 4096 units square and its terrain a 33×33 vertex grid
//! (128 units apart) starting at the cell's south-west corner. The 32×32
//! quads split into four 16×16 quadrants, each with its own base texture:
//! 0 south-west, 1 south-east, 2 north-west, 3 north-east.
//!
//! Texture layers (`ATXT`/`VTXT`) become extra batches over their quadrant:
//! the same vertices, the layer's texture, and the layer's per-vertex
//! opacity in the vertex alpha, alpha-blended in ascending layer order on
//! top of the base. Only grid squares the layer touches are drawn. Vertex
//! colours tint every layer alike, so blending the tinted layers equals
//! tinting the blended textures.

use fnv_esm::GlobalFormId;
use fnv_nif::{Alpha, Batch};
use fnv_records::{Land, LandLayer, LAND_GRID};

pub const CELL_SIZE: f32 = 4096.0;
const STEP: f32 = CELL_SIZE / (LAND_GRID as f32 - 1.0);
/// Four batches (one per quadrant) for the cell at grid (`cell_x`, `cell_y`).
/// `texture` maps a quadrant's base `LTEX` (or `None` for the default) to
/// its diffuse and normal map paths. Cells without height data sit at `default_height`.
/// Texture coordinates advance `uv_per_vertex` per grid vertex within a
/// quadrant, starting at 0 on its south-west corner (see
/// `fnv_install::Ini::land_uv_per_vertex`; 0.5 with the shipped settings).
pub fn land_batches(
    land: &Land,
    cell_x: i32,
    cell_y: i32,
    default_height: f32,
    uv_per_vertex: f32,
    texture: &mut dyn FnMut(Option<GlobalFormId>) -> [Option<String>; 2],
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

    let quad_vertex = |q: usize| {
        let (qx, qy) = ((q % 2) * 16, (q / 2) * 16);
        let mut b = Batch::default();
        let s = uv_per_vertex;
        for y in qy..=qy + 16 {
            for x in qx..=qx + 16 {
                b.positions.push([
                    origin[0] + x as f32 * STEP,
                    origin[1] + y as f32 * STEP,
                    height(x, y),
                ]);
                b.normals.push(normal(x, y));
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
        b
    };

    let mut out = Vec::with_capacity(4 + land.layers.len());
    let mut grids = Vec::with_capacity(4);
    for q in 0..4usize {
        let mut b = quad_vertex(q);
        for y in 0..QUAD as u32 - 1 {
            for x in 0..QUAD as u32 - 1 {
                let i = y * QUAD as u32 + x;
                b.indices.extend(quad(i));
            }
        }
        b.name = format!("land {cell_x},{cell_y} q{q}");
        [b.material.textures[0], b.material.textures[1]] = texture(land.base[q]);
        grids.push(b);
    }

    // Blended layers in ascending layer order (stable for equal indices),
    // each drawn over its quadrant with per-vertex opacity in alpha.
    let mut order: Vec<&LandLayer> = land.layers.iter().collect();
    order.sort_by_key(|l| (l.quadrant, l.layer));
    let mut layers = Vec::new();
    for layer in order {
        let q = layer.quadrant as usize;
        let Some(grid) = grids.get(q) else { continue };
        let mut alpha = [0f32; QUAD * QUAD];
        for &(pos, a) in &layer.opacity {
            // Mods occasionally write positions past the grid; the game
            // ignores them, and so does this.
            if let Some(v) = alpha.get_mut(pos as usize) {
                *v = a.clamp(0.0, 1.0);
            }
        }
        let mut indices = Vec::new();
        for y in 0..QUAD - 1 {
            for x in 0..QUAD - 1 {
                let i = y * QUAD + x;
                if [i, i + 1, i + QUAD, i + QUAD + 1]
                    .iter()
                    .any(|&v| alpha[v] > 0.0)
                {
                    indices.extend(quad(i as u32));
                }
            }
        }
        if indices.is_empty() {
            continue;
        }
        let mut b = Batch {
            name: format!("land {cell_x},{cell_y} q{q} layer {}", layer.layer),
            positions: grid.positions.clone(),
            normals: grid.normals.clone(),
            uvs: grid.uvs.clone(),
            colors: grid
                .colors
                .iter()
                .zip(alpha)
                .map(|(c, a)| [c[0], c[1], c[2], a])
                .collect(),
            indices,
            ..Default::default()
        };
        [b.material.textures[0], b.material.textures[1]] = texture(layer.texture);
        b.material.alpha = Some(Alpha {
            flags: ALPHA_BLEND,
            threshold: 0,
        });
        b.surface_layer = true;
        layers.push(b);
    }
    out.extend(grids);
    out.extend(layers);
    out
}

/// Vertices per quadrant side.
const QUAD: usize = 17;
/// `NiAlphaProperty` flags for ordinary blending: enabled (bit 0), source
/// factor source-alpha (6 << 1), destination inverse-source-alpha (7 << 5).
const ALPHA_BLEND: u16 = 1 | 6 << 1 | 7 << 5;

/// Two triangles for the grid square whose south-west vertex is `i`.
fn quad(i: u32) -> [u32; 6] {
    let row = QUAD as u32;
    [i, i + 1, i + row + 1, i, i + row + 1, i + row]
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
        let b = land_batches(&land, 2, -1, 0.0, 0.5, &mut |t| {
            asked.push(t);
            [t.map(|_| "landscape\\dirt.dds".to_string()), None]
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
    fn layers_blend_over_their_quadrant_in_layer_order() {
        let mut land = flat(0.0);
        land.colors = Some(vec![[255, 128, 0]; LAND_GRID * LAND_GRID].into_boxed_slice());
        let layer = |tex: u32, quadrant, layer, opacity: Vec<(u16, f32)>| LandLayer {
            texture: Some(GlobalFormId(tex)),
            quadrant,
            layer,
            opacity,
        };
        land.layers = vec![
            // Listed out of order; drawn by layer index.
            layer(2, 1, 1, vec![(0, 0.5)]),
            layer(1, 1, 0, vec![(18, 1.0), (40_000, 1.0)]),
            // No opacity anywhere: nothing to draw.
            layer(3, 2, 0, vec![(5, 0.0)]),
        ];
        let b = land_batches(&land, 0, 0, 0.0, 0.5, &mut |t| {
            [
                t.map(|t| format!("t{}", t.0)),
                t.map(|t| format!("n{}", t.0)),
            ]
        });
        assert_eq!(b.len(), 6);
        assert!(b[..4].iter().all(|q| q.material.alpha.is_none()));
        let (l0, l1) = (&b[4], &b[5]);
        assert_eq!(l0.material.textures[0].as_deref(), Some("t1"));
        assert_eq!(l1.material.textures[0].as_deref(), Some("t2"));
        assert_eq!(l1.material.textures[1].as_deref(), Some("n2"), "normal map");
        let a = l0.material.alpha.unwrap();
        assert!(a.blend() && !a.test());
        assert_eq!(
            (a.src(), a.dst()),
            (
                fnv_nif::BlendFactor::SrcAlpha,
                fnv_nif::BlendFactor::InvSrcAlpha
            )
        );
        // Same vertices as the quadrant underneath.
        assert_eq!(l0.positions, b[1].positions);
        // Coordinates restart at each quadrant's corner: 16 squares x 0.5.
        assert_eq!(b[1].uvs[0], [0.0, 0.0]);
        assert_eq!(b[1].uvs[QUAD * QUAD - 1], [8.0, 8.0]);
        // Vertex 18 (x 1, y 1) touches four grid squares; vertex 0 one.
        assert_eq!(l0.indices.len(), 4 * 6);
        assert_eq!(l1.indices.len(), 6);
        assert_eq!(l0.colors[18][3], 1.0);
        assert_eq!(l0.colors[0][3], 0.0);
        assert_eq!(l1.colors[0], [1.0, 128.0 / 255.0, 0.0, 0.5]);
    }

    #[test]
    fn normals_fall_back_to_the_height_slope() {
        let mut land = flat(0.0);
        // Rises 128 units per vertex eastwards: a 45° slope facing west-up.
        let h: Vec<f32> = (0..LAND_GRID * LAND_GRID)
            .map(|i| (i % LAND_GRID) as f32 * STEP)
            .collect();
        land.heights = Some(h.into_boxed_slice());
        let b = land_batches(&land, 0, 0, 0.0, 0.5, &mut |_| [None, None]);
        let n = b[0].normals[17 * 8 + 8];
        assert!(
            (n[0] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4 && n[1].abs() < 1e-4,
            "{n:?}"
        );
        // No height data: flat at the default height.
        let none = land_batches(&Land::default(), 0, 0, -2048.0, 0.5, &mut |_| [None, None]);
        assert!(none[2].positions.iter().all(|p| p[2] == -2048.0));
    }
}
