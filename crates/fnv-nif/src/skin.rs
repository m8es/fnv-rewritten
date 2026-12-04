//! Skinning: how a mesh bends with a skeleton (people, creatures, some
//! clutter).
//!
//! A skinned shape points to an `NiSkinInstance` (Bethesda's
//! `BSDismemberSkinInstance` adds the body part of each partition, used
//! for dismemberment and for what armour hides). The instance names the
//! skeleton's root and the bone nodes, and links to:
//!
//! * `NiSkinData`: the transform from the mesh to the skeleton's space
//!   (its "skin transform"), then for every bone the transform from the
//!   skin's space into the bone's space at rest, a bounding sphere, and
//!   the vertices it moves with their weights;
//! * `NiSkinPartition`: the mesh cut into partitions that each use few
//!   enough bones for one draw: for each, the bones it uses (indices into
//!   the instance's bones), the vertices it takes from the shape (a map),
//!   up to four weights and bone indices (into its own bone list) per
//!   vertex, and its triangles (as strips or a list).
//!
//! Layouts are those of file version 20.2.0.7, Bethesda stream 34.

use crate::mesh::Xf;
use crate::{Block, Nif, Reader, Result, Transform};

/// `NiSkinInstance` / `BSDismemberSkinInstance`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinInstance {
    pub data: Option<u32>,
    pub partition: Option<u32>,
    pub skeleton_root: Option<u32>,
    /// Bone nodes, by block index.
    pub bones: Vec<u32>,
    /// `BSDismemberSkinInstance`: per partition, (flags, body part).
    pub body_parts: Vec<(u16, u16)>,
}

/// One bone's rest transform and the vertices it moves.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinBone {
    /// From the skin's space to the bone's space at rest.
    pub transform: Transform,
    /// Bounding sphere centre and radius, in the bone's space.
    pub sphere: [f32; 4],
    /// (vertex index, weight).
    pub weights: Vec<(u16, f32)>,
}

/// `NiSkinData`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinData {
    /// From the mesh's space to the skin's space.
    pub transform: Transform,
    pub bones: Vec<SkinBone>,
}

/// One partition of a skinned mesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Partition {
    /// Bones it uses, as indices into the instance's bones.
    pub bones: Vec<u16>,
    /// For each of its vertices, the shape's vertex it is.
    pub vertex_map: Vec<u16>,
    /// Per vertex, `weights_per_vertex` weights.
    pub weights: Vec<f32>,
    /// Per vertex, `weights_per_vertex` indices into `bones`.
    pub bone_indices: Vec<u8>,
    pub weights_per_vertex: u16,
    /// Triangles over its own vertices (strips are converted).
    pub triangles: Vec<[u16; 3]>,
}

fn transform(r: &mut Reader) -> Result<Transform> {
    let rotation = r.mat3()?;
    let translation = r.vec3()?;
    let scale = r.f32()?;
    Ok(Transform {
        translation,
        rotation,
        scale,
    })
}

/// Body part numbers of dismemberment caps: 100–199 cap the severed limb,
/// 200–299 cap the body where it was cut off (in the game's files: "limb
/// caps", "body caps", "meat" shapes at the neck and head).
const CAPS: std::ops::Range<u16> = 100..300;

impl SkinInstance {
    /// Whether the shape is only dismemberment caps, which the game shows
    /// once a limb is cut off and never on an intact body.
    pub fn is_cap(&self) -> bool {
        !self.body_parts.is_empty()
            && self
                .body_parts
                .iter()
                .all(|&(_, part)| CAPS.contains(&part))
    }

    pub(crate) fn parse(r: &mut Reader, dismember: bool) -> Result<Self> {
        let data = r.link()?;
        let partition = r.link()?;
        let skeleton_root = r.link()?;
        let bones = r.links()?;
        let body_parts = if dismember {
            let n = r.u32()? as usize;
            r.vec_of(n, |r| Ok((r.u16()?, r.u16()?)))?
        } else {
            Vec::new()
        };
        Ok(Self {
            data,
            partition,
            skeleton_root,
            bones,
            body_parts,
        })
    }
}

impl SkinData {
    pub(crate) fn parse(r: &mut Reader) -> Result<Self> {
        let skin = transform(r)?;
        let n = r.u32()? as usize;
        let has_weights = r.u8()? != 0;
        let bones = r.vec_of(n, |r| {
            let transform = transform(r)?;
            let sphere = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            let count = r.u16()? as usize;
            let weights = if has_weights {
                r.vec_of(count, |r| Ok((r.u16()?, r.f32()?)))?
            } else {
                Vec::new()
            };
            Ok(SkinBone {
                transform,
                sphere,
                weights,
            })
        })?;
        Ok(Self {
            transform: skin,
            bones,
        })
    }
}

