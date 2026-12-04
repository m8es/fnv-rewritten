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
//!
//! What a character wears may have skinned-mesh physics
//! (`fnv_physics`): its bodies are built on the skeleton the first time
//! the character is posed, stepped each frame after the animation is
//! sampled, and the bones they move replace their animated transforms
//! before skinning. The simulation runs in the character's own space for
//! now (a character moving through the world does not yet swing its
//! cloth).

use fnv_physics::rig::{Rig, Settings, ShapeMesh, DEFAULT_SCALE};
use fnv_render::camera::Mat4;
use fnv_render::skinning::Skinned;
use fnv_render::{Model, Renderer};
use fnv_world::scene::Character;
use std::sync::{Mutex, OnceLock};

/// One character of a cell's model.
pub struct ActorSlot {
    /// Its groups are the model's meshes (indices already shifted to the
    /// model's mesh numbering).
    pub character: Character,
    /// Its skinned batches on the GPU: (mesh, batch index, skinned).
    gpu: OnceLock<Vec<(usize, usize, Skinned)>>,
    /// Its physics, once built.
    rigs: Mutex<Option<Vec<Rig>>>,
    /// Its entry in the model's references ([`crate::visibility`]): a
    /// hidden (disabled) character is not animated.
    pub reference_slot: Option<usize>,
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
            rigs: Mutex::new(None),
            reference_slot: None,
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
    /// The last frame's length, for physics.
    frame: f32,
    /// How physics runs (the plugin's settings).
    pub physics: Settings,
    /// The weather's wind where the characters are.
    pub wind: Wind,
}

/// The wind: which way it blows (a unit vector in the world), how hard
/// (the weather's speed, 0 to 1), and whether the characters are indoors
/// (where the game has none). The game blows it along one fixed
/// direction, the 2D vector its sky passes to the shaders (in
/// `FalloutNV.exe` at 0x011A9B50: (0, 1), north).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wind {
    pub direction: [f32; 3],
    pub speed: f32,
    pub interior: bool,
}

impl Default for Wind {
    fn default() -> Self {
        Self {
            direction: [0.0, 1.0, 0.0],
            speed: 0.0,
            interior: true,
        }
    }
}

/// Where in its loop a character starts: a fraction of the loop taken
/// from its form ID (Knuth's multiplicative hash, so neighbouring IDs
/// land far apart).
fn phase(reference: fnv_esm::GlobalFormId) -> f32 {
    let h = reference.0.wrapping_mul(2_654_435_761);
    (h >> 8) as f32 / (1u32 << 24) as f32
}

