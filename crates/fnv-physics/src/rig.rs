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
//! * Each `per-vertex-shape` / `per-triangle-shape` whose mesh shape the
//!   character wears becomes spheres (see [`crate::collide`]) on the
//!   bodies of the bones that move its vertices most; a bone with no body
//!   yet gets a kinematic one (it follows the animation).
//!
//! Each step, kinematic bodies are moved to their bones' animated poses,
//! the world is advanced at a fixed rate (at most so many sub-steps), and
//! the dynamic bodies' poses are read back for the skinning palette.

use crate::collide::{Filter, Sphere};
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
    /// Collision with the ground under the character (`bGround`).
    pub ground: bool,
    /// The weather's wind moves things (`bWind`), outdoors, and indoors
    /// too with `bWindInInteriors`.
    pub wind: bool,
    pub wind_in_interiors: bool,
    /// Wind strength at the windiest weather, against 9.8 for gravity
    /// (`fWindStrength`).
    pub wind_strength: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            min_fps: 100,
            max_substeps: 4,
            iterations: 10,
            gravity_scale: 1.0,
            ground: true,
            wind: true,
            wind_in_interiors: false,
            wind_strength: 0.08,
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
                "bground" => s.ground = value != "0",
                "bwind" => s.wind = value != "0",
                "bwindininteriors" => s.wind_in_interiors = value != "0",
                "fwindstrength" => {
                    s.wind_strength = crate::smp::flex_float(value).unwrap_or(s.wind_strength)
                }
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

/// A mesh shape a system's collision shapes are built from: its name and
/// its vertices as the character wears it now (model space, game units),
/// each with the bones that move it and their weights.
#[derive(Debug, Clone, Copy)]
pub struct ShapeMesh<'a> {
    pub name: &'a str,
    pub positions: &'a [V3],
    /// Up to four (bone, weight) per vertex, bones as names.
    pub bones: &'a [String],
    pub indices: &'a [[u8; 4]],
    pub weights: &'a [[f32; 4]],
    /// Triangles, three vertex indices each.
    pub triangles: &'a [u32],
}

