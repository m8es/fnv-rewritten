//! A physics system on a character: the bodies and joints an SMP file
//! describes, built on the skeleton's bones as the animation has them, and
//! stepped as the character moves.
//!
//! * Every `bone` of the system that the skeleton has becomes a body at
//!   that bone; bones the skeleton lacks are skipped (the framework does
//!   the same, with a warning). A bone with no mass follows the animation.
//! * A generic constraint without frames keeps the two bodies as they were
//!   when it was made: its frame in B is B's own origin and its frame in A
//!   is where that is seen from A. Given `frameInB`, A's frame is the same
//!   point seen from A; given both, they are used as they are.
//!   Constraints naming a body that was not made are skipped.
//! * Positions go between the game's units and the solver's metres with
//!   [`Rig::scale`].
//!
//! Each step, kinematic bodies are moved to their bones' animated poses,
//! the world is advanced at a fixed rate (at most so many sub-steps), and
//! the dynamic bodies' poses are read back for the skinning palette.

use crate::sim::{Axis, Body, Cone, Joint, Pose, Spring, World, V3};
use crate::smp::{self, System};

/// How the simulation runs (the plugin's INI settings of the same
/// meaning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Physics on (`bEnabled`); off, everything follows its animation.
    pub enabled: bool,
    /// Steps per second at least (`iMinFps`).
    pub min_fps: u32,
    /// Most sub-steps in one frame; the rest of a long frame is dropped
    /// (`iMaxSubSteps`).
    pub max_substeps: u32,
    /// Constraint iterations per sub-step (`iSolverIterations`).
    pub iterations: u32,
    /// 1 is Earth's gravity (`fGravityScale`).
    pub gravity_scale: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            min_fps: 100,
            max_substeps: 4,
            iterations: 10,
            gravity_scale: 1.0,
        }
    }
}

/// Where the New Vegas plugin keeps its settings, in the Data folder.
pub const INI_PATH: &str = "nvse\\plugins\\nvsmpphysics.ini";

impl Settings {
    /// The settings of the plugin's INI (`[Main]`), defaults for what it
    /// leaves out or cannot be read.
    pub fn from_ini(text: &str) -> Self {
        let mut s = Settings::default();
        let mut main = true;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                main = line.eq_ignore_ascii_case("[Main]");
                continue;
            }
            if !main || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.split(';').next().unwrap_or("").trim();
            let int = || value.parse::<u32>().ok();
            match key.trim().to_ascii_lowercase().as_str() {
                "benabled" => s.enabled = value != "0",
                "iminfps" => s.min_fps = int().filter(|v| *v > 0).unwrap_or(s.min_fps),
                "imaxsubsteps" => {
                    s.max_substeps = int().filter(|v| *v > 0).unwrap_or(s.max_substeps)
                }
                "isolveriterations" => {
                    s.iterations = int().filter(|v| *v > 0).unwrap_or(s.iterations)
                }
                "fgravityscale" => {
                    s.gravity_scale = crate::smp::flex_float(value).unwrap_or(s.gravity_scale)
                }
                _ => {}
            }
        }
        s
    }
}

/// A system's bodies on one character.
#[derive(Debug, Clone)]
pub struct Rig {
    pub world: World,
    /// The body of each bone that has one: (bone name, body index).
    pub bones: Vec<(String, usize)>,
    /// Metres per game unit.
    pub scale: f32,
    /// What could not be built, for the log.
    pub warnings: Vec<String>,
}

/// The framework's length scale: metres per game unit (to be confirmed
/// against the New Vegas plugin; Skyrim's FSMP uses about 1/70).
pub const DEFAULT_SCALE: f32 = 1.0 / 70.0;

fn pose_from(t: &smp::Transform, scale: f32) -> Pose {
    Pose {
        position: t.translation.map(|v| v * scale),
        rotation: t.rotation,
    }
}

