//! Characters that move: posing a loaded cell's characters every frame.
//!
//! A cell's loader lists its characters with the cell's model
//! ([`CellActors`], from `fnv_world::scene::Character`). Each character
//! draws its own copy of its skinned shapes, and [`ActorMotion::apply`]
//! poses them on the GPU (`fnv_render::Renderer::pose`) from the skeleton
//! as its animation has it at that moment, and moves the shapes that hang
//! from its head bone. The GPU side of a character is made the first time
//! it is posed and lives as long as the cell's model.
//!
//! Every character plays its animation (the standing idle, for now) from
//! its own point in the loop, picked from its reference's form ID, so that
//! a room of people does not breathe in step.

use fnv_render::camera::Mat4;
use fnv_render::skinning::Skinned;
use fnv_render::{Model, Renderer};
use fnv_world::scene::Character;
use std::sync::OnceLock;

/// One character of a cell's model.
pub struct ActorSlot {
    /// Its groups are the model's meshes (indices already shifted to the
    /// model's mesh numbering).
    pub character: Character,
    /// Its skinned batches on the GPU: (mesh, batch index, skinned).
    gpu: OnceLock<Vec<(usize, usize, Skinned)>>,
}

impl std::fmt::Debug for ActorSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActorSlot")
            .field("reference", &self.character.reference)
            .field("on_gpu", &self.gpu.get().map(Vec::len))
            .finish()
    }
}

impl ActorSlot {
    pub fn new(character: Character) -> Self {
        Self {
            character,
            gpu: OnceLock::new(),
        }
    }
}

/// The characters of one cell's model.
#[derive(Debug, Default)]
pub struct CellActors(pub Vec<ActorSlot>);

/// Where each character's animation has got to.
#[derive(Debug, Default)]
pub struct ActorMotion {
    seconds: f32,
}

/// Where in its loop a character starts: a fraction of the loop taken
/// from its form ID (Knuth's multiplicative hash, so neighbouring IDs
/// land far apart).
fn phase(reference: fnv_esm::GlobalFormId) -> f32 {
    let h = reference.0.wrapping_mul(2_654_435_761);
    (h >> 8) as f32 / (1u32 << 24) as f32
}

impl ActorMotion {
    /// Advance every animation by `seconds`.
    pub fn advance(&mut self, seconds: f32) {
        if seconds.is_finite() && seconds > 0.0 {
            self.seconds += seconds;
        }
    }

    /// Pose every character of `models` for the current moment.
    pub fn apply(&self, renderer: &Renderer, models: &[&Model]) {
        for model in models {
            let Some(actors) = model.payload::<crate::CellPayload>().map(|p| &p.actors) else {
                continue;
            };
            for slot in &actors.0 {
                pose(renderer, model, slot, self.seconds);
            }
        }
    }
}

fn pose(renderer: &Renderer, model: &Model, slot: &ActorSlot, seconds: f32) {
    let c = &slot.character;
    let skinned = slot.gpu.get_or_init(|| {
        c.body
            .iter()
            .flat_map(|(mesh, batches)| {
                batches.iter().enumerate().filter_map(move |(i, b)| {
                    renderer.skinned(model, *mesh, i, b).map(|s| (*mesh, i, s))
                })
            })
            .collect()
    });
    let pose = match &c.animation {
        Some(a) => {
            let length = a.clips().first().map_or(0.0, |clip| clip.stop - clip.start);
            fnv_world::actor::pose_at(&c.skeleton, a, seconds + phase(c.reference) * length)
        }
        None => c.skeleton.pose(&|_| None),
    };
    for (mesh, i, gpu) in skinned {
        let Some(skin) = c
            .body
            .iter()
            .find(|(m, _)| m == mesh)
            .and_then(|(_, b)| b.get(*i))
            .and_then(|b| b.skin.as_ref())
        else {
            continue;
        };
        let Some(bones) = c.skeleton.bind_posed(skin, &pose) else {
            continue;
        };
        let palette: Vec<Mat4> = bones
            .iter()
            .zip(&skin.offsets)
            .map(|(bone, offset)| xf_to_mat4(&bone.then(offset)))
            .collect();
        renderer.pose(gpu, &palette);
    }
    for (&(mesh, at, _), place) in c.head.iter().zip(c.head_placements(&pose)) {
        model.move_instance(mesh, at, Mat4::from_cols_array(&place.to_cols_array()));
    }
}

/// An affine transform as a column-major matrix.
fn xf_to_mat4(xf: &fnv_nif::Xf) -> Mat4 {
    let m = &xf.m;
    Mat4::from_cols_array(&[
        m[0][0], m[1][0], m[2][0], 0.0, //
        m[0][1], m[1][1], m[2][1], 0.0, //
        m[0][2], m[1][2], m[2][2], 0.0, //
        xf.t[0], xf.t[1], xf.t[2], 1.0,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_spread_over_the_loop() {
        let phases: Vec<f32> = (0x100..0x110)
            .map(|id| phase(fnv_esm::GlobalFormId(id)))
            .collect();
        assert!(phases.iter().all(|p| (0.0..1.0).contains(p)));
        // Neighbouring references do not start together.
        assert!(phases.windows(2).all(|w| (w[0] - w[1]).abs() > 0.01));
    }

    #[test]
    fn matrices_match_the_transform() {
        let xf = fnv_nif::Xf {
            m: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            t: [1.0, 2.0, 3.0],
        };
        let p = [4.0, 5.0, 6.0];
        let by_matrix = xf_to_mat4(&xf).transform_point3(p.into());
        assert_eq!(by_matrix.to_array(), xf.point(p));
    }
}
