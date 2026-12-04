//! Flatten a NIF scene graph into render batches in the mesh's own space.
//!
//! Transforms compose parent-first: a vertex `v` in a child becomes
//! `R_parent * (s_parent * (R_child * (s_child * v) + t_child)) + t_parent`,
//! with rotation matrices stored row-major and applied to column vectors.
//! Hidden nodes and everything under them are skipped, as the game does
//! (they hold editor markers and collision helpers).
//!
//! The root node's own transform is ignored: when the game attaches a model
//! to a placed reference it replaces the root's local transform with the
//! reference's position, rotation and scale. Record bounds (`OBND`) are
//! computed the same way, which the real-data test checks.
//!
//! A mesh with moving parts (a door's leaf, a lever) is [`split`] by the
//! nodes its animation clips drive: everything else is flattened as usual,
//! and each moving node becomes a [`MovingPart`] whose geometry is in that
//! node's own space. Placing a part each frame is then one transform:
//! the space it hangs from, then the fixed chain down to the node, then
//! the node's pose (from the clip, or its own transform at rest).

use crate::{Alpha, Block, Nif, Transform};

/// Textures and material settings for one batch. The default is a plain
/// opaque material (glossiness 10, alpha 1), as a NIF without a material
/// property gets.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialInfo {
    /// Texture paths from the shader's texture set: diffuse, normal, glow,
    /// parallax, environment cube map, environment mask.
    pub textures: [Option<String>; 6],
    pub shader_flags: u32,
    pub alpha: Option<Alpha>,
    pub specular: [f32; 3],
    pub emissive: [f32; 3],
    pub glossiness: f32,
    pub alpha_multiplier: f32,
    pub skinned: bool,
    /// Unlit effect material (`BSShaderNoLightingProperty`).
    pub unlit: bool,
    /// View-angle opacity falloff of unlit effects: cosines of the start
    /// and stop angles between surface normal and view ray, and the
    /// opacities there. `None` when both opacities match (no effect).
    pub falloff: Option<[f32; 4]>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Batch {
    /// Name of the shape the batch came from.
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub material: MaterialInfo,
    /// A blended layer lying on a solid surface (terrain texture layers):
    /// drawn straight after the solid geometry and before any other
    /// see-through surface, whatever model it belongs to.
    pub surface_layer: bool,
    /// For a skinned shape, how its vertices follow the bones.
    pub skin: Option<crate::skin::SkinBinding>,
}

/// An affine transform as a matrix + translation, for fast application.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf {
    /// Rotation × scale, row-major, applied to column vectors.
    pub m: [[f32; 3]; 3],
    pub t: [f32; 3],
}

impl Xf {
    pub const IDENTITY: Xf = Xf {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        t: [0.0; 3],
    };

    /// A point carried through the transform.
    pub fn point(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2] + self.t[0],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2] + self.t[1],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2] + self.t[2],
        ]
    }

    /// Direction (no translation), renormalised so scaling doesn't change length.
    pub(crate) fn dir(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        let d = [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if len > 0.0 {
            [d[0] / len, d[1] / len, d[2] / len]
        } else {
            d
        }
    }

    /// The transform that undoes this one (identity if it cannot be
    /// undone).
    pub fn inverse(&self) -> Xf {
        let m = &self.m;
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        if det.abs() < 1e-12 || !det.is_finite() {
            return Xf::IDENTITY;
        }
        let c = |r0: usize, r1: usize, c0: usize, c1: usize| {
            m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
        };
        let inv = [
            [
                c(1, 2, 1, 2) / det,
                -c(0, 2, 1, 2) / det,
                c(0, 1, 1, 2) / det,
            ],
            [
                -c(1, 2, 0, 2) / det,
                c(0, 2, 0, 2) / det,
                -c(0, 1, 0, 2) / det,
            ],
            [
                c(1, 2, 0, 1) / det,
                -c(0, 2, 0, 1) / det,
                c(0, 1, 0, 1) / det,
            ],
        ];
        let t: [f32; 3] =
            std::array::from_fn(|i| -(0..3).map(|k| inv[i][k] * self.t[k]).sum::<f32>());
        Xf { m: inv, t }
    }

    /// The transform of a node's `Transform` alone.
    pub fn of(t: &Transform) -> Xf {
        Xf::IDENTITY.then_local(t)
    }

    /// `self ∘ other`: apply `other` first, then `self`.
    pub fn then(&self, other: &Xf) -> Xf {
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, out) in row.iter_mut().enumerate() {
                *out = (0..3).map(|k| self.m[i][k] * other.m[k][j]).sum();
            }
        }
        Xf {
            m,
            t: self.point(other.t),
        }
    }

    /// `self ∘ local`: apply `local` first, then `self`.
    pub fn then_local(&self, local: &Transform) -> Xf {
        let r = &local.rotation;
        let s = local.scale;
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, out) in row.iter_mut().enumerate() {
                *out = (0..3).map(|k| self.m[i][k] * r[k][j] * s).sum();
            }
        }
        Xf {
            m,
            t: self.point(local.translation),
        }
    }
}