/// `NiSkinPartition`.
pub(crate) fn parse_partitions(r: &mut Reader) -> Result<Vec<Partition>> {
    let n = r.u32()? as usize;
    r.vec_of(n, |r| {
        let vertices = r.u16()? as usize;
        let triangles = r.u16()? as usize;
        let bones = r.u16()? as usize;
        let strips = r.u16()? as usize;
        let per_vertex = r.u16()?;
        let mut p = Partition {
            weights_per_vertex: per_vertex,
            ..Default::default()
        };
        p.bones = r.vec_of(bones, |r| r.u16())?;
        if r.u8()? != 0 {
            p.vertex_map = r.vec_of(vertices, |r| r.u16())?;
        }
        let per_vertex = per_vertex as usize;
        if r.u8()? != 0 {
            p.weights = r.vec_of(vertices.saturating_mul(per_vertex), |r| r.f32())?;
        }
        let lengths = r.vec_of(strips, |r| r.u16())?;
        if r.u8()? != 0 {
            if strips != 0 {
                for len in lengths {
                    let strip = r.vec_of(len as usize, |r| r.u16())?;
                    p.triangles.extend(crate::strip_to_triangles(&strip));
                }
            } else {
                p.triangles = r.vec_of(triangles, |r| Ok([r.u16()?, r.u16()?, r.u16()?]))?;
            }
        }
        if r.u8()? != 0 {
            p.bone_indices = r.vec_of(vertices.saturating_mul(per_vertex), |r| r.u8())?;
        }
        Ok(p)
    })
}

/// How a flattened skinned batch follows a skeleton: each vertex is
/// `Σ weight · bone_world[i] · offsets[i] · position`, with `bone_world`
/// the bone's transform in the model's space (from the skeleton's pose).
#[derive(Debug, Clone, PartialEq)]
pub struct SkinBinding {
    /// The bones, by node name, as the skeleton names them.
    pub bones: Vec<String>,
    /// From the batch's (flattened) space to each bone's space at rest.
    pub offsets: Vec<Xf>,
    /// Up to four bones per vertex (indices into `bones`).
    pub indices: Vec<[u8; 4]>,
    /// Their weights, summing to 1 (all zero for a vertex no bone moves).
    pub weights: Vec<[f32; 4]>,
}

/// The binding of a skinned shape whose skin instance is block `skin`,
/// flattened with `placed` (its node chain), with `vertices` vertices.
/// Each vertex keeps its four heaviest bones. `None` if the blocks are
/// missing or name more than 256 bones.
pub fn binding(nif: &Nif, skin: u32, placed: &Xf, vertices: usize) -> Option<SkinBinding> {
    let Some(Block::SkinInstance(instance)) = nif.block(skin) else {
        return None;
    };
    let Some(Block::SkinData(data)) = instance.data.and_then(|d| nif.block(d)) else {
        return None;
    };
    if instance.bones.len() > 256 || data.bones.len() != instance.bones.len() {
        return None;
    }
    let bones = instance
        .bones
        .iter()
        .map(|&b| match nif.block(b) {
            Some(Block::Node(n)) => nif.string(n.av.net.name).unwrap_or_default().to_string(),
            _ => String::new(),
        })
        .collect();
    // Vertices are stored in the skin's space and each bone's transform
    // takes them from there into the bone's space; the skin transform
    // (from the skeleton root's parent into the skin's space) only says
    // where the shape stands when not posed.
    let unplace = placed.inverse();
    let offsets = data
        .bones
        .iter()
        .map(|b| Xf::of(&b.transform).then(&unplace))
        .collect();
    let mut all: Vec<Vec<(u8, f32)>> = vec![Vec::new(); vertices];
    for (i, bone) in data.bones.iter().enumerate() {
        for &(v, w) in &bone.weights {
            if let Some(slot) = all.get_mut(v as usize) {
                slot.push((i as u8, w));
            }
        }
    }
    let mut indices = Vec::with_capacity(vertices);
    let mut weights = Vec::with_capacity(vertices);
    for mut list in all {
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        list.truncate(4);
        let total: f32 = list.iter().map(|x| x.1).sum();
        let mut idx = [0u8; 4];
        let mut wts = [0.0f32; 4];
        for (k, (i, w)) in list.into_iter().enumerate() {
            idx[k] = i;
            wts[k] = if total > 0.0 { w / total } else { 0.0 };
        }
        indices.push(idx);
        weights.push(wts);
    }
    Some(SkinBinding {
        bones,
        offsets,
        indices,
        weights,
    })
}

