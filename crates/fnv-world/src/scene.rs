//! Scene assembly: a cell's references, resolved to meshes and placed.

use crate::animated::AnimatedMesh;
use crate::transform::Placement;
use crate::CellIndex;
use fnv_esm::{GlobalFormId, LoadOrder, RecordType};
use fnv_nif::skin::Skeleton;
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
    /// Animation files by path.
    animations: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<fnv_nif::Nif>>>>,
    /// The skinned-mesh physics fallback list, once read.
    default_bbps: std::sync::OnceLock<Option<fnv_physics::smp::DefaultBbps>>,
    /// Characters' meshes split for drawing, by "mesh|on head|hat".
    character_parts: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<CharacterPart>>>>,
}

/// A character's mesh split for drawing: what each character draws as its
/// own (skinned shapes, posed every frame, and other shapes), and the
/// unskinned shapes that hang from the head bone, shared by everyone
/// wearing it.
#[derive(Debug)]
pub struct CharacterPart {
    pub body: std::sync::Arc<Vec<Batch>>,
    pub head: std::sync::Arc<Vec<Batch>>,
    /// The mesh's root rotation (see [`crate::actor::head_frame`]).
    pub root: fnv_nif::Xf,
    /// Its skinned-mesh physics, if its root links a physics file
    /// ([`crate::actor::PHYSICS_NOTE`]) that reads.
    pub physics: Option<std::sync::Arc<fnv_physics::smp::System>>,
    /// The mesh's named nodes, for the bones it brings that a skeleton
    /// lacks ([`Skeleton::merged`]).
    pub nodes: Vec<(String, Option<String>, fnv_nif::Transform)>,
}

/// A physics file named by a mesh: looked up in the Data folder (the path
/// may start with `Data\`). `None` if missing or not a physics system.
fn physics_file(vfs: &Vfs, path: &str) -> Option<fnv_physics::smp::System> {
    let lower = path.trim().to_ascii_lowercase();
    let in_data = lower
        .strip_prefix("data\\")
        .or_else(|| lower.strip_prefix("data/"))
        .unwrap_or(&lower);
    let bytes = vfs.read(in_data).ok().flatten()?;
    fnv_physics::smp::parse(&bytes).ok()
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

    /// The animation file at `path`; `None` if missing or broken.
    pub fn animation(&self, vfs: &Vfs, path: &str) -> Option<std::sync::Arc<fnv_nif::Nif>> {
        let key = path.to_ascii_lowercase();
        let lock = || self.animations.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let loaded = vfs
            .read(&key)
            .ok()
            .flatten()
            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok())
            .map(std::sync::Arc::new);
        lock().entry(key).or_insert(loaded).clone()
    }

    /// A character's part split for drawing ([`CharacterPart`]), with of a
    /// hair model's two versions the one for `hat`.
    pub fn character_part(
        &self,
        vfs: &Vfs,
        part: &crate::actor::Part,
        hat: bool,
        stats: &mut AssemblyStats,
    ) -> Option<std::sync::Arc<CharacterPart>> {
        let key = format!("{}|{}|{}", part.path, part.on_head, hat).to_ascii_lowercase();
        let lock = || {
            self.character_parts
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        };
        if let Some(hit) = lock().get(&key) {
            return hit.clone();
        }
        let mesh = self.get(vfs, &part.path, stats)?;
        let unwanted = if hat { "nohat" } else { "hat" };
        let (head, body): (Vec<Batch>, Vec<Batch>) = mesh
            .iter()
            .filter(|b| !(part.on_head && b.name.eq_ignore_ascii_case(unwanted)))
            .cloned()
            .partition(|b| part.on_head && b.skin.is_none());
        let nif = vfs
            .read(&part.path)
            .ok()
            .flatten()
            .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok());
        let root = match (&nif, part.on_head) {
            (Some(nif), true) => crate::actor::root_rotation(nif),
            _ => fnv_nif::Xf::IDENTITY,
        };
        // The mesh's own link, or else the fallback list by shape name.
        let linked = nif
            .as_ref()
            .and_then(|n| n.root_string(crate::actor::PHYSICS_NOTE))
            .filter(|p| !p.trim().is_empty())
            .map(str::to_string);
        let fallback = || {
            let list = self.default_bbps.get_or_init(|| {
                fnv_physics::smp::DEFAULT_BBPS.iter().find_map(|path| {
                    let bytes = vfs.read(path).ok().flatten()?;
                    fnv_physics::smp::DefaultBbps::parse(&bytes).ok()
                })
            });
            list.as_ref()?
                .file_for(mesh.iter().map(|b| b.name.as_str()))
                .map(str::to_string)
        };
        let physics = linked
            .or_else(fallback)
            .and_then(|p| physics_file(vfs, &p))
            .map(std::sync::Arc::new);
        let nodes = nif.as_ref().map(Skeleton::nodes_of).unwrap_or_default();
        let loaded = std::sync::Arc::new(CharacterPart {
            body: std::sync::Arc::new(body),
            head: std::sync::Arc::new(head),
            root,
            physics,
            nodes,
        });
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
    /// It is placed open (its leaf drawn at rest until the viewer swings
    /// it open).
    pub open: bool,
}

