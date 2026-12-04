//! The rigid-body solver: bodies on bones, joined by constraints, stepped
//! at a fixed rate.
//!
//! It is a position-based solver (extended position-based dynamics, as in
//! Müller et al., "Detailed Rigid Body Simulation with Extended Position
//! Based Dynamics", 2020): each sub-step predicts every body's motion,
//! moves bodies directly to satisfy the constraints (springs become
//! constraints with compliance, the inverse of their stiffness), then
//! takes velocities from the motion. It is unconditionally stable at the
//! framework's rates and needs no tuning of its own; its parameters are
//! the format's (Bullet's) units: masses in kilograms, lengths in metres,
//! stiffness in newtons per metre (or per radian), damping as the
//! fraction of relative velocity removed per second.
//!
//! Bodies with no mass are *kinematic*: the animation moves them
//! ([`World::set_kinematic`]) and they pull on the bodies joined to them.
//!
//! The generic constraint works in body A's constraint frame: for each
//! linear axis and each rotation axis, a lower limit above the upper one
//! leaves the axis free (a spring may still pull it towards its
//! equilibrium), equal limits lock it, and a range keeps it inside. Rotation
//! about each axis is measured as the components of the rotation vector of
//! B's frame relative to A's (a close match to the Euler angles Bullet
//! uses for the small angles springs and limits work with).

/// A 3-vector.
pub type V3 = [f32; 3];
/// A quaternion (x, y, z, w).
pub type Q = [f32; 4];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}

/// Quaternion product `a * b` (b applied first).
pub fn qmul(a: Q, b: Q) -> Q {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn conj(q: Q) -> Q {
    [-q[0], -q[1], -q[2], q[3]]
}
fn normalize(q: Q) -> Q {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 0.0 && l.is_finite() {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}
/// `v` rotated by `q`.
pub fn rotate(q: Q, v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}
/// The rotation vector (axis times angle) of `q`.
fn log(q: Q) -> V3 {
    let q = if q[3] < 0.0 { scale4(q, -1.0) } else { q };
    let s = length([q[0], q[1], q[2]]);
    if s < 1e-9 {
        return scale([q[0], q[1], q[2]], 2.0);
    }
    let angle = 2.0 * s.atan2(q[3]);
    scale([q[0], q[1], q[2]], angle / s)
}
fn scale4(q: Q, s: f32) -> Q {
    [q[0] * s, q[1] * s, q[2] * s, q[3] * s]
}
/// `q` turned by the small rotation vector `w` (applied in world space).
fn turn(q: Q, w: V3) -> Q {
    let d = qmul([w[0], w[1], w[2], 0.0], q);
    normalize([
        q[0] + 0.5 * d[0],
        q[1] + 0.5 * d[1],
        q[2] + 0.5 * d[2],
        q[3] + 0.5 * d[3],
    ])
}

/// A position and orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: V3,
    pub rotation: Q,
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };

    /// A point given in this pose's frame, in the world.
    pub fn point(&self, p: V3) -> V3 {
        add(self.position, rotate(self.rotation, p))
    }

    /// `self ∘ local`: `local` given in this pose's frame.
    pub fn then(&self, local: &Pose) -> Pose {
        Pose {
            position: self.point(local.position),
            rotation: normalize(qmul(self.rotation, local.rotation)),
        }
    }
}

/// A rigid body.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    pub pose: Pose,
    pub velocity: V3,
    pub angular_velocity: V3,
    /// 0 for a kinematic body.
    pub inverse_mass: f32,
    /// Inverse of the inertia about each local axis (0: does not turn).
    pub inverse_inertia: V3,
    /// Fraction of velocity removed per second.
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_factor: f32,
    previous: Pose,
    /// For a kinematic body: where it is to be at the end of the step.
    target: Option<Pose>,
    /// The inverse inertia in world space, rows; refreshed each sub-step
    /// (a body turns little within one).
    world_inverse_inertia: [V3; 3],
}