impl ActorMotion {
    /// Motion with the physics settings of the skinned-mesh physics
    /// plugin's INI, if the load order has it.
    pub fn with_settings_from(vfs: &fnv_vfs::Vfs) -> Self {
        let physics = vfs
            .read(fnv_physics::rig::INI_PATH)
            .ok()
            .flatten()
            .map(|bytes| Settings::from_ini(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default();
        Self {
            physics,
            ..Default::default()
        }
    }

    /// Advance every animation by `seconds`.
    pub fn advance(&mut self, seconds: f32) {
        if seconds.is_finite() && seconds > 0.0 {
            self.seconds += seconds;
            self.frame = seconds;
        }
    }

    /// Pose every character of `models` for the current moment.
    pub fn apply(&self, renderer: &Renderer, models: &[&Model]) {
        let slots: Vec<(&Model, &ActorSlot)> = models
            .iter()
            .filter_map(|m| Some((*m, m.payload::<crate::CellPayload>()?)))
            .flat_map(|(m, payload)| {
                payload
                    .actors
                    .0
                    .iter()
                    .filter(|s| {
                        !s.reference_slot
                            .and_then(|i| payload.references.get(i))
                            .is_some_and(|r| r.is_hidden())
                    })
                    .map(move |s| (m, s))
            })
            .collect();
        if slots.is_empty() {
            return;
        }
        // Animation and physics for every character, spread over the
        // CPU's cores (each character is independent); then their GPU
        // work, which belongs to this thread.
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(slots.len());
        let chunk = slots.len().div_ceil(workers);
        let characters: Vec<&ActorSlot> = slots.iter().map(|(_, s)| *s).collect();
        let poses: Vec<fnv_nif::skin::SkeletonPose> = std::thread::scope(|scope| {
            let handles: Vec<_> = characters
                .chunks(chunk)
                .map(|part| {
                    let handle = scope.spawn(move || {
                        part.iter()
                            .map(|slot| animate(slot, self))
                            .collect::<Vec<_>>()
                    });
                    (part, handle)
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|(part, h)| {
                    // A worker that failed leaves its characters at rest.
                    h.join().unwrap_or_else(|_| {
                        part.iter()
                            .map(|slot| slot.character.skeleton.pose(&|_| None))
                            .collect()
                    })
                })
                .collect()
        });
        for ((model, slot), pose) in slots.iter().zip(&poses) {
            show(renderer, model, slot, pose);
        }
    }
}

/// A character's skeleton at the current moment: its animation sampled,
/// then its physics stepped.
fn animate(slot: &ActorSlot, motion: &ActorMotion) -> fnv_nif::skin::SkeletonPose {
    let c = &slot.character;
    let mut pose = fnv_nif::skin::SkeletonPose::default();
    match &c.clip {
        Some(clip) => clip.pose_into(
            &c.skeleton,
            motion.seconds + phase(c.reference) * clip.length,
            &mut pose,
        ),
        None => c.skeleton.pose_into(&mut |_| None, &mut pose),
    }
    simulate(slot, pose, motion)
}

/// Pose a character's skinned shapes on the GPU and move its head-bone
/// shapes, for skeleton pose `pose`.
fn show(renderer: &Renderer, model: &Model, slot: &ActorSlot, pose: &fnv_nif::skin::SkeletonPose) {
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
        let Some(bones) = c.skeleton.bind_posed(skin, pose) else {
            continue;
        };
        let palette: Vec<Mat4> = bones
            .iter()
            .zip(&skin.offsets)
            .map(|(bone, offset)| xf_to_mat4(&bone.then(offset)))
            .collect();
        renderer.pose(gpu, &palette);
    }
    for (&(mesh, at, _), place) in c.head.iter().zip(c.head_placements(pose)) {
        model.move_instance(mesh, at, Mat4::from_cols_array(&place.to_cols_array()));
    }
}

/// Step a character's physics and put the bones it moves into `pose`.
fn simulate(
    slot: &ActorSlot,
    mut pose: fnv_nif::skin::SkeletonPose,
    motion: &ActorMotion,
) -> fnv_nif::skin::SkeletonPose {
    let c = &slot.character;
    if c.physics.is_empty() || !motion.physics.enabled {
        return pose;
    }
    let mut rigs = slot.rigs.lock().unwrap_or_else(|p| p.into_inner());
    let bone = |name: &str| {
        c.skeleton
            .posed_bone(name, &pose)
            .map(|xf| fnv_world::actor::to_physics(&xf))
    };
    let rigs = rigs.get_or_insert_with(|| {
        // The skinned shapes as worn now, for collision shapes.
        let worn: Vec<(&fnv_nif::Batch, Vec<[f32; 3]>)> = c
            .body
            .iter()
            .flat_map(|(_, batches)| batches.iter())
            .filter_map(|b| {
                let bound = c.skeleton.bind_posed(b.skin.as_ref()?, &pose)?;
                Some((b, fnv_nif::skin::posed(b, &bound)?.positions))
            })
            .collect();
        let meshes: Vec<ShapeMesh<'_>> = worn
            .iter()
            .filter_map(|(b, positions)| {
                let skin = b.skin.as_ref()?;
                Some(ShapeMesh {
                    name: &b.name,
                    positions,
                    bones: &skin.bones,
                    indices: &skin.indices,
                    weights: &skin.weights,
                    triangles: &b.indices,
                })
            })
            .collect();
        c.physics
            .iter()
            .map(|system| Rig::new(system, &bone, DEFAULT_SCALE, &motion.physics, &meshes))
            .collect()
    });
    // The wind in the character's own space: its turn undone.
    let r = &c.placement.rotation;
    let w = motion.wind.direction;
    let local = std::array::from_fn(|i| (0..3).map(|k| r[k][i] * w[k]).sum());
    for rig in rigs.iter_mut() {
        rig.set_wind(
            local,
            motion.wind.speed,
            motion.wind.interior,
            &motion.physics,
        );
        rig.step(motion.frame, &bone, &motion.physics);
    }
    // Parents first, so a moved parent does not carry a child that
    // physics also placed.
    let mut moved: Vec<(usize, &str, fnv_physics::sim::Pose)> = rigs
        .iter()
        .flat_map(|r| r.dynamic_poses())
        .filter_map(|(name, p)| Some((c.skeleton.order(name)?, name, p)))
        .collect();
    moved.sort_by_key(|m| m.0);
    for (_, name, p) in moved {
        let scale = c
            .skeleton
            .posed_bone(name, &pose)
            .map_or(1.0, |xf| xf.m[0].iter().map(|v| v * v).sum::<f32>().sqrt());
        c.skeleton
            .place_bone(&mut pose, name, fnv_world::actor::from_physics(&p, scale));
    }
    pose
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

    /// A skeleton: Spine 100 up, Tail and Tip held out behind it, 20
    /// units apart along X.
    fn tail_skeleton() -> fnv_nif::skin::Skeleton {
        use fnv_nif::{AvObject, Block, Header, Nif, Node, ObjectNet, Transform};
        let node = |name: u32, translation: [f32; 3], children: Vec<u32>| {
            Block::Node(Node {
                kind: "NiNode".into(),
                av: AvObject {
                    net: ObjectNet {
                        name: Some(name),
                        ..Default::default()
                    },
                    transform: Transform {
                        translation,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                children,
                effects: Vec::new(),
                extra: Vec::new(),
            })
        };
        fnv_nif::skin::Skeleton::new(&Nif {
            header: Header {
                version: fnv_nif::VERSION_20_2_0_7,
                user_version: 11,
                bs_version: 34,
                author: String::new(),
                process_script: String::new(),
                export_script: String::new(),
                block_types: Vec::new(),
                strings: ["Root", "Spine", "Tail", "Tip"].map(String::from).to_vec(),
            },
            blocks: vec![
                node(0, [0.0; 3], vec![1]),
                node(1, [0.0, 0.0, 100.0], vec![2]),
                node(2, [20.0, 0.0, 0.0], vec![3]),
                node(3, [20.0, 0.0, 0.0], vec![]),
            ],
            roots: vec![0],
        })
    }

    #[test]
    fn physics_moves_the_bones_it_simulates() {
        let system = fnv_physics::smp::parse(
            br#"<system>
              <bone name="Spine"><mass>0</mass></bone>
              <bone-default><mass>1</mass><inertia x="0.01" y="0.01" z="0.01"/></bone-default>
              <bone name="Tail"/>
              <bone name="Tip"/>
              <generic-constraint-default>
                <linearLowerLimit x="0" y="0" z="0"/><linearUpperLimit x="0" y="0" z="0"/>
              </generic-constraint-default>
              <generic-constraint bodyA="Spine" bodyB="Tail"/>
              <generic-constraint bodyA="Tail" bodyB="Tip"/>
            </system>"#,
        )
        .unwrap();
        let skeleton = std::sync::Arc::new(tail_skeleton());
        let slot = ActorSlot::new(Character {
            reference: fnv_esm::GlobalFormId(0x10),
            placement: fnv_world::transform::Placement::new([0.0; 3], [0.0; 3], 1.0, true),
            skeleton: skeleton.clone(),
            clip: None,
            body: Vec::new(),
            head: Vec::new(),
            physics: vec![std::sync::Arc::new(system)],
        });
        let mut motion = ActorMotion::default();
        let rest = skeleton.pose(&|_| None);
        let mut lowest = f32::MAX;
        for _ in 0..60 {
            motion.advance(1.0 / 60.0);
            let pose = simulate(&slot, rest.clone(), &motion);
            let tail = skeleton.posed_bone("Tail", &pose).unwrap();
            let tip = skeleton.posed_bone("Tip", &pose).unwrap();
            // The tail stays on the spine's end; the tip swings down about
            // the tail, 20 units from it.
            assert!((tail.t[2] - 100.0).abs() < 0.5, "{:?}", tail.t);
            let d: f32 = (0..3)
                .map(|i| (tip.t[i] - tail.t[i]).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!((d - 20.0).abs() < 0.5, "{d}");
            lowest = lowest.min(tip.t[2]);
        }
        assert!(lowest < 81.0, "{lowest}");
        // Physics off: the animated pose, untouched.
        motion.physics.enabled = false;
        assert_eq!(simulate(&slot, rest.clone(), &motion), rest);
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