/// A cell ready to draw: meshes with their placements, and the placed
/// objects among them that move.
pub struct CellScene {
    pub groups: Vec<Instanced>,
    pub animated: Vec<Animated>,
    pub characters: Vec<Character>,
    /// Where every drawn reference is: for enabling and disabling.
    pub references: Vec<Placements>,
    pub stats: AssemblyStats,
}

/// The placements that draw one reference, so a script enabling or
/// disabling it can show or hide it.
#[derive(Debug, Clone, PartialEq)]
pub struct Placements {
    pub reference: GlobalFormId,
    /// (index into [`CellScene::groups`], placement index in it).
    pub instances: Vec<(usize, usize)>,
    /// It starts disabled: drawn only once a script enables it.
    pub disabled: bool,
}

/// A placed character, drawn from groups of its cell's scene: its own
/// groups of skinned (and other) shapes, which are posed by moving their
/// vertices (each has one placement, the character's), and placements in
/// shared groups for the shapes that hang from its head bone, which move
/// with the head.
#[derive(Debug, Clone)]
pub struct Character {
    pub reference: GlobalFormId,
    pub placement: Placement,
    pub skeleton: std::sync::Arc<Skeleton>,
    /// The animation it plays (the standing idle for now), bound to its
    /// skeleton.
    pub clip: Option<std::sync::Arc<crate::actor::BoundClip>>,
    /// Its own groups: (index into [`CellScene::groups`], the batches).
    pub body: Vec<(usize, std::sync::Arc<Vec<Batch>>)>,
    /// Head-bone shapes: (group, placement index in it, mesh root
    /// rotation).
    pub head: Vec<(usize, usize, fnv_nif::Xf)>,
    /// The skinned-mesh physics of what it wears.
    pub physics: Vec<std::sync::Arc<fnv_physics::smp::System>>,
}