/// `pose`⁻¹.
fn inverse(pose: &Pose) -> Pose {
    let r = [
        -pose.rotation[0],
        -pose.rotation[1],
        -pose.rotation[2],
        pose.rotation[3],
    ];
    let p = crate::sim::rotate(r, pose.position);
    Pose {
        position: [-p[0], -p[1], -p[2]],
        rotation: r,
    }
}

impl Rig {
    /// Build `system` on bones whose model-space poses (game units)
    /// `bone` gives by name.
    pub fn new(
        system: &System,
        bone: &dyn Fn(&str) -> Option<Pose>,
        scale: f32,
        settings: &Settings,
    ) -> Self {
        let mut world = World::new([0.0, 0.0, -9.8 * settings.gravity_scale]);
        world.iterations = settings.iterations.max(1) as usize;
        let mut bones = Vec::new();
        let mut warnings = Vec::new();
        for b in &system.bones {
            let Some(pose) = bone(&b.name) else {
                warnings.push(format!("bone {:?} is not on the skeleton; skipped", b.name));
                continue;
            };
            let pose = Pose {
                position: pose.position.map(|v| v * scale),
                rotation: pose.rotation,
            };
            let mut body = Body::new(pose, b.mass, b.inertia);
            body.linear_damping = b.linear_damping;
            body.angular_damping = b.angular_damping;
            body.gravity_factor = b.gravity_factor;
            world.bodies.push(body);
            bones.push((b.name.clone(), world.bodies.len() - 1));
        }
        let find = |name: &str| bones.iter().find(|(n, _)| n == name).map(|(_, i)| *i);
        for c in &system.constraints {
            let (Some(a), Some(b)) = (find(&c.body_a), find(&c.body_b)) else {
                warnings.push(format!(
                    "constraint {:?}-{:?}: a body is missing; skipped",
                    c.body_a, c.body_b
                ));
                continue;
            };
            let (pa, pb) = (world.bodies[a].pose, world.bodies[b].pose);
            let rest = |given_a: Option<&smp::Transform>, given_b: Option<&smp::Transform>| {
                let frame_b = given_b.map_or(Pose::IDENTITY, |t| pose_from(t, scale));
                let frame_a = match given_a {
                    Some(t) => pose_from(t, scale),
                    None => inverse(&pa).then(&pb.then(&frame_b)),
                };
                (frame_a, frame_b)
            };
            let joint = match &c.joint {
                smp::Joint::Generic(g) => {
                    let (frame_a, frame_b) = rest(g.frame_in_a.as_ref(), g.frame_in_b.as_ref());
                    let axis = |lower: V3,
                                upper: V3,
                                stiffness: V3,
                                damping: V3,
                                eq: V3,
                                i: usize,
                                springs: bool,
                                linear: bool| Axis {
                        lower: if linear { lower[i] * scale } else { lower[i] },
                        upper: if linear { upper[i] * scale } else { upper[i] },
                        stiffness: if springs { stiffness[i] } else { 0.0 },
                        damping: damping[i],
                        equilibrium: if linear { eq[i] * scale } else { eq[i] },
                    };
                    Joint {
                        a,
                        b,
                        frame_a,
                        frame_b,
                        linear: std::array::from_fn(|i| {
                            axis(
                                g.linear_lower_limit,
                                g.linear_upper_limit,
                                g.linear_stiffness,
                                g.linear_damping,
                                g.linear_equilibrium,
                                i,
                                g.enable_linear_springs,
                                true,
                            )
                        }),
                        angular: std::array::from_fn(|i| {
                            axis(
                                g.angular_lower_limit,
                                g.angular_upper_limit,
                                g.angular_stiffness,
                                g.angular_damping,
                                g.angular_equilibrium,
                                i,
                                g.enable_angular_springs,
                                false,
                            )
                        }),
                        cone: None,
                    }
                }
                smp::Joint::ConeTwist {
                    frame_in_a,
                    frame_in_b,
                    swing_span1,
                    swing_span2,
                    twist_span,
                    limit_softness,
                    ..
                } => {
                    // A ball joint at B's frame with the cone's limits.
                    let (frame_a, frame_b) = rest(frame_in_a.as_ref(), frame_in_b.as_ref());
                    Joint {
                        a,
                        b,
                        frame_a,
                        frame_b,
                        linear: [Axis::LOCKED; 3],
                        angular: [Axis::FREE; 3],
                        cone: Some(Cone {
                            swing_z: *swing_span1,
                            swing_y: *swing_span2,
                            twist: *twist_span,
                            softness: *limit_softness,
                        }),
                    }
                }
                smp::Joint::StiffSpring {
                    min_distance_factor,
                    max_distance_factor,
                    stiffness,
                    damping,
                    equilibrium,
                } => {
                    // Between the bodies' origins, as far apart as they
                    // were when it was made times the factors.
                    let d = (0..3)
                        .map(|i| (pb.position[i] - pa.position[i]).powi(2))
                        .sum::<f32>()
                        .sqrt();
                    world.springs.push(Spring {
                        a,
                        b,
                        anchor_a: [0.0; 3],
                        anchor_b: [0.0; 3],
                        min: d * min_distance_factor,
                        max: d * max_distance_factor,
                        stiffness: *stiffness,
                        damping: *damping,
                        equilibrium: *equilibrium,
                    });
                    continue;
                }
            };
            world.joints.push(joint);
        }
        Self {
            world,
            bones,
            scale,
            warnings,
        }
    }

