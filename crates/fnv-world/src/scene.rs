//! Scene assembly: a cell's references, resolved to meshes and placed.

use crate::animated::AnimatedMesh;
use crate::transform::Placement;
use crate::CellIndex;
use fnv_esm::{GlobalFormId, LoadOrder, RecordType};
use fnv_nif::skin::{Skeleton, SkeletonPose};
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
    /// Editor markers (see [`is_marker`]): placed, but never drawn.
    pub skipped_markers: usize,
    /// Characters (`ACHR`) placed, each drawn from several meshes.
    pub actors: usize,
    pub missing_meshes: Vec<String>,
    pub broken_meshes: Vec<String>,
}

/// The game's built-in marker objects, by form ID in `FalloutNV.esm`
/// (the engine creates them if the file lacks them): door, travel, north,
/// divine, temple, map, horse, multi-bound, audio, audio buoy, COC
/// heading, radiation, X heading and X markers. All statics.
const MARKER_STATICS: [u32; 14] = [
    0x01, 0x02, 0x03, 0x05, 0x06, 0x10, 0x12, 0x15, 0x23, 0x24, 0x32, 0x33, 0x34, 0x3B,
];

/// The built-in prison marker, a door.
const PRISON_MARKER: u32 = 0x04;

/// Whether a base object is an editor marker, which the game places
/// (scripts and AI use their positions) but never shows: the built-in
/// marker statics and prison marker, activators whose model is
/// `EditorMarker.nif`, lights without a model, idle markers and texture
/// sets.
pub fn is_marker(id: GlobalFormId, kind: RecordType, model: Option<&str>) -> bool {
    let model = model.map(str::trim).unwrap_or("");
    match kind {
        RecordType::Stat => MARKER_STATICS.contains(&id.0),
        RecordType::Door => id.0 == PRISON_MARKER,
        RecordType::Acti => model.eq_ignore_ascii_case("EditorMarker.nif"),
        RecordType::Ligh => model.is_empty(),
        RecordType::Idlm | RecordType::Txst => true,
        _ => false,
    }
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
    /// Meshes with moving parts, split (see [`AnimatedMesh`]); `None` for
    /// one that has no clips moving geometry, or is missing or broken.
    animated: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<AnimatedMesh>>>>,
    /// Skeletons by path.
    skeletons: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<Skeleton>>>>,
    /// Skinned meshes posed at rest on a skeleton, by "mesh|skeleton".
    posed: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<Vec<Batch>>>>>,
    /// Skeletons posed by the standing idle, by skeleton path.
    idles: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<SkeletonPose>>>>,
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

    /// The mesh at `path` split into still and moving parts, if any of its
    /// clips moves geometry. Missing or broken meshes give `None` (the
    /// plain [`MeshCache::get`] reports them).
    pub fn get_animated(&self, vfs: &Vfs, path: &str) -> Option<std::sync::Arc<AnimatedMesh>> {
        let key = path.to_ascii_lowercase();
        let lock = || self.animated.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let loaded = vfs
            .read(&key)
            .ok()
            .flatten()
            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok())
            .and_then(AnimatedMesh::new)
            .map(std::sync::Arc::new);
        lock().entry(key).or_insert(loaded).clone()
    }

    /// The skeleton at `path`; `None` if it is missing or broken.
    pub fn skeleton(&self, vfs: &Vfs, path: &str) -> Option<std::sync::Arc<Skeleton>> {
        let key = path.to_ascii_lowercase();
        let lock = || self.skeletons.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let loaded = vfs
            .read(&key)
            .ok()
            .flatten()
            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok())
            .map(|nif| std::sync::Arc::new(Skeleton::new(&nif)));
        lock().entry(key).or_insert(loaded).clone()
    }

    /// The skeleton at `skeleton` in the first moment of the standing idle
    /// ([`crate::actor::IDLE`]); at rest if the animation is missing or
    /// broken.
    pub fn idle_pose(&self, vfs: &Vfs, skeleton: &str) -> Option<std::sync::Arc<SkeletonPose>> {
        let key = skeleton.to_ascii_lowercase();
        let lock = || self.idles.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let bones = self.skeleton(vfs, skeleton)?;
        let clip_file = vfs
            .read(crate::actor::IDLE)
            .ok()
            .flatten()
            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok());
        let pose = match &clip_file {
            Some(nif) => {
                let clips = nif.clips();
                let tracks: HashMap<String, fnv_nif::anim::Interpolator<'_>> = clips
                    .first()
                    .map(|c| {
                        c.tracks
                            .iter()
                            .map(|(node, i)| (node.to_ascii_lowercase(), *i))
                            .collect()
                    })
                    .unwrap_or_default();
                let start = clips.first().map_or(0.0, |c| c.start);
                let accum = clips
                    .first()
                    .and_then(|c| c.accum_root)
                    .map(str::to_ascii_lowercase);
                bones.pose(&|node| {
                    let node = node.to_ascii_lowercase();
                    if accum.as_ref() == Some(&node) {
                        // Its motion moves the character, not the body.
                        return Some(fnv_nif::anim::Pose {
                            translation: Some([0.0; 3]),
                            rotation: Some(fnv_nif::Xf::IDENTITY.m),
                            scale: Some(1.0),
                        });
                    }
                    tracks.get(&node).map(|i| nif.sample(*i, start))
                })
            }
            None => bones.pose(&|_| None),
        };
        let loaded = Some(std::sync::Arc::new(pose));
        lock().entry(key).or_insert(loaded).clone()
    }

    /// A character's part posed on the skeleton at `skeleton` in the
    /// first moment of the standing idle: skinned batches by their bones,
    /// a head part's unskinned batches hung from the head bone (see
    /// [`crate::actor`]), and of a hair model's two versions the one for
    /// `hat`. Batches that name a bone the skeleton lacks stay as stored.
    /// The same for every character on that skeleton, so they share it.
    pub fn get_posed(
        &self,
        vfs: &Vfs,
        part: &crate::actor::Part,
        skeleton: &str,
        hat: bool,
        stats: &mut AssemblyStats,
    ) -> Option<std::sync::Arc<Vec<Batch>>> {
        let key =
            format!("{}|{}|{}|{}", part.path, skeleton, part.on_head, hat).to_ascii_lowercase();
        let lock = || self.posed.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let mesh = self.get(vfs, &part.path, stats)?;
        let bones = self.skeleton(vfs, skeleton);
        let pose = self.idle_pose(vfs, skeleton);
        let root = part
            .on_head
            .then(|| vfs.read(&part.path).ok().flatten())
            .flatten()
            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok())
            .map(|nif| crate::actor::root_rotation(&nif));
        let head = bones.as_ref().zip(pose.as_ref()).and_then(|(s, pose)| {
            let rest = s.bone(crate::actor::HEAD_BONE)?;
            let now = s.posed_bone(crate::actor::HEAD_BONE, pose)?;
            Some(crate::actor::head_frame(
                &rest,
                &now,
                &root.unwrap_or(fnv_nif::Xf::IDENTITY),
            ))
        });
        let unwanted = if hat { "nohat" } else { "hat" };
        let loaded = std::sync::Arc::new(
            mesh.iter()
                .filter(|b| !(part.on_head && b.name.eq_ignore_ascii_case(unwanted)))
                .map(|b| match (&b.skin, head) {
                    (Some(skin), _) => bones
                        .as_ref()
                        .zip(pose.as_ref())
                        .and_then(|(s, pose)| s.bind_posed(skin, pose))
                        .and_then(|bound| fnv_nif::skin::posed(b, &bound))
                        .unwrap_or_else(|| b.clone()),
                    (None, Some(head)) if part.on_head => fnv_nif::skin::moved(b, &head),
                    (None, _) => b.clone(),
                })
                .collect::<Vec<_>>(),
        );
        lock().entry(key).or_insert(Some(loaded)).clone()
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
    let scene = assemble_cell(lo, index, vfs, cache, cell)?;
    Ok((scene.groups, scene.stats))
}