impl Character {
    /// Where its head-bone shapes go, in the world, with the skeleton in
    /// `pose`: one transform per entry of [`Character::head`].
    pub fn head_placements<'s>(
        &'s self,
        pose: &fnv_nif::skin::SkeletonPose,
    ) -> impl Iterator<Item = Placement> + 's {
        let rest = self.skeleton.bone(crate::actor::HEAD_BONE);
        let now = self.skeleton.posed_bone(crate::actor::HEAD_BONE, pose);
        self.head
            .iter()
            .map(move |(_, _, root)| match rest.zip(now) {
                Some((rest, now)) => self
                    .placement
                    .then(&crate::actor::head_frame(&rest, &now, root)),
                None => self.placement.then(&fnv_nif::Xf::IDENTITY),
            })
    }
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
    let mut characters = Vec::new();
    // Per reference: the placements it was given, and whether it starts
    // disabled.
    let mut placed_refs: Vec<(GlobalFormId, Vec<GroupSlot>, bool)> = Vec::new();
    let mut parts_of: Vec<(String, usize)> = Vec::new();
    let mut add =
        |key: String, path: &str, batches, placement, parts: &mut Vec<(String, usize)>| {
            let group = groups.entry(key.clone()).or_insert_with(|| Instanced {
                path: path.to_ascii_lowercase(),
                batches,
                placements: Vec::new(),
            });
            group.placements.push(placement);
            let at = group.placements.len() - 1;
            parts.push((key, at));
            at
        };
    for &(reference, loc) in index.refs(cell) {
        stats.references += 1;
        if !parts_of.is_empty() {
            parts_of.clear();
        }
        if let Some((look, placement, disabled)) = resolve_actor(lo, loc, &mut stats)? {
            let Some(mut skeleton) = cache.skeleton(vfs, &look.skeleton) else {
                stats
                    .missing_meshes
                    .push(look.skeleton.to_ascii_lowercase());
                continue;
            };
            let animation = cache.animation(vfs, crate::actor::IDLE);
            let mut body = Vec::new();
            let mut head = Vec::new();
            let mut physics = Vec::new();
            for part in &look.parts {
                let path = part.path.to_ascii_lowercase();
                let Some(split) = cache.character_part(vfs, part, look.hat(), &mut stats) else {
                    continue;
                };
                physics.extend(split.physics.clone());
                // Bones the item brings join this character's skeleton.
                if let Some(worn) = skeleton.merged(&split.nodes) {
                    skeleton = std::sync::Arc::new(worn);
                }
                if !split.body.is_empty() {
                    let key = format!("{path}|{}|{reference:?}", look.hat());
                    add(
                        key.clone(),
                        &path,
                        split.body.clone(),
                        placement,
                        &mut parts_of,
                    );
                    body.push((key, split.body.clone()));
                }
                if !split.head.is_empty() {
                    let key = format!("{path}|{}|head", look.hat());
                    let at = add(
                        key.clone(),
                        &path,
                        split.head.clone(),
                        placement,
                        &mut parts_of,
                    );
                    head.push((key, at, split.root));
                }
            }
            characters.push((
                reference, placement, skeleton, animation, body, head, physics,
            ));
            placed_refs.push((reference, std::mem::take(&mut parts_of), disabled));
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
                &mut parts_of,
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
                        &mut parts_of,
                    );
                    (key, at)
                })
                .collect::<Vec<_>>();
            animated.push((reference, mesh, found.placement, parts, found.open));
            placed_refs.push((reference, std::mem::take(&mut parts_of), found.disabled));
            stats.placed += 1;
            continue;
        }
        let Some(mesh) = cache.get(vfs, &path, &mut stats) else {
            continue;
        };
        add(path.clone(), &path, mesh, found.placement, &mut parts_of);
        placed_refs.push((reference, std::mem::take(&mut parts_of), found.disabled));
        stats.placed += 1;
    }
    let keys: Vec<&String> = groups.keys().collect();
    let group_of = |key: &String| keys.binary_search(&key).unwrap_or(0);
    let animated = animated
        .into_iter()
        .map(|(reference, mesh, placement, parts, open)| Animated {
            reference,
            mesh,
            placement,
            open,
            parts: parts.iter().map(|(k, at)| (group_of(k), *at)).collect(),
        })
        .collect();
    let mut head_start = Vec::new();
    let characters: Vec<Character> = characters
        .into_iter()
        .map(
            |(reference, placement, skeleton, animation, body, head, physics)| {
                let clip = animation
                    .and_then(|a| crate::actor::BoundClip::new(&skeleton, a))
                    .map(std::sync::Arc::new);
                let character = Character {
                    reference,
                    placement,
                    skeleton,
                    clip,
                    body: body
                        .into_iter()
                        .map(|(k, batches)| (group_of(&k), batches))
                        .collect(),
                    head: head
                        .into_iter()
                        .map(|(k, at, root)| (group_of(&k), at, root))
                        .collect(),
                    physics,
                };
                // Head shapes start where the animation's first moment
                // puts the head.
                let mut pose = fnv_nif::skin::SkeletonPose::default();
                match &character.clip {
                    Some(clip) => clip.pose_into(&character.skeleton, 0.0, &mut pose),
                    None => character.skeleton.pose_into(&mut |_| None, &mut pose),
                }
                for (&(g, at, _), xf) in character.head.iter().zip(character.head_placements(&pose))
                {
                    head_start.push((g, at, xf));
                }
                character
            },
        )
        .collect();
    let references = placed_refs
        .into_iter()
        .map(|(reference, parts, disabled)| Placements {
            reference,
            instances: parts.iter().map(|(k, at)| (group_of(k), *at)).collect(),
            disabled,
        })
        .collect::<Vec<_>>();
    let mut groups: Vec<Instanced> = groups.into_values().collect();
    for (g, at, xf) in head_start {
        if let Some(slot) = groups.get_mut(g).and_then(|g| g.placements.get_mut(at)) {
            *slot = xf;
        }
    }
    Ok(CellScene {
        groups,
        animated,
        characters,
        references,
        stats,
    })
}