impl Default for MaterialInfo {
    fn default() -> Self {
        Self {
            textures: Default::default(),
            shader_flags: 0,
            alpha: None,
            specular: [0.0; 3],
            emissive: [0.0; 3],
            glossiness: 10.0,
            alpha_multiplier: 1.0,
            skinned: false,
            unlit: false,
            falloff: None,
        }
    }
}

fn material(nif: &Nif, properties: &[u32], skinned: bool) -> MaterialInfo {
    let mut mat = MaterialInfo {
        skinned,
        ..Default::default()
    };
    for &p in properties {
        match nif.block(p) {
            Some(Block::ShaderPP(s)) => {
                mat.shader_flags = s.shader_flags;
                if let Some(Block::TextureSet(paths)) = s.texture_set.and_then(|t| nif.block(t)) {
                    for (slot, path) in mat.textures.iter_mut().zip(paths) {
                        let path = path.trim();
                        if !path.is_empty() {
                            *slot = Some(path.to_string());
                        }
                    }
                }
            }
            Some(Block::ShaderNoLighting(s)) => {
                mat.shader_flags = s.shader_flags;
                mat.unlit = true;
                let [_, _, start_opacity, stop_opacity] = s.falloff;
                mat.falloff = (start_opacity != stop_opacity
                    && s.falloff.iter().all(|v| v.is_finite()))
                .then_some(s.falloff);
                let t = s.texture.trim();
                if !t.is_empty() && mat.textures[0].is_none() {
                    mat.textures[0] = Some(t.to_string());
                }
            }
            Some(Block::Texturing(t)) => {
                // Base map into the diffuse slot, normal map into slot 1,
                // unless a shader texture set already provided them.
                for (slot, name) in [(0, "base"), (1, "normal"), (2, "glow")] {
                    let file =
                        t.slot(name)
                            .and_then(|s| s.source)
                            .and_then(|i| match nif.block(i) {
                                Some(Block::SourceTexture(src)) if src.external => {
                                    nif.string(src.file_name)
                                }
                                _ => None,
                            });
                    if let (Some(f), None) = (file, &mat.textures[slot]) {
                        if !f.trim().is_empty() {
                            mat.textures[slot] = Some(f.trim().to_string());
                        }
                    }
                }
            }
            Some(Block::Alpha(a)) => mat.alpha = Some(*a),
            Some(Block::Material(m)) => {
                mat.specular = m.specular;
                mat.emissive = m.emissive;
                mat.glossiness = m.glossiness;
                mat.alpha_multiplier = m.alpha;
            }
            _ => {}
        }
    }
    mat
}

/// Objects named `EditorMarker…` (wireframe guides in effect and marker
/// meshes) are shown only in the editor; the game skips them.
pub(crate) fn editor_only(nif: &Nif, name: Option<u32>) -> bool {
    nif.string(name).is_some_and(|n| {
        n.get(..12)
            .is_some_and(|p| p.eq_ignore_ascii_case("editormarker"))
    })
}

/// All visible triangle geometry in the file, in mesh space (without
/// dismemberment caps, see [`crate::skin::SkinInstance::is_cap`]).
pub fn flatten(nif: &Nif) -> Vec<Batch> {
    split(nif, &[]).still
}

/// A node that an animation clip moves, with the geometry under it.
#[derive(Debug, Clone, PartialEq)]
pub struct MovingPart {
    /// The node's name, as the clips name it.
    pub node: String,
    /// The moving part this one hangs from (an index into
    /// [`Parts::moving`]), or `None` for the mesh itself.
    pub parent: Option<usize>,
    /// From that space down to the node's parent (fixed).
    pub chain: Xf,
    /// The node's own transform, used where a clip does not set a value.
    pub rest: Transform,
    /// Geometry in the node's own space.
    pub batches: Vec<Batch>,
}

/// A mesh split into what stays still and what clips move.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Parts {
    /// Mesh space.
    pub still: Vec<Batch>,
    /// Parents come before their children.
    pub moving: Vec<MovingPart>,
}

impl MovingPart {
    /// Where the node's space sits within its parent space for a pose:
    /// the fixed chain, then the node's transform with the pose's values
    /// where it has them.
    pub fn place(&self, pose: &crate::anim::Pose) -> Xf {
        self.chain.then_local(&Transform {
            translation: pose.translation.unwrap_or(self.rest.translation),
            rotation: pose.rotation.unwrap_or(self.rest.rotation),
            scale: pose.scale.unwrap_or(self.rest.scale),
        })
    }
}

/// Split the visible geometry by the nodes named in `moving` (compared
/// without regard to case): each such node below the root becomes a
/// [`MovingPart`], everything else is flattened into mesh space.
pub fn split(nif: &Nif, moving: &[&str]) -> Parts {
    let mut parts = Parts::default();
    let mut visiting = vec![false; nif.blocks.len()];
    let mut walker = Walker {
        nif,
        moving,
        parts: &mut parts,
        visiting: &mut visiting,
    };
    for &root in &nif.roots {
        walker.walk(root, Xf::IDENTITY, None, true);
    }
    parts
}

