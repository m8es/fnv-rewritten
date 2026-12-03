//! Scene assembly: a cell's references, resolved to meshes and placed.

use crate::transform::Placement;
use crate::CellIndex;
use fnv_esm::{GlobalFormId, LoadOrder, RecordType};
use fnv_nif::Batch;
use fnv_records::{BaseObject, Placed};
use fnv_vfs::Vfs;
use std::collections::HashMap;

/// What happened while assembling a cell, for logs and tests.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AssemblyStats {
    pub references: usize,
    pub placed: usize,
    pub skipped_disabled: usize,
    pub skipped_no_model: usize,
    pub missing_meshes: Vec<String>,
    pub broken_meshes: Vec<String>,
}

/// Base record types that draw a model when placed.
fn has_model(t: RecordType) -> bool {
    use RecordType::*;
    matches!(
        t,
        Stat | Mstt
            | Acti
            | Tact
            | Door
            | Furn
            | Cont
            | Ligh
            | Tree
            | Misc
            | Weap
            | Ammo
            | Alch
            | Book
            | Keym
            | Note
            | Armo
            | Idlm
            | Scol
            | Term
    )
}

/// Caches parsed, flattened meshes by path so each is read once. It can
/// be shared between threads: the file is read and parsed outside the
/// lock, so loads of different meshes run side by side. (Two threads that
/// miss the same mesh at the same moment both parse it; one result is
/// kept.)
#[derive(Default)]
pub struct MeshCache {
    meshes: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<Vec<Batch>>>>>,
}

impl MeshCache {
    pub fn get(
        &self,
        vfs: &Vfs,
        path: &str,
        stats: &mut AssemblyStats,
    ) -> Option<std::sync::Arc<Vec<Batch>>> {
        let key = path.to_ascii_lowercase();
        // A poisoned lock still holds a usable map.
        let lock = || self.meshes.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let loaded = match vfs.read(&key) {
            Ok(Some(bytes)) => match fnv_nif::Nif::parse(&bytes) {
                Ok(nif) => Some(std::sync::Arc::new(fnv_nif::flatten(&nif))),
                Err(_) => {
                    stats.broken_meshes.push(key.clone());
                    None
                }
            },
            _ => {
                stats.missing_meshes.push(key.clone());
                None
            }
        };
        lock().entry(key).or_insert(loaded).clone()
    }
}

fn place(batch: &Batch, p: &Placement) -> Batch {
    Batch {
        positions: batch.positions.iter().map(|&v| p.point(v)).collect(),
        normals: batch.normals.iter().map(|&v| p.dir(v)).collect(),
        tangents: batch.tangents.iter().map(|&v| p.dir(v)).collect(),
        bitangents: batch.bitangents.iter().map(|&v| p.dir(v)).collect(),
        ..batch.clone()
    }
}

/// One unique mesh and every placement of it.
pub struct Instanced {
    pub path: String,
    pub batches: std::sync::Arc<Vec<Batch>>,
    pub placements: Vec<Placement>,
}

/// Like [`assemble`], but groups references by mesh instead of baking
/// transforms into vertices, for GPU instancing. Groups are in path order.
pub fn assemble_instanced(
    lo: &LoadOrder,
    index: &CellIndex,
    vfs: &Vfs,
    cache: &MeshCache,
    cell: GlobalFormId,
) -> fnv_esm::Result<(Vec<Instanced>, AssemblyStats)> {
    let mut groups: std::collections::BTreeMap<String, Instanced> =
        std::collections::BTreeMap::new();
    let mut stats = AssemblyStats::default();
    for &(_, loc) in index.refs(cell) {
        stats.references += 1;
        let Some((path, placement)) = resolve(lo, loc, &mut stats)? else {
            continue;
        };
        let Some(mesh) = cache.get(vfs, &path, &mut stats) else {
            continue;
        };
        groups
            .entry(path.to_ascii_lowercase())
            .or_insert_with(|| Instanced {
                path: path.to_ascii_lowercase(),
                batches: mesh,
                placements: Vec::new(),
            })
            .placements
            .push(placement);
        stats.placed += 1;
    }
    Ok((groups.into_values().collect(), stats))
}