/// A placed door whose leaf can swing: which group and placement draws
/// each moving part.
#[derive(Debug, Clone)]
pub struct Animated {
    pub reference: GlobalFormId,
    pub mesh: std::sync::Arc<AnimatedMesh>,
    /// Where the reference stands.
    pub placement: Placement,
    /// For each of the mesh's moving parts: (index into
    /// [`CellScene::groups`], index into that group's placements).
    pub parts: Vec<(usize, usize)>,
}

/// A cell ready to draw: meshes with their placements, and the placed
/// objects among them that move.
pub struct CellScene {
    pub groups: Vec<Instanced>,
    pub animated: Vec<Animated>,
    pub stats: AssemblyStats,
}

/// As [`assemble_instanced`], and doors whose meshes have an `Open` clip
/// are drawn as their still part plus one placement per moving part (at
/// rest, closed), listed in [`CellScene::animated`] so they can be moved.
pub fn assemble_cell(
    lo: &LoadOrder,
    index: &CellIndex,
    vfs: &Vfs,
    cache: &MeshCache,
    cell: GlobalFormId,
) -> fnv_esm::Result<CellScene> {
    let mut groups: std::collections::BTreeMap<String, Instanced> =
        std::collections::BTreeMap::new();
    let mut stats = AssemblyStats::default();
    // (reference, mesh, placement, (group key, placement index) per part)
    let mut animated = Vec::new();
    let mut add = |key: String, path: &str, batches, placement| {
        let group = groups.entry(key).or_insert_with(|| Instanced {
            path: path.to_ascii_lowercase(),
            batches,
            placements: Vec::new(),
        });
        group.placements.push(placement);
        group.placements.len() - 1
    };
    for &(reference, loc) in index.refs(cell) {
        stats.references += 1;
        if let Some((look, placement)) = resolve_actor(lo, loc, &mut stats)? {
            let skeleton = look.skeleton.to_ascii_lowercase();
            for part in &look.parts {
                let path = part.path.to_ascii_lowercase();
                if let Some(mesh) = cache.get_posed(vfs, part, &skeleton, look.hat(), &mut stats) {
                    let key = format!("{path}|{skeleton}|{}|{}", part.on_head, look.hat());
                    add(key, &path, mesh, placement);
                }
            }
            stats.actors += 1;
            continue;
        }
        let Some(found) = resolve(lo, loc, &mut stats)? else {
            continue;
        };
        let path = found.path.to_ascii_lowercase();
        let doors = found.kind == RecordType::Door;
        if let Some(mesh) = doors
            .then(|| cache.get_animated(vfs, &path))
            .flatten()
            .filter(|m| m.has_clip("Open"))
        {
            add(
                format!("{path}|still"),
                &path,
                mesh.still.clone(),
                found.placement,
            );
            let rest = mesh.pose(None, 0.0);
            let parts = mesh
                .parts
                .iter()
                .zip(&rest)
                .enumerate()
                .map(|(i, (batches, xf))| {
                    let key = format!("{path}|{i}");
                    let at = add(
                        key.clone(),
                        &path,
                        batches.clone(),
                        found.placement.then(xf),
                    );
                    (key, at)
                })
                .collect::<Vec<_>>();
            animated.push((reference, mesh, found.placement, parts));
            stats.placed += 1;
            continue;
        }
        let Some(mesh) = cache.get(vfs, &path, &mut stats) else {
            continue;
        };
        add(path.clone(), &path, mesh, found.placement);
        stats.placed += 1;
    }
    let keys: Vec<&String> = groups.keys().collect();
    let group_of = |key: &String| keys.binary_search(&key).unwrap_or(0);
    let animated = animated
        .into_iter()
        .map(|(reference, mesh, placement, parts)| Animated {
            reference,
            mesh,
            placement,
            parts: parts.iter().map(|(k, at)| (group_of(k), *at)).collect(),
        })
        .collect();
    Ok(CellScene {
        groups: groups.into_values().collect(),
        animated,
        stats,
    })
}