impl Body {
    /// A body of `mass` (0: kinematic) and `inertia` (each local axis;
    /// 0 lets the mass decide, as a 1-unit sphere's would).
    pub fn new(pose: Pose, mass: f32, inertia: V3) -> Self {
        let inverse_mass = if mass > 0.0 && mass.is_finite() {
            1.0 / mass
        } else {
            0.0
        };
        let inverse_inertia = if inverse_mass == 0.0 {
            [0.0; 3]
        } else {
            inertia.map(|i| {
                let i = if i > 0.0 && i.is_finite() {
                    i
                } else {
                    0.4 * mass
                };
                1.0 / i
            })
        };
        Self {
            pose,
            velocity: [0.0; 3],
            angular_velocity: [0.0; 3],
            inverse_mass,
            inverse_inertia,
            linear_damping: 0.0,
            angular_damping: 0.0,
            gravity_factor: 1.0,
            previous: pose,
            target: None,
            world_inverse_inertia: [[0.0; 3]; 3],
        }
        .refreshed()
    }

    /// With its world-space inverse inertia brought up to date.
    fn refreshed(mut self) -> Self {
        self.refresh();
        self
    }

    fn refresh(&mut self) {
        // R · diag(inverse inertia) · Rᵀ.
        let cols: [V3; 3] = std::array::from_fn(|i| rotate(self.pose.rotation, unit(i)));
        self.world_inverse_inertia = std::array::from_fn(|r| {
            std::array::from_fn(|c| {
                (0..3)
                    .map(|k| cols[k][r] * self.inverse_inertia[k] * cols[k][c])
                    .sum()
            })
        });
    }

    pub fn is_kinematic(&self) -> bool {
        self.inverse_mass == 0.0
    }

    /// The inverse inertia applied to a world-space vector.
    fn inverse_inertia_times(&self, w: V3) -> V3 {
        let m = &self.world_inverse_inertia;
        [dot(m[0], w), dot(m[1], w), dot(m[2], w)]
    }

    /// Generalised inverse mass for a push along `n` at `r` from the
    /// centre (both world space).
    fn weight(&self, r: V3, n: V3) -> f32 {
        let rn = cross(r, n);
        self.inverse_mass + dot(rn, self.inverse_inertia_times(rn))
    }

    /// Generalised inverse mass for a turn about `n`.
    fn angular_weight(&self, n: V3) -> f32 {
        dot(n, self.inverse_inertia_times(n))
    }

    fn push(&mut self, impulse: V3, r: V3) {
        self.pose.position = add(self.pose.position, scale(impulse, self.inverse_mass));
        let w = self.inverse_inertia_times(cross(r, impulse));
        self.pose.rotation = turn(self.pose.rotation, w);
    }

    fn twist(&mut self, impulse: V3) {
        let w = self.inverse_inertia_times(impulse);
        self.pose.rotation = turn(self.pose.rotation, w);
    }
}

/// One axis of a generic constraint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// Lower above upper: free; equal: locked; else a range.
    pub lower: f32,
    pub upper: f32,
    /// A spring towards `equilibrium` (0: none).
    pub stiffness: f32,
    /// Fraction of relative velocity along the axis removed per second.
    pub damping: f32,
    pub equilibrium: f32,
}

impl Axis {
    pub const FREE: Axis = Axis {
        lower: 1.0,
        upper: -1.0,
        stiffness: 0.0,
        damping: 0.0,
        equilibrium: 0.0,
    };
    pub const LOCKED: Axis = Axis {
        lower: 0.0,
        upper: 0.0,
        stiffness: 0.0,
        damping: 0.0,
        equilibrium: 0.0,
    };
}

/// A generic 6-degree-of-freedom constraint between two bodies.
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    pub a: usize,
    pub b: usize,
    /// The constraint frame in each body's space.
    pub frame_a: Pose,
    pub frame_b: Pose,
    pub linear: [Axis; 3],
    pub angular: [Axis; 3],
}

/// Bodies and joints, stepped together.
#[derive(Debug, Clone, Default)]
pub struct World {
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
    /// Acceleration of gravity (world space, metres per second squared).
    pub gravity: V3,
    /// Position iterations per sub-step.
    pub iterations: usize,
}

impl World {
    pub fn new(gravity: V3) -> Self {
        Self {
            gravity,
            iterations: 1,
            ..Default::default()
        }
    }

    /// Where kinematic body `body` must be at the end of the next step.
    pub fn set_kinematic(&mut self, body: usize, pose: Pose) {
        if let Some(b) = self.bodies.get_mut(body) {
            b.target = Some(pose);
        }
    }