struct Walker<'a> {
    nif: &'a Nif,
    moving: &'a [&'a str],
    parts: &'a mut Parts,
    visiting: &'a mut [bool],
}

impl Walker<'_> {
    fn out(&mut self, part: Option<usize>) -> &mut Vec<Batch> {
        match part {
            Some(i) => &mut self.parts.moving[i].batches,
            None => &mut self.parts.still,
        }
    }

    /// Visit block `index` under transform `parent` (relative to `part`'s
    /// space).
    fn walk(&mut self, index: u32, parent: Xf, part: Option<usize>, is_root: bool) {
        // Guard against reference cycles in malformed files.
        let Some(seen) = self.visiting.get_mut(index as usize) else {
            return;
        };
        if *seen {
            return;
        }
        *seen = true;
        let nif = self.nif;
        match nif.block(index) {
            Some(Block::Node(n)) if !n.av.hidden() && !editor_only(nif, n.av.net.name) => {
                let name = nif.string(n.av.net.name).unwrap_or_default();
                let moves = !is_root && self.moving.iter().any(|m| m.eq_ignore_ascii_case(name));
                let (xf, part) = if moves {
                    self.parts.moving.push(MovingPart {
                        node: name.to_string(),
                        parent: part,
                        chain: parent,
                        rest: n.av.transform,
                        batches: Vec::new(),
                    });
                    (Xf::IDENTITY, Some(self.parts.moving.len() - 1))
                } else if is_root {
                    (parent, part)
                } else {
                    (parent.then_local(&n.av.transform), part)
                };
                for &c in &n.children {
                    self.walk(c, xf, part, false);
                }
            }
            Some(Block::Geometry(g))
                if !g.av.hidden() && !editor_only(nif, g.av.net.name) && !cap(nif, g.skin) =>
            {
                let xf = if is_root {
                    parent
                } else {
                    parent.then_local(&g.av.transform)
                };
                if let Some(Block::GeometryData(d)) = g.data.and_then(|i| nif.block(i)) {
                    if !d.vertices.is_empty() && !d.triangles.is_empty() {
                        let batch = Batch {
                            name: nif.string(g.av.net.name).unwrap_or_default().to_string(),
                            positions: d.vertices.iter().map(|&v| xf.point(v)).collect(),
                            normals: d.normals.iter().map(|&v| xf.dir(v)).collect(),
                            tangents: d.tangents.iter().map(|&v| xf.dir(v)).collect(),
                            bitangents: d.bitangents.iter().map(|&v| xf.dir(v)).collect(),
                            uvs: d.uv_sets.first().cloned().unwrap_or_default(),
                            colors: d.colors.clone(),
                            indices: d.triangles.iter().flat_map(|t| t.map(u32::from)).collect(),
                            material: material(nif, &g.av.properties, g.skin.is_some()),
                            surface_layer: false,
                            skin: g
                                .skin
                                .and_then(|s| crate::skin::binding(nif, s, &xf, d.vertices.len())),
                        };
                        self.out(part).push(batch);
                    }
                }
            }
            _ => {}
        }
        self.visiting[index as usize] = false;
    }
}

/// Whether a shape's skin makes it a dismemberment cap (not drawn on an
/// intact body).
fn cap(nif: &Nif, skin: Option<u32>) -> bool {
    matches!(skin.and_then(|s| nif.block(s)), Some(Block::SkinInstance(i)) if i.is_cap())
}

/// Axis-aligned bounds of all batches: (min, max).
pub fn bounds(batches: &[Batch]) -> Option<([f32; 3], [f32; 3])> {
    let mut it = batches.iter().flat_map(|b| b.positions.iter());
    let first = *it.next()?;
    Some(it.fold((first, first), |(mut lo, mut hi), p| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
        (lo, hi)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_parent_then_child() {
        // Parent: rotate 90° about Z (x -> y), scale 2, move +10 x.
        let parent = Xf::IDENTITY.then_local(&Transform {
            translation: [10.0, 0.0, 0.0],
            rotation: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 2.0,
        });
        // Child: move +1 x in the parent's space.
        let child = parent.then_local(&Transform {
            translation: [1.0, 0.0, 0.0],
            ..Default::default()
        });
        // Child-local origin: parent maps (1,0,0) -> rotate (0,1,0), scale (0,2,0), +10 -> (10,2,0).
        assert_eq!(child.point([0.0, 0.0, 0.0]), [10.0, 2.0, 0.0]);
        // Child-local (1,0,0): (2,0,0) in parent -> (0,4,0) -> (10,4,0).
        assert_eq!(child.point([1.0, 0.0, 0.0]), [10.0, 4.0, 0.0]);
        let d = child.dir([1.0, 0.0, 0.0]);
        assert!((d[1] - 1.0).abs() < 1e-6 && d[0].abs() < 1e-6);
    }
}