/// A reference's mesh path and placement, or `None` if it draws nothing.
fn resolve(
    lo: &LoadOrder,
    loc: fnv_esm::load_order::RecordLocation,
    stats: &mut AssemblyStats,
) -> fnv_esm::Result<Option<(String, Placement)>> {
    let (owner, rec) = lo.record_at(loc)?;
    let placed = Placed::parse(&rec, owner)?;
    if placed.deleted || placed.initially_disabled {
        stats.skipped_disabled += 1;
        return Ok(None);
    }
    let Some(base_id) = placed.base else {
        return Ok(None);
    };
    let Some((base_owner, base)) = lo.get(base_id)? else {
        return Ok(None);
    };
    if !has_model(base.record_type()) {
        stats.skipped_no_model += 1;
        return Ok(None);
    }
    let Some(path) = BaseObject::parse(&base, base_owner)?.mesh_path() else {
        stats.skipped_no_model += 1;
        return Ok(None);
    };
    let actor = matches!(rec.record_type(), RecordType::Achr | RecordType::Acre);
    Ok(Some((
        path,
        Placement::new(placed.position, placed.rotation, placed.scale, actor),
    )))
}

/// A light placed in a cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellLight {
    pub position: [f32; 3],
    /// How far it reaches, in game units.
    pub radius: f32,
    /// Linear colour, already scaled by the light's fade value.
    pub color: [f32; 3],
    /// The light record's flags (`fnv_records::light_flags`).
    pub flags: u32,
}

/// The lights placed in `cell` that are on: references to light records
/// (lamps and bare light sources alike), without those that are deleted,
/// start disabled, are marked "off by default", or have no reach. In
/// reference order.
pub fn cell_lights(
    lo: &LoadOrder,
    index: &CellIndex,
    cell: GlobalFormId,
) -> fnv_esm::Result<Vec<CellLight>> {
    let mut lights = Vec::new();
    for &(_, loc) in index.refs(cell) {
        let (owner, rec) = lo.record_at(loc)?;
        if rec.record_type() != RecordType::Refr {
            continue;
        }
        let placed = Placed::parse(&rec, owner)?;
        if placed.deleted || placed.initially_disabled {
            continue;
        }
        let Some((_, base)) = placed.base.map(|b| lo.get(b)).transpose()?.flatten() else {
            continue;
        };
        if base.record_type() != RecordType::Ligh {
            continue;
        }
        let light = fnv_records::Light::parse(&base)?;
        if light.radius == 0 || light.flags & fnv_records::light_flags::OFF_BY_DEFAULT != 0 {
            continue;
        }
        // Stored colours are sRGB bytes, like every colour in the records.
        let color = crate::sky::srgb_to_linear(light.color).map(|c| c * light.fade);
        lights.push(CellLight {
            position: placed.position,
            radius: light.radius as f32,
            color,
            flags: light.flags,
        });
    }
    Ok(lights)
}

/// Every visible static piece of geometry in `cell`, in world space.
/// References that start disabled are skipped, as the game shows them only
/// once a script enables them.
pub fn assemble(
    lo: &LoadOrder,
    index: &CellIndex,
    vfs: &Vfs,
    cache: &MeshCache,
    cell: GlobalFormId,
) -> fnv_esm::Result<(Vec<Batch>, AssemblyStats)> {
    let mut out = Vec::new();
    let mut stats = AssemblyStats::default();
    for &(_, loc) in index.refs(cell) {
        stats.references += 1;
        let Some((path, p)) = resolve(lo, loc, &mut stats)? else {
            continue;
        };
        let Some(mesh) = cache.get(vfs, &path, &mut stats) else {
            continue;
        };
        out.extend(mesh.iter().map(|b| place(b, &p)));
        stats.placed += 1;
    }
    Ok((out, stats))
}

/// Diffuse and normal map paths of a landscape texture (`LTEX` -> `TXST`
/// maps 0 and 1), relative to `textures\`.
pub fn land_texture_paths(lo: &LoadOrder, ltex: GlobalFormId) -> [Option<String>; 2] {
    let set = (|| {
        let (owner, rec) = lo.get(ltex).ok()??;
        let t = fnv_records::LandTexture::parse(&rec, owner).ok()?;
        let (owner, rec) = lo.get(t.texture_set?).ok()??;
        fnv_records::TextureSet::parse(&rec, owner).ok()
    })();
    set.map_or([None, None], |s| [s.maps[0].clone(), s.maps[1].clone()])
}