    /// Advance by `dt` seconds in `substeps` equal sub-steps.
    pub fn step(&mut self, dt: f32, substeps: usize) {
        if !(dt > 0.0 && dt.is_finite()) || substeps == 0 {
            return;
        }
        let h = dt / substeps as f32;
        // Kinematic bodies move evenly from where they are to their targets.
        let starts: Vec<Pose> = self.bodies.iter().map(|b| b.pose).collect();
        for s in 0..substeps {
            let t = (s + 1) as f32 / substeps as f32;
            for (b, start) in self.bodies.iter_mut().zip(&starts) {
                b.previous = b.pose;
                match (b.is_kinematic(), b.target) {
                    (true, Some(target)) => {
                        b.pose.position = add(
                            start.position,
                            scale(sub(target.position, start.position), t),
                        );
                        b.pose.rotation = nlerp(start.rotation, target.rotation, t);
                    }
                    (true, None) => {}
                    (false, _) => {
                        b.velocity = add(b.velocity, scale(self.gravity, h * b.gravity_factor));
                        b.pose.position = add(b.pose.position, scale(b.velocity, h));
                        b.pose.rotation = turn(b.pose.rotation, scale(b.angular_velocity, h));
                        b.refresh();
                    }
                }
            }
            for _ in 0..self.iterations.max(1) {
                for j in 0..self.joints.len() {
                    self.solve(j, h);
                }
            }
            for b in &mut self.bodies {
                b.velocity = scale(sub(b.pose.position, b.previous.position), 1.0 / h);
                let dq = qmul(b.pose.rotation, conj(b.previous.rotation));
                let w = scale([dq[0], dq[1], dq[2]], 2.0 / h);
                b.angular_velocity = if dq[3] >= 0.0 { w } else { scale(w, -1.0) };
                if !b.is_kinematic() {
                    b.velocity =
                        scale(b.velocity, (1.0 - b.linear_damping).clamp(0.0, 1.0).powf(h));
                    b.angular_velocity = scale(
                        b.angular_velocity,
                        (1.0 - b.angular_damping).clamp(0.0, 1.0).powf(h),
                    );
                }
            }
            for j in 0..self.joints.len() {
                self.damp(j, h);
            }
        }
        for b in &mut self.bodies {
            b.target = None;
        }
    }

    /// Both bodies of a joint, mutably.
    fn pair(&mut self, a: usize, b: usize) -> Option<(&mut Body, &mut Body)> {
        if a == b || a >= self.bodies.len() || b >= self.bodies.len() {
            return None;
        }
        if a < b {
            let (lo, hi) = self.bodies.split_at_mut(b);
            Some((&mut lo[a], &mut hi[0]))
        } else {
            let (lo, hi) = self.bodies.split_at_mut(a);
            Some((&mut hi[0], &mut lo[b]))
        }
    }

    fn solve(&mut self, j: usize, h: f32) {
        let Some(joint) = self.joints.get(j) else {
            return;
        };
        let (ia, ib) = (joint.a, joint.b);
        let (frame_a, frame_b) = (joint.frame_a, joint.frame_b);
        let (linear, angular) = (joint.linear, joint.angular);
        let Some((a, b)) = self.pair(ia, ib) else {
            return;
        };
        let alpha = 1.0 / (h * h);
        // Rotation first (it moves the anchors), then position; each
        // block measures once and corrects its three axes in turn.
        let fa = a.pose.then(&frame_a);
        let fb_rot = qmul(b.pose.rotation, frame_b.rotation);
        let rel = log(qmul(conj(fa.rotation), fb_rot));
        for (axis, limits) in angular.iter().enumerate() {
            if let Some((c, compliance)) = target(limits, rel[axis]) {
                let n = rotate(fa.rotation, unit(axis));
                let w = a.angular_weight(n) + b.angular_weight(n);
                let alpha = compliance * alpha;
                if w + alpha > 0.0 {
                    let lambda = -c / (w + alpha);
                    a.twist(scale(n, -lambda));
                    b.twist(scale(n, lambda));
                }
            }
        }
        let fa = a.pose.then(&frame_a);
        let pb = b.pose.point(frame_b.position);
        let d = rotate(conj(fa.rotation), sub(pb, fa.position));
        let ra = sub(fa.position, a.pose.position);
        let rb = sub(pb, b.pose.position);
        for (axis, limits) in linear.iter().enumerate() {
            if let Some((c, compliance)) = target(limits, d[axis]) {
                let n = rotate(fa.rotation, unit(axis));
                let w = a.weight(ra, n) + b.weight(rb, n);
                let alpha = compliance * alpha;
                if w + alpha > 0.0 {
                    let lambda = -c / (w + alpha);
                    a.push(scale(n, -lambda), ra);
                    b.push(scale(n, lambda), rb);
                }
            }
        }
    }