/// Every node's transform in the model's space at rest (the root's own
/// transform ignored, as when the model is placed), by block index;
/// `None` for blocks that are not nodes reachable from a root.
pub fn node_rest(nif: &Nif) -> Vec<Option<Xf>> {
    let mut out = vec![None; nif.blocks.len()];
    let mut stack: Vec<(u32, Xf, bool)> =
        nif.roots.iter().map(|&r| (r, Xf::IDENTITY, true)).collect();
    while let Some((index, parent, root)) = stack.pop() {
        let Some(Block::Node(n)) = nif.block(index) else {
            continue;
        };
        let Some(slot) = out.get_mut(index as usize) else {
            continue;
        };
        if slot.is_some() {
            continue;
        }
        let xf = if root {
            parent
        } else {
            parent.then_local(&n.av.transform)
        };
        *slot = Some(xf);
        for &c in &n.children {
            stack.push((c, xf, false));
        }
    }
    out
}

/// A skeleton: its bone nodes by name with their transforms in the
/// model's space at rest (`characters\_male\skeleton.nif` for people).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Skeleton {
    /// (lowercase name, rest transform), sorted by name.
    bones: Vec<(String, Xf)>,
}

impl Skeleton {
    /// Every named node of a skeleton file.
    pub fn new(nif: &Nif) -> Self {
        let rest = node_rest(nif);
        let mut bones: Vec<(String, Xf)> = nif
            .blocks
            .iter()
            .zip(&rest)
            .filter_map(|(b, xf)| match (b, xf) {
                (Block::Node(n), Some(xf)) => {
                    let name = nif.string(n.av.net.name)?;
                    (!name.is_empty()).then(|| (name.to_ascii_lowercase(), *xf))
                }
                _ => None,
            })
            .collect();
        bones.sort_by(|a, b| a.0.cmp(&b.0));
        bones.dedup_by(|a, b| a.0 == b.0);
        Self { bones }
    }

    /// A bone's rest transform, by name (case ignored).
    pub fn bone(&self, name: &str) -> Option<Xf> {
        let name = name.to_ascii_lowercase();
        self.bones
            .binary_search_by(|b| b.0.as_str().cmp(&name))
            .ok()
            .map(|i| self.bones[i].1)
    }

    /// The rest transforms of a binding's bones, in its order; `None` if
    /// the skeleton lacks one.
    pub fn bind(&self, binding: &SkinBinding) -> Option<Vec<Xf>> {
        binding.bones.iter().map(|b| self.bone(b)).collect()
    }

    pub fn len(&self) -> usize {
        self.bones.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }
}

/// A skinned batch posed on the CPU: `bones` are the transforms of its
/// binding's bones in the model's space (in the binding's order, as
/// [`Skeleton::bind`] gives them at rest). Each vertex is carried by the
/// weighted sum of its bones' transforms (linear blending, as the game's
/// skinning shaders do); a vertex no bone moves stays where it is. `None`
/// for a batch without a binding or with the wrong number of bones.
///
/// For posing a few things once (a character standing at rest); moving
/// characters are posed on the GPU every frame.
pub fn posed(batch: &crate::Batch, bones: &[Xf]) -> Option<crate::Batch> {
    let skin = batch.skin.as_ref()?;
    if bones.len() != skin.offsets.len() {
        return None;
    }
    let palette: Vec<Xf> = bones
        .iter()
        .zip(&skin.offsets)
        .map(|(bone, offset)| bone.then(offset))
        .collect();
    let mut out = batch.clone();
    let vertices = out.positions.len();
    for v in 0..vertices {
        let (Some(idx), Some(wts)) = (skin.indices.get(v), skin.weights.get(v)) else {
            continue;
        };
        let mut blend = Xf {
            m: [[0.0; 3]; 3],
            t: [0.0; 3],
        };
        let mut total = 0.0;
        for (&i, &w) in idx.iter().zip(wts) {
            let Some(p) = palette.get(i as usize).filter(|_| w > 0.0) else {
                continue;
            };
            total += w;
            for r in 0..3 {
                for c in 0..3 {
                    blend.m[r][c] += w * p.m[r][c];
                }
                blend.t[r] += w * p.t[r];
            }
        }
        if total <= 0.0 {
            continue;
        }
        let pos = &mut out.positions[v];
        *pos = blend.point(*pos);
        for list in [&mut out.normals, &mut out.tangents, &mut out.bitangents] {
            if let Some(d) = list.get_mut(v) {
                *d = blend.dir(*d);
            }
        }
    }
    Some(out)
}

/// A batch carried whole by one transform (a rigid part hung from a bone).
pub fn moved(batch: &crate::Batch, xf: &Xf) -> crate::Batch {
    let mut out = batch.clone();
    for p in &mut out.positions {
        *p = xf.point(*p);
    }
    for list in [&mut out.normals, &mut out.tangents, &mut out.bitangents] {
        for d in list.iter_mut() {
            *d = xf.dir(*d);
        }
    }
    out
}