impl ShapeMesh<'_> {
    /// The bone that moves vertex `v` most and its weight.
    fn heaviest(&self, v: usize) -> Option<(&str, f32)> {
        let (idx, wts) = (self.indices.get(v)?, self.weights.get(v)?);
        let k = (0..4).max_by(|a, b| wts[*a].total_cmp(&wts[*b]))?;
        Some((self.bones.get(idx[k] as usize)?.as_str(), wts[k]))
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
        meshes: &[ShapeMesh<'_>],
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
            body.wind_factor = b.wind_factor;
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
        let mut rig = Self {
            world,
            bones,
            scale,
            warnings,
        };
        rig.add_shapes(system, bone, meshes);
        // The character stands at its model's origin.
        rig.world.collision.ground = settings.ground.then_some(0.0);
        rig
    }

    /// The body of bone `name`, made kinematic at its pose if it has none.
    fn body_of(&mut self, name: &str, bone: &dyn Fn(&str) -> Option<Pose>) -> Option<usize> {
        if let Some((_, i)) = self.bones.iter().find(|(n, _)| n == name) {
            return Some(*i);
        }
        let pose = bone(name)?;
        let pose = Pose {
            position: pose.position.map(|v| v * self.scale),
            rotation: pose.rotation,
        };
        self.world.bodies.push(Body::new(pose, 0.0, [0.0; 3]));
        let i = self.world.bodies.len() - 1;
        self.bones.push((name.to_string(), i));
        Some(i)
    }

    fn add_shapes(
        &mut self,
        system: &System,
        bone: &dyn Fn(&str) -> Option<Pose>,
        meshes: &[ShapeMesh<'_>],
    ) {
        for shape in &system.shapes {
            let Some(mesh) = meshes.iter().find(|m| m.name == shape.name) else {
                continue;
            };
            let index = self.world.collision.filters.len();
            self.world.collision.filters.push(Filter {
                tags: shape.tags.clone(),
                can_collide_with: shape.can_collide_with_tag.clone(),
                no_collide_with: shape.no_collide_with_tag.clone(),
            });
            let threshold = |name: &str| {
                shape
                    .weight_threshold
                    .iter()
                    .find(|(b, _)| b == name)
                    .map_or(0.0, |(_, t)| *t)
            };
            let radius = shape.margin.max(0.0) * self.scale;
            // Every vertex; for triangles, their centres too.
            let mut points: Vec<(V3, usize)> = mesh
                .positions
                .iter()
                .enumerate()
                .map(|(i, p)| (*p, i))
                .collect();
            if shape.kind == crate::smp::ShapeKind::PerTriangle {
                for t in mesh.triangles.chunks_exact(3) {
                    let corners: Option<Vec<V3>> = t
                        .iter()
                        .map(|&v| mesh.positions.get(v as usize).copied())
                        .collect();
                    if let Some(c) = corners {
                        let centre = std::array::from_fn(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0);
                        points.push((centre, t[0] as usize));
                    }
                }
            }
            for (p, v) in points {
                let Some((name, weight)) = mesh.heaviest(v) else {
                    continue;
                };
                if weight < threshold(name) {
                    continue;
                }
                let name = name.to_string();
                let Some(body) = self.body_of(&name, bone) else {
                    continue;
                };
                let b = &self.world.bodies[body];
                let world = p.map(|x| x * self.scale);
                let local = inverse(&b.pose).point(world);
                self.world.collision.spheres.push(Sphere {
                    body,
                    local,
                    radius,
                    shape: index,
                });
            }
        }
        // Bones and shapes that may not touch some bones.
        for b in &system.bones {
            let Some(own) = self
                .bones
                .iter()
                .find(|(n, _)| *n == b.name)
                .map(|(_, i)| *i)
            else {
                continue;
            };
            for other in &b.no_collide_with_bone {
                if let Some((_, j)) = self.bones.iter().find(|(n, _)| n == other) {
                    self.world.collision.body_pairs.push((own, *j));
                }
            }
        }
        let shapes_made: Vec<&crate::smp::Shape> = system
            .shapes
            .iter()
            .filter(|sh| meshes.iter().any(|m| m.name == sh.name))
            .collect();
        for (index, shape) in shapes_made.iter().enumerate() {
            for other in &shape.no_collide_with_bone {
                if let Some((_, j)) = self.bones.iter().find(|(n, _)| n == other) {
                    self.world.collision.shape_bodies.push((index, *j));
                }
            }
        }
        self.world.collision.prepare();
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

    /// Set the wind: `direction` a unit vector in the character's space,
    /// `speed` the weather's (0 to 1), `interior` whether the character
    /// is indoors.
    pub fn set_wind(&mut self, direction: V3, speed: f32, interior: bool, settings: &Settings) {
        let blows = settings.wind && (!interior || settings.wind_in_interiors);
        let a = if blows {
            9.8 * settings.wind_strength * speed.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.world.wind = direction.map(|d| d * a);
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
        let mut rig = Rig::new(&system, &skeleton, DEFAULT_SCALE, &settings, &[]);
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
    fn shapes_collide_by_their_tags() {
        let system = smp::parse(
            br#"<system>
              <bone name="Ball"><mass>1</mass><inertia x="1" y="1" z="1"/></bone>
              <per-vertex-shape name="FloorMesh"><margin>10</margin><tag>body</tag></per-vertex-shape>
              <per-vertex-shape name="BallMesh"><margin>10</margin><tag>cape</tag></per-vertex-shape>
            </system>"#,
        )
        .unwrap();
        let skeleton = |name: &str| {
            let z = match name {
                "Floor" => 0.0,
                "Ball" => 50.0,
                _ => return None,
            };
            Some(Pose {
                position: [0.0, 0.0, z],
                ..Pose::IDENTITY
            })
        };
        let names = |n: &str| vec![n.to_string()];
        let (floor_bones, ball_bones) = (names("Floor"), names("Ball"));
        let one = [[0u8; 4]];
        let full = [[1.0f32, 0.0, 0.0, 0.0]];
        let meshes = [
            ShapeMesh {
                name: "FloorMesh",
                positions: &[[0.0, 0.0, 0.0]],
                bones: &floor_bones,
                indices: &one,
                weights: &full,
                triangles: &[],
            },
            ShapeMesh {
                name: "BallMesh",
                positions: &[[0.0, 0.0, 50.0]],
                bones: &ball_bones,
                indices: &one,
                weights: &full,
                triangles: &[],
            },
        ];
        let settings = Settings::default();
        let mut rig = Rig::new(&system, &skeleton, DEFAULT_SCALE, &settings, &meshes);
        // The floor's bone got a kinematic body for its sphere.
        assert_eq!(rig.bones.len(), 2);
        assert_eq!(rig.world.collision.spheres.len(), 2);
        for _ in 0..120 {
            rig.step(1.0 / 60.0, &skeleton, &settings);
        }
        let z = rig.dynamic_poses().next().unwrap().1.position[2];
        assert!((z - 20.0).abs() < 1.0, "rests on the floor: {z}");
    }

    #[test]
    fn settings_come_from_the_plugins_ini() {
        let ini = "; comment\n[Main]\nbEnabled=1\niMinFps=120 ; steps\niMaxSubSteps=6\n\
                   iSolverIterations=x\nfGravityScale=0,5\nbWindInInteriors=1\nfWindStrength=0.2\n\
                   [Other]\niMinFps=1\n";
        let s = Settings::from_ini(ini);
        assert!(s.enabled);
        assert_eq!((s.min_fps, s.max_substeps), (120, 6));
        assert_eq!(s.iterations, 10, "unreadable: the default");
        assert_eq!(s.gravity_scale, 0.5);
        assert!(s.wind && s.wind_in_interiors);
        assert_eq!(s.wind_strength, 0.2);
        assert!(!Settings::from_ini("[Main]\nbEnabled=0").enabled);
    }

    #[test]
    fn the_wind_blows_outdoors() {
        let system = smp::parse(CHAIN.as_bytes()).unwrap();
        let settings = Settings::default();
        let mut rig = Rig::new(&system, &skeleton, DEFAULT_SCALE, &settings, &[]);
        rig.set_wind([0.0, 1.0, 0.0], 1.0, false, &settings);
        assert!((rig.world.wind[1] - 9.8 * 0.08).abs() < 1e-5);
        rig.set_wind([0.0, 1.0, 0.0], 1.0, true, &settings);
        assert_eq!(rig.world.wind, [0.0; 3], "not indoors by default");
    }

    #[test]
    fn long_frames_are_cut_to_the_substep_limit() {
        let system = smp::parse(CHAIN.as_bytes()).unwrap();
        let settings = Settings {
            max_substeps: 2,
            ..Settings::default()
        };
        let mut rig = Rig::new(&system, &skeleton, DEFAULT_SCALE, &settings, &[]);
        // A one-second frame simulates only 2 / 100 s.
        rig.step(1.0, &skeleton, &settings);
        let tail1 = rig.dynamic_poses().next().unwrap().1.position;
        assert!(tail1[2] > 99.0, "barely moved: {tail1:?}");
    }
}