    /// Joint damping: remove a fraction of the relative velocity along
    /// each damped axis.
    fn damp(&mut self, j: usize, h: f32) {
        let Some(joint) = self.joints.get(j) else {
            return;
        };
        let (ia, ib, frame_a) = (joint.a, joint.b, joint.frame_a);
        let (linear, angular) = (joint.linear, joint.angular);
        if linear.iter().chain(&angular).all(|x| x.damping <= 0.0) {
            return;
        }
        let Some((a, b)) = self.pair(ia, ib) else {
            return;
        };
        let fa = a.pose.then(&frame_a);
        for axis in 0..3 {
            let n = rotate(fa.rotation, unit(axis));
            let lin = linear[axis].damping;
            if lin > 0.0 {
                let rel = dot(sub(b.velocity, a.velocity), n);
                let w = a.inverse_mass + b.inverse_mass;
                if w > 0.0 {
                    let dv = rel * (1.0 - (1.0 - lin.min(1.0)).powf(h));
                    a.velocity = add(a.velocity, scale(n, dv * a.inverse_mass / w));
                    b.velocity = sub(b.velocity, scale(n, dv * b.inverse_mass / w));
                }
            }
            let ang = angular[axis].damping;
            if ang > 0.0 {
                let rel = dot(sub(b.angular_velocity, a.angular_velocity), n);
                let (wa, wb) = (a.angular_weight(n), b.angular_weight(n));
                if wa + wb > 0.0 {
                    let dv = rel * (1.0 - (1.0 - ang.min(1.0)).powf(h));
                    a.angular_velocity = add(a.angular_velocity, scale(n, dv * wa / (wa + wb)));
                    b.angular_velocity = sub(b.angular_velocity, scale(n, dv * wb / (wa + wb)));
                }
            }
        }
    }
}

fn unit(axis: usize) -> V3 {
    let mut v = [0.0; 3];
    v[axis] = 1.0;
    v
}

fn nlerp(a: Q, b: Q, t: f32) -> Q {
    let b = if a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] < 0.0 {
        scale4(b, -1.0)
    } else {
        b
    };
    normalize([
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ])
}

