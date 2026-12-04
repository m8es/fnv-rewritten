//! Placed objects whose meshes move: doors that swing open, for now.
//!
//! An animated mesh is split (`fnv_nif::split`) by the nodes its clips
//! drive into still geometry and moving parts. A cell draws each part as
//! its own instanced mesh, so moving a door leaf is moving one placement;
//! [`AnimatedMesh::pose`] gives where every part sits, in the mesh's
//! space, at a moment of a clip, and [`Placement::then`] puts that in the
//! world.

use crate::transform::Placement;
use fnv_nif::{Batch, Nif, Xf};
use std::sync::Arc;

/// One moving node of an animated mesh.
#[derive(Debug, Clone)]
struct Link {
    node: String,
    parent: Option<usize>,
    chain: Xf,
    rest: fnv_nif::Transform,
}

/// A mesh with clips, split into still geometry and moving parts.
#[derive(Debug)]
pub struct AnimatedMesh {
    nif: Nif,
    /// What never moves, in mesh space.
    pub still: Arc<Vec<Batch>>,
    /// Each moving part's geometry, in its node's space.
    pub parts: Vec<Arc<Vec<Batch>>>,
    links: Vec<Link>,
}

impl AnimatedMesh {
    /// The mesh split by the nodes any of its clips move; `None` if no
    /// clip moves any geometry.
    pub fn new(nif: Nif) -> Option<Self> {
        let mut nodes: Vec<String> = nif
            .clips()
            .iter()
            .flat_map(|c| c.tracks.iter().map(|t| t.0.to_string()))
            .collect();
        nodes.sort_unstable();
        nodes.dedup();
        let names: Vec<&str> = nodes.iter().map(String::as_str).collect();
        let split = fnv_nif::split(&nif, &names);
        if split.moving.iter().all(|p| p.batches.is_empty()) {
            return None;
        }
        let mut parts = Vec::with_capacity(split.moving.len());
        let mut links = Vec::with_capacity(split.moving.len());
        for p in split.moving {
            parts.push(Arc::new(p.batches));
            links.push(Link {
                node: p.node,
                parent: p.parent,
                chain: p.chain,
                rest: p.rest,
            });
        }
        Some(Self {
            nif,
            still: Arc::new(split.still),
            parts,
            links,
        })
    }

    /// Whether the mesh has a clip of this name (case ignored).
    pub fn has_clip(&self, name: &str) -> bool {
        self.clip_length(name).is_some()
    }

    /// How long a clip plays, in seconds.
    pub fn clip_length(&self, name: &str) -> Option<f32> {
        self.nif
            .clips()
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
            .map(|c| (c.stop - c.start).max(0.0))
    }

    /// Where each moving part sits in the mesh's space, `seconds` into the
    /// clip named `clip` (held at its end), or at rest for `None` or a clip
    /// the mesh lacks. Parts the clip does not drive stay at rest.
    pub fn pose(&self, clip: Option<&str>, seconds: f32) -> Vec<Xf> {
        let clips = self.nif.clips();
        let clip = clip.and_then(|name| clips.iter().find(|c| c.name.eq_ignore_ascii_case(name)));
        let mut placed: Vec<Xf> = Vec::with_capacity(self.links.len());
        for link in &self.links {
            let pose = clip
                .and_then(|c| {
                    let time = (c.start + seconds.max(0.0)).min(c.stop);
                    c.tracks
                        .iter()
                        .find(|t| t.0.eq_ignore_ascii_case(&link.node))
                        .map(|t| self.nif.sample(t.1, time))
                })
                .unwrap_or_default();
            let local = link.chain.then_local(&fnv_nif::Transform {
                translation: pose.translation.unwrap_or(link.rest.translation),
                rotation: pose.rotation.unwrap_or(link.rest.rotation),
                scale: pose.scale.unwrap_or(link.rest.scale),
            });
            let above = link
                .parent
                .and_then(|p| placed.get(p).copied())
                .unwrap_or(Xf::IDENTITY);
            placed.push(above.then(&local));
        }
        placed
    }
}

impl Placement {
    /// This placement after `inner` (a transform within the mesh's space),
    /// as one placement. Meshes scale uniformly, so the result does too.
    pub fn then(&self, inner: &Xf) -> Placement {
        let scale = (0..3)
            .map(|r| inner.m[r][0] * inner.m[r][0])
            .sum::<f32>()
            .sqrt();
        let unscaled = if scale > 0.0 { 1.0 / scale } else { 0.0 };
        let rotation: [[f32; 3]; 3] = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                (0..3)
                    .map(|k| self.rotation[i][k] * inner.m[k][j] * unscaled)
                    .sum()
            })
        });
        Placement {
            rotation,
            scale: self.scale * scale,
            translation: self.point(inner.t),
        }
    }
}