/// A placement in a group being built: (group key, placement index).
type GroupSlot = (String, usize);

/// What a reference draws.
struct Resolved {
    path: String,
    placement: Placement,
    /// The base object's record type.
    kind: RecordType,
    /// It starts disabled (a script may enable it).
    disabled: bool,
    /// It is placed open (`XACT` open flag).
    open: bool,
}

/// A reference's mesh path and placement, or `None` if it draws nothing.
fn resolve(
    lo: &LoadOrder,
    loc: fnv_esm::load_order::RecordLocation,
    stats: &mut AssemblyStats,
) -> fnv_esm::Result<Option<Resolved>> {
    let (owner, rec) = lo.record_at(loc)?;
    let placed = Placed::parse(&rec, owner)?;
    if placed.deleted {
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
    stats.skipped_disabled += placed.initially_disabled as usize;
    Ok(Some(Resolved {
        path,
        placement: Placement::new(placed.position, placed.rotation, placed.scale, actor),
        kind: base.record_type(),
        disabled: placed.initially_disabled,
        open: placed.action_flags & 4 != 0,
    }))
}

/// A placed character's appearance, placement (its height on top of the
/// reference's scale) and whether it starts disabled, or `None` if the
/// reference is not a placed character (`ACHR`) or draws nothing.
fn resolve_actor(
    lo: &LoadOrder,
    loc: fnv_esm::load_order::RecordLocation,
    stats: &mut AssemblyStats,
) -> fnv_esm::Result<Option<(crate::actor::Appearance, Placement, bool)>> {
    let (owner, rec) = lo.record_at(loc)?;
    if rec.record_type() != RecordType::Achr {
        return Ok(None);
    }
    let placed = Placed::parse(&rec, owner)?;
    let Some(base) = placed.base else {
        return Ok(None);
    };
    if placed.deleted {
        return Ok(None);
    }
    let Some(look) = crate::actor::appearance(lo, base)? else {
        return Ok(None);
    };
    stats.skipped_disabled += placed.initially_disabled as usize;
    let placement = Placement::new(
        placed.position,
        placed.rotation,
        placed.scale * look.height,
        true,
    );
    Ok(Some((look, placement, placed.initially_disabled)))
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
        let Some(found) = resolve(lo, loc, &mut stats)?.filter(|f| !f.disabled) else {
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