/// For an axis at `value`: how far it is from where it must be, and the
/// compliance of that correction (0: rigid), or `None` if it may stay.
fn target(axis: &Axis, value: f32) -> Option<(f32, f32)> {
    let limited = axis.lower <= axis.upper;
    if limited && value < axis.lower {
        return Some((value - axis.lower, 0.0));
    }
    if limited && value > axis.upper {
        return Some((value - axis.upper, 0.0));
    }
    (axis.stiffness > 0.0).then(|| (value - axis.equilibrium, 1.0 / axis.stiffness))
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: V3 = [0.0, 0.0, -9.8];

    #[test]
    fn bodies_fall_and_kinematic_bodies_follow() {
        let mut w = World::new(G);
        w.bodies.push(Body::new(Pose::IDENTITY, 1.0, [0.0; 3]));
        w.bodies.push(Body::new(Pose::IDENTITY, 0.0, [0.0; 3]));
        w.set_kinematic(
            1,
            Pose {
                position: [1.0, 0.0, 0.0],
                ..Pose::IDENTITY
            },
        );
        w.step(0.5, 50);
        w.step(0.5, 50);
        // z = -g t² / 2, to the integrator's first-order error.
        assert!((w.bodies[0].pose.position[2] + 4.9).abs() < 0.1);
        assert_eq!(w.bodies[1].pose.position, [1.0, 0.0, 0.0]);
        // Without a new target, it stays.
        w.step(0.1, 10);
        assert_eq!(w.bodies[1].pose.position, [1.0, 0.0, 0.0]);
    }

    /// A kinematic anchor and a bob hanging 1 m from it on a ball joint.
    fn pendulum() -> World {
        let mut w = World::new(G);
        w.iterations = 4;
        w.bodies.push(Body::new(Pose::IDENTITY, 0.0, [0.0; 3]));
        // Start swung out level with the anchor.
        w.bodies.push(Body::new(
            Pose {
                position: [1.0, 0.0, 0.0],
                ..Pose::IDENTITY
            },
            1.0,
            [0.01; 3],
        ));
        w.joints.push(Joint {
            a: 0,
            b: 1,
            frame_a: Pose::IDENTITY,
            frame_b: Pose {
                position: [-1.0, 0.0, 0.0],
                ..Pose::IDENTITY
            },
            linear: [Axis::LOCKED; 3],
            angular: [Axis::FREE; 3],
        });
        w
    }

    #[test]
    fn a_pendulum_keeps_its_length_and_swings() {
        let mut w = pendulum();
        let mut lowest: f32 = 0.0;
        for _ in 0..60 {
            w.step(1.0 / 60.0, 4);
            let p = w.bodies[1].pose.position;
            assert!((length(p) - 1.0).abs() < 0.02, "length {}", length(p));
            lowest = lowest.min(p[2]);
        }
        // It swung down through the bottom.
        assert!(lowest < -0.95, "{lowest}");
    }

    #[test]
    fn springs_settle_at_their_equilibrium() {
        let mut w = World::new([0.0; 3]);
        w.bodies.push(Body::new(Pose::IDENTITY, 0.0, [0.0; 3]));
        w.bodies.push(Body::new(
            Pose {
                position: [0.5, 0.0, 0.0],
                ..Pose::IDENTITY
            },
            1.0,
            [0.0; 3],
        ));
        let spring = Axis {
            stiffness: 50.0,
            damping: 0.9,
            equilibrium: 0.2,
            ..Axis::FREE
        };
        w.joints.push(Joint {
            a: 0,
            b: 1,
            frame_a: Pose::IDENTITY,
            frame_b: Pose::IDENTITY,
            linear: [spring, Axis::LOCKED, Axis::LOCKED],
            angular: [Axis::LOCKED; 3],
        });
        for _ in 0..600 {
            w.step(1.0 / 60.0, 2);
        }
        let x = w.bodies[1].pose.position[0];
        assert!((x - 0.2).abs() < 0.01, "{x}");
    }

    #[test]
    fn limits_hold_a_range() {
        let mut w = World::new(G);
        w.bodies.push(Body::new(Pose::IDENTITY, 0.0, [0.0; 3]));
        w.bodies.push(Body::new(Pose::IDENTITY, 1.0, [0.0; 3]));
        let range = Axis {
            lower: -0.3,
            upper: 0.3,
            ..Axis::FREE
        };
        w.joints.push(Joint {
            a: 0,
            b: 1,
            frame_a: Pose::IDENTITY,
            frame_b: Pose::IDENTITY,
            linear: [Axis::LOCKED, Axis::LOCKED, range],
            angular: [Axis::LOCKED; 3],
        });
        for _ in 0..120 {
            w.step(1.0 / 60.0, 2);
        }
        // Gravity pulls it down to the lower limit and no further.
        let z = w.bodies[1].pose.position[2];
        assert!((z + 0.3).abs() < 0.01, "{z}");
    }

    #[test]
    fn rotations_and_logs_agree() {
        let half = std::f32::consts::FRAC_PI_4.sin();
        let q = [0.0, 0.0, half, half]; // 90° about Z
        let r = rotate(q, [1.0, 0.0, 0.0]);
        assert!((r[0]).abs() < 1e-6 && (r[1] - 1.0).abs() < 1e-6);
        let l = log(q);
        assert!((l[2] - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        // Bad input stays finite.
        let mut w = World::new(G);
        w.bodies
            .push(Body::new(Pose::IDENTITY, f32::NAN, [f32::NAN; 3]));
        w.step(f32::NAN, 4);
        w.step(0.1, 0);
        w.joints.push(Joint {
            a: 0,
            b: 7,
            frame_a: Pose::IDENTITY,
            frame_b: Pose::IDENTITY,
            linear: [Axis::LOCKED; 3],
            angular: [Axis::LOCKED; 3],
        });
        w.step(0.1, 2);
        assert!(w.bodies[0].pose.position.iter().all(|v| v.is_finite()));
    }
}