    /// Advance by a frame of `dt` seconds: kinematic bodies go to the
    /// bones' animated poses (game units, model space) first.
    pub fn step(&mut self, dt: f32, bone: &dyn Fn(&str) -> Option<Pose>, settings: &Settings) {
        if !settings.enabled {
            return;
        }
        for (name, body) in &self.bones {
            if self.world.bodies[*body].is_kinematic() {
                if let Some(p) = bone(name) {
                    let p = Pose {
                        position: p.position.map(|v| v * self.scale),
                        rotation: p.rotation,
                    };
                    self.world.set_kinematic(*body, p);
                }
            }
        }
        let rate = settings.min_fps.max(1) as f32;
        let wanted = (dt * rate).ceil().max(1.0) as u32;
        let substeps = wanted.min(settings.max_substeps.max(1));
        // A frame longer than the allowed sub-steps loses the rest.
        let simulated = dt.min(substeps as f32 / rate);
        self.world.step(simulated, substeps as usize);
    }

    /// The dynamic bodies' poses (game units, model space), by bone name.
    pub fn dynamic_poses(&self) -> impl Iterator<Item = (&str, Pose)> {
        self.bones.iter().filter_map(|(name, i)| {
            let b = &self.world.bodies[*i];
            (!b.is_kinematic()).then(|| {
                (
                    name.as_str(),
                    Pose {
                        position: b.pose.position.map(|v| v / self.scale),
                        rotation: b.pose.rotation,
                    },
                )
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAIN: &str = r#"<system>
  <bone-default><mass>1</mass><inertia x="0.01" y="0.01" z="0.01"/></bone-default>
  <bone name="Spine"><mass>0</mass></bone>
  <bone name="Tail1"/>
  <bone name="Tail2"/>
  <bone name="Missing"/>
  <generic-constraint-default>
    <linearLowerLimit x="0" y="0" z="0"/><linearUpperLimit x="0" y="0" z="0"/>
  </generic-constraint-default>
  <generic-constraint bodyA="Spine" bodyB="Tail1"/>
  <generic-constraint bodyA="Tail1" bodyB="Tail2"/>
  <generic-constraint bodyA="Tail2" bodyB="Missing"/>
  <stiffspring-constraint bodyA="Spine" bodyB="Tail2">
    <minDistanceFactor>0.5</minDistanceFactor>
  </stiffspring-constraint>
</system>"#;

    /// A tail held out level behind a spine: bones 20 game units apart.
    fn skeleton(name: &str) -> Option<Pose> {
        let x = match name {
            "Spine" => 0.0,
            "Tail1" => 20.0,
            "Tail2" => 40.0,
            _ => return None,
        };
        Some(Pose {
            position: [x, 0.0, 100.0],
            ..Pose::IDENTITY
        })
    }

    #[test]
    fn a_tail_hangs_from_its_spine_and_follows_it() {
        let system = smp::parse(CHAIN.as_bytes()).unwrap();
        let settings = Settings::default();
        let mut rig = Rig::new(&system, &skeleton, DEFAULT_SCALE, &settings);
        assert_eq!(rig.bones.len(), 3);
        assert_eq!(rig.world.joints.len(), 2);
        assert_eq!(rig.world.springs.len(), 1);
        assert_eq!(rig.warnings.len(), 2, "{:?}", rig.warnings);
        let mut lowest = f32::MAX;
        for _ in 0..120 {
            rig.step(1.0 / 60.0, &skeleton, &settings);
            lowest = lowest.min(rig.dynamic_poses().nth(1).unwrap().1.position[2]);
        }
        let poses: Vec<(String, Pose)> = rig
            .dynamic_poses()
            .map(|(n, p)| (n.to_string(), p))
            .collect();
        assert_eq!(poses.len(), 2);
        // The joints keep their lengths (20 units) and the tail swung down.
        let tail2 = poses[1].1.position;
        let tail1 = poses[0].1.position;
        let d = |a: V3, b: V3| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        assert!(
            (d(tail1, [0.0, 0.0, 100.0]) - 20.0).abs() < 1.0,
            "{tail1:?}"
        );
        assert!((d(tail2, tail1) - 20.0).abs() < 1.0, "{tail2:?}");
        // Each body turns about its own bone: Tail1 stays where the spine
        // holds it, Tail2 swings down about Tail1 to hang below it.
        assert!((tail1[2] - 100.0).abs() < 0.5, "{tail1:?}");
        assert!(lowest < 81.0, "it swings down: {lowest}");
        // The spine moves up 50: the tail comes along.
        let raised = |n: &str| {
            skeleton(n).map(|mut p| {
                p.position[2] += 50.0;
                p
            })
        };
        for _ in 0..120 {
            rig.step(1.0 / 60.0, &raised, &settings);
        }
        let tail1 = rig.dynamic_poses().next().unwrap().1.position;
        assert!(
            (d(tail1, [0.0, 0.0, 150.0]) - 20.0).abs() < 1.0,
            "{tail1:?}"
        );
    }

    #[test]
    fn settings_come_from_the_plugins_ini() {
        let ini = "; comment\n[Main]\nbEnabled=1\niMinFps=120 ; steps\niMaxSubSteps=6\n\
                   iSolverIterations=x\nfGravityScale=0,5\n[Other]\niMinFps=1\n";
        let s = Settings::from_ini(ini);
        assert!(s.enabled);
        assert_eq!((s.min_fps, s.max_substeps), (120, 6));
        assert_eq!(s.iterations, 10, "unreadable: the default");
        assert_eq!(s.gravity_scale, 0.5);
        assert!(!Settings::from_ini("[Main]\nbEnabled=0").enabled);
    }

    #[test]
    fn long_frames_are_cut_to_the_substep_limit() {
        let system = smp::parse(CHAIN.as_bytes()).unwrap();
        let settings = Settings {
            max_substeps: 2,
            ..Settings::default()
        };
        let mut rig = Rig::new(&system, &skeleton, DEFAULT_SCALE, &settings);
        // A one-second frame simulates only 2 / 100 s.
        rig.step(1.0, &skeleton, &settings);
        let tail1 = rig.dynamic_poses().next().unwrap().1.position;
        assert!(tail1[2] > 99.0, "barely moved: {tail1:?}");
    }
}
