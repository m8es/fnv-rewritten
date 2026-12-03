//! Terrain (`LAND`): heights, normals, vertex colours and texture layers
//! for one exterior cell, on a 33×33 vertex grid (32 quads, 128 units each).
//!
//! * `VHGT` (1096 bytes): `f32` base offset, 1089 `i8` deltas, 3 padding.
//!   Heights accumulate down the first column, then along each row, and
//!   are scaled by 8 into game units.
//! * `VNML` / `VCLR` (3267 bytes): 1089 RGB triplets (normals as signed
//!   bytes, colours as unsigned).
//! * Each quadrant (0 bottom-left, 1 bottom-right, 2 top-left, 3 top-right)
//!   has a base texture (`BTXT`) and any number of blended layers (`ATXT`,
//!   each followed by a `VTXT` list of per-vertex opacities on that
//!   quadrant's 17×17 grid).

use super::{resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Record, Result, SubReader};

/// Vertices per side.
pub const LAND_GRID: usize = 33;
const VERTS: usize = LAND_GRID * LAND_GRID;
/// Height units per stored step.
pub const HEIGHT_SCALE: f32 = 8.0;

#[derive(Debug, Clone, PartialEq)]
pub struct LandLayer {
    /// `LTEX` form, or `None` for the default landscape texture.
    pub texture: Option<GlobalFormId>,
    pub quadrant: u8,
    pub layer: u16,
    /// (vertex index within the quadrant's 17×17 grid, opacity 0..1)
    pub opacity: Vec<(u16, f32)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Land {
    pub flags: u32,
    /// Heights in game units, row-major from the cell's south-west corner.
    pub heights: Option<Box<[f32]>>,
    pub normals: Option<Box<[[i8; 3]]>>,
    pub colors: Option<Box<[[u8; 3]]>>,
    /// Base texture per quadrant.
    pub base: [Option<GlobalFormId>; 4],
    pub layers: Vec<LandLayer>,
}

/// Decode `VHGT` into absolute heights (game units).
pub fn decode_heights(data: &[u8]) -> Result<Box<[f32]>> {
    if data.len() != 4 + VERTS + 3 {
        return Err(Error::BadSize {
            offset: 0,
            what: "VHGT",
        });
    }
    let offset = f32::from_le_bytes(data[..4].try_into().unwrap());
    let deltas = &data[4..4 + VERTS];
    let mut out = vec![0f32; VERTS].into_boxed_slice();
    let mut row_start = offset;
    for y in 0..LAND_GRID {
        row_start += deltas[y * LAND_GRID] as i8 as f32;
        let mut h = row_start;
        out[y * LAND_GRID] = h * HEIGHT_SCALE;
        for x in 1..LAND_GRID {
            h += deltas[y * LAND_GRID + x] as i8 as f32;
            out[y * LAND_GRID + x] = h * HEIGHT_SCALE;
        }
    }
    Ok(out)
}

fn triplets(data: &[u8], what: &'static str) -> Result<Vec<[u8; 3]>> {
    if data.len() != VERTS * 3 {
        return Err(Error::BadSize { offset: 0, what });
    }
    Ok(data.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect())
}

impl Land {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut l = Land::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"DATA" => l.flags = sized(&s, "LAND/DATA", 4)?.u32()?,
                b"VHGT" => l.heights = Some(decode_heights(&s.data)?),
                b"VNML" => {
                    l.normals = Some(
                        triplets(&s.data, "VNML")?
                            .into_iter()
                            .map(|c| c.map(|b| b as i8))
                            .collect(),
                    )
                }
                b"VCLR" => l.colors = Some(triplets(&s.data, "VCLR")?.into_boxed_slice()),
                b"BTXT" => {
                    let mut r = sized(&s, "BTXT", 8)?;
                    let tex = resolve(owner, r.u32()?);
                    let q = r.u8()? as usize;
                    *l.base.get_mut(q).ok_or(Error::BadSize {
                        offset: 0,
                        what: "BTXT quadrant",
                    })? = tex;
                }
                b"ATXT" => {
                    let mut r = sized(&s, "ATXT", 8)?;
                    let texture = resolve(owner, r.u32()?);
                    let quadrant = r.u8()?;
                    r.skip(1)?;
                    let layer = r.u16()?;
                    if quadrant > 3 {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "ATXT quadrant",
                        });
                    }
                    l.layers.push(LandLayer {
                        texture,
                        quadrant,
                        layer,
                        opacity: Vec::new(),
                    });
                }
                b"VTXT" => {
                    let layer = l.layers.last_mut().ok_or(Error::BadSize {
                        offset: 0,
                        what: "VTXT without ATXT",
                    })?;
                    if s.data.len() % 8 != 0 {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "VTXT",
                        });
                    }
                    let mut r = SubReader::new(&s.data, "VTXT");
                    while !r.is_empty() {
                        let pos = r.u16()?;
                        r.skip(2)?;
                        layer.opacity.push((pos, r.f32()?));
                    }
                }
                _ => {}
            }
        }
        Ok(l)
    }

    /// Height at grid vertex (x, y), if this cell has height data.
    pub fn height(&self, x: usize, y: usize) -> Option<f32> {
        self.heights.as_ref()?.get(y * LAND_GRID + x).copied()
    }
}
