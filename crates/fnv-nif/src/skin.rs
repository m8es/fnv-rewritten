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
/// model's space at rest (`characters\_male\skeleton.nif` for people),
/// and its hierarchy, so it can be posed by an animation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Skeleton {
    /// (lowercase name, index into `nodes`), sorted by name.
    names: Vec<(String, usize)>,
    /// Named nodes, parents before children.
    nodes: Vec<SkeletonNode>,
}

#[derive(Debug, Clone, PartialEq)]
struct SkeletonNode {
    /// As the file spells it (clips name nodes this way).
    name: String,
    parent: Option<usize>,
    local: Transform,
    rest: Xf,
}

impl Skeleton {
    /// Every named node of a skeleton file reachable from a root (the
    /// root's own transform ignored, as when the model is placed).
    pub fn new(nif: &Nif) -> Self {
        let mut nodes: Vec<SkeletonNode> = Vec::new();
        let mut seen = vec![false; nif.blocks.len()];
        // (block, parent node index, parent's model-space transform, root)
        let mut queue: std::collections::VecDeque<(u32, Option<usize>, Xf, bool)> = nif
            .roots
            .iter()
            .map(|&r| (r, None, Xf::IDENTITY, true))
            .collect();
        while let Some((index, parent, above, root)) = queue.pop_front() {
            let Some(Block::Node(n)) = nif.block(index) else {
                continue;
            };
            match seen.get_mut(index as usize) {
                Some(s) if !*s => *s = true,
                _ => continue,
            }
            let local = if root {
                Transform {
                    translation: [0.0; 3],
                    rotation: Xf::IDENTITY.m,
                    scale: 1.0,
                }
            } else {
                n.av.transform
            };
            let rest = above.then_local(&local);
            let name = nif.string(n.av.net.name).unwrap_or_default().to_string();
            let me = nodes.len();
            nodes.push(SkeletonNode {
                name,
                parent,
                local,
                rest,
            });
            for &c in &n.children {
                queue.push_back((c, Some(me), rest, false));
            }
        }
        let mut names: Vec<(String, usize)> = nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.name.is_empty())
            .map(|(i, n)| (n.name.to_ascii_lowercase(), i))
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        names.dedup_by(|a, b| a.0 == b.0);
        Self { names, nodes }
    }

    fn index(&self, name: &str) -> Option<usize> {
        // Names are kept lower-case; the one asked for is lowered as it is
        // compared, so a lookup allocates nothing.
        let lowered = || name.bytes().map(|c| c.to_ascii_lowercase());
        self.names
            .binary_search_by(|b| b.0.bytes().cmp(lowered()))
            .ok()
            .map(|i| self.names[i].1)
    }

    /// Every named node of a mesh, parents first: (name, parent's name,
    /// local transform), the root's own transform left out. What
    /// [`Skeleton::merged`] adds from.
    pub fn nodes_of(nif: &Nif) -> Vec<(String, Option<String>, Transform)> {
        let all = Skeleton::new(nif);
        all.nodes
            .iter()
            .filter(|n| !n.name.is_empty())
            .map(|n| {
                let parent = n
                    .parent
                    .and_then(|p| all.nodes.get(p))
                    .map(|p| p.name.clone());
                (n.name.clone(), parent, n.local)
            })
            .collect()
    }

    /// This skeleton with the nodes of a worn mesh it lacks (a cape's own
    /// bones), each under its parent from the mesh, as the game adds an
    /// item's bones while it is worn. `None` when nothing is missing.
    /// Nodes whose parent is neither here nor added are skipped.
    pub fn merged(&self, nodes: &[(String, Option<String>, Transform)]) -> Option<Skeleton> {
        let mut out = self.clone();
        let mut added = false;
        for (name, parent, local) in nodes {
            if out.index(name).is_some() {
                continue;
            }
            let Some(p) = parent.as_deref().and_then(|p| out.index(p)) else {
                continue;
            };
            let rest = out.nodes[p].rest.then_local(local);
            out.nodes.push(SkeletonNode {
                name: name.clone(),
                parent: Some(p),
                local: *local,
                rest,
            });
            let key = name.to_ascii_lowercase();
            let at = out
                .names
                .binary_search_by(|n| n.0.as_str().cmp(&key))
                .unwrap_or_else(|i| i);
            out.names.insert(at, (key, out.nodes.len() - 1));
            added = true;
        }
        added.then_some(out)
    }

    /// Where a node comes in the skeleton's order (parents before
    /// children), by name (case ignored).
    pub fn order(&self, name: &str) -> Option<usize> {
        self.index(name)
    }

    /// A bone's rest transform, by name (case ignored).
    pub fn bone(&self, name: &str) -> Option<Xf> {
        self.index(name).map(|i| self.nodes[i].rest)
    }

    /// The rest transforms of a binding's bones, in its order; `None` if
    /// the skeleton lacks one.
    pub fn bind(&self, binding: &SkinBinding) -> Option<Vec<Xf>> {
        binding.bones.iter().map(|b| self.bone(b)).collect()
    }

    /// Every node's transform in the model's space with the local
    /// transforms `pose` gives (by node name, as clips name them; parts
    /// it leaves out, or nodes it does not name, stay at rest).
    pub fn pose(&self, pose: &dyn Fn(&str) -> Option<crate::anim::Pose>) -> SkeletonPose {
        let mut out = SkeletonPose::default();
        self.pose_into(&mut |i| pose(&self.nodes[i].name), &mut out);
        out
    }

    /// The nodes' names, in the skeleton's order (what [`Skeleton::pose_into`]
    /// numbers them by).
    pub fn node_names(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().map(|n| n.name.as_str())
    }

    /// As [`Skeleton::pose`], with nodes given by their place in the
    /// skeleton's order, into `out` (its storage reused: no allocation
    /// once it has held a pose of this skeleton).
    pub fn pose_into(
        &self,
        pose: &mut dyn FnMut(usize) -> Option<crate::anim::Pose>,
        out: &mut SkeletonPose,
    ) {
        let world = &mut out.world;
        world.clear();
        world.reserve(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            let local = match pose(i) {
                Some(p) => Transform {
                    translation: p.translation.unwrap_or(n.local.translation),
                    rotation: p.rotation.unwrap_or(n.local.rotation),
                    scale: p.scale.unwrap_or(n.local.scale),
                },
                None => n.local,
            };
            let above = n
                .parent
                .and_then(|p| world.get(p).copied())
                .unwrap_or(Xf::IDENTITY);
            world.push(above.then_local(&local));
        }
    }

    /// The posed transforms of a binding's bones, in its order; `None`
    /// if the skeleton lacks one.
    pub fn bind_posed(&self, binding: &SkinBinding, pose: &SkeletonPose) -> Option<Vec<Xf>> {
        binding
            .bones
            .iter()
            .map(|b| self.index(b).and_then(|i| pose.world.get(i).copied()))
            .collect()
    }

    /// A node's transform in a pose, by name.
    pub fn posed_bone(&self, name: &str, pose: &SkeletonPose) -> Option<Xf> {
        self.index(name).and_then(|i| pose.world.get(i).copied())
    }

    /// Put node `name` at `world` in `pose` (physics moving a bone), its
    /// descendants carried along as they hang from it. Returns whether
    /// the skeleton has the node.
    pub fn place_bone(&self, pose: &mut SkeletonPose, name: &str, world: Xf) -> bool {
        match self.index(name) {
            Some(i) => self.place_node(pose, i, world),
            None => false,
        }
    }

    /// As [`Skeleton::place_bone`], for the node at `i` in the skeleton's
    /// order. False if there is no such node in `pose`.
    pub fn place_node(&self, pose: &mut SkeletonPose, i: usize, world: Xf) -> bool {
        let Some(old) = pose.world.get(i).copied() else {
            return false;
        };
        let carry = world.then(&old.inverse());
        pose.world[i] = world;
        // Nodes are stored parents first: a descendant comes after its
        // ancestors, so following parents up from a later node reaches the
        // node exactly when it hangs from it (no allocation, as this runs
        // for every simulated bone every frame).
        for d in i + 1..self.nodes.len() {
            if self.descends_from(d, i) {
                if let Some(w) = pose.world.get_mut(d) {
                    *w = carry.then(w);
                }
            }
        }
        true
    }

    /// Whether node `d` hangs (at any depth) from node `ancestor`, which
    /// comes before it.
    fn descends_from(&self, d: usize, ancestor: usize) -> bool {
        let mut at = self.nodes.get(d).and_then(|n| n.parent);
        while let Some(p) = at {
            if p == ancestor {
                return true;
            }
            if p < ancestor {
                return false;
            }
            at = self.nodes.get(p).and_then(|n| n.parent);
        }
        false
    }

    /// Where each of a binding's bones is in the skeleton's order, worked
    /// out once so posing reads them by number; `None` if the skeleton
    /// lacks one.
    pub fn bind_indices(&self, binding: &SkinBinding) -> Option<Vec<usize>> {
        binding.bones.iter().map(|b| self.index(b)).collect()
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// A skeleton's nodes in the model's space at one moment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SkeletonPose {
    world: Vec<Xf>,
}

impl SkeletonPose {
    /// Node `i`'s transform (by the skeleton's order).
    pub fn node(&self, i: usize) -> Option<Xf> {
        self.world.get(i).copied()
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