/// What a reference draws.
struct Resolved {
    path: String,
    placement: Placement,
    /// The base object's record type.
    kind: RecordType,
}

/// A reference's mesh path and placement, or `None` if it draws nothing.
fn resolve(
    lo: &LoadOrder,
    loc: fnv_esm::load_order::RecordLocation,
    stats: &mut AssemblyStats,
) -> fnv_esm::Result<Option<Resolved>> {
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
    let object = BaseObject::parse(&base, base_owner)?;
    if is_marker(base_id, base.record_type(), object.model.as_deref()) {
        stats.skipped_markers += 1;
        return Ok(None);
    }
    let Some(path) = object.mesh_path() else {
        stats.skipped_no_model += 1;
        return Ok(None);
    };
    let actor = matches!(rec.record_type(), RecordType::Achr | RecordType::Acre);
    Ok(Some(Resolved {
        path,
        placement: Placement::new(placed.position, placed.rotation, placed.scale, actor),
        kind: base.record_type(),
    }))
}

/// A placed character's appearance and placement (its height on top of
/// the reference's scale), or `None` if the reference is not a placed
/// character (`ACHR`) or draws nothing.
fn resolve_actor(
    lo: &LoadOrder,
    loc: fnv_esm::load_order::RecordLocation,
    stats: &mut AssemblyStats,
) -> fnv_esm::Result<Option<(crate::actor::Appearance, Placement)>> {
    let (owner, rec) = lo.record_at(loc)?;
    if rec.record_type() != RecordType::Achr {
        return Ok(None);
    }
    let placed = Placed::parse(&rec, owner)?;
    let Some(base) = placed.base else {
        return Ok(None);
    };
    if placed.deleted || placed.initially_disabled {
        stats.skipped_disabled += 1;
        return Ok(None);
    }
    let Some(look) = crate::actor::appearance(lo, base)? else {
        return Ok(None);
    };
    let placement = Placement::new(
        placed.position,
        placed.rotation,
        placed.scale * look.height,
        true,
    );
    Ok(Some((look, placement)))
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
        let Some(found) = resolve(lo, loc, &mut stats)? else {
            continue;
        };
        let Some(mesh) = cache.get(vfs, &found.path, &mut stats) else {
            continue;
        };
        out.extend(mesh.iter().map(|b| place(b, &found.placement)));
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
