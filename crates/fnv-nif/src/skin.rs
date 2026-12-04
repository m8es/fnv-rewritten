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

use crate::{Reader, Result, Transform};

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

impl SkinInstance {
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
