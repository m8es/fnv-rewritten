//! Collision between the shapes of a system: a cape against the body it
//! hangs on, hair against the shoulders.
//!
//! A shape (`per-vertex-shape`, `per-triangle-shape`) is made of spheres
//! carried by bodies: one at each vertex of the mesh shape (and, for a
//! per-triangle shape, one more at each triangle's centre), each on the
//! body of the bone that moves that vertex most, with the shape's margin
//! as its radius. Spheres of two shapes that may collide and overlap are
//! pushed apart, moving their bodies (a kinematic body, such as one
//! following the animated body, does not give way). Spheres of one shape
//! never collide with each other, nor do spheres on the same body.
//!
//! Who may collide with whom follows the format's tags: a shape collides
//! with another if each lets the other in: when a shape lists
//! `can-collide-with-tag`, the other must carry one of those tags, and
//! when it lists `no-collide-with-tag`, the other must carry none of them.
//!
//! Overlaps are found with a uniform grid (cells as wide as the largest
//! sphere's diameter), so the cost grows with the number of spheres, not
//! its square.

use crate::sim::{Body, V3};
use std::collections::HashMap;

/// A sphere on a body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere {
    pub body: usize,
    /// Its centre in the body's space (metres).
    pub local: V3,
    pub radius: f32,
    /// Which shape it belongs to (index into the filters).
    pub shape: usize,
}

/// A shape's collision tags.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    pub tags: Vec<String>,
    pub can_collide_with: Vec<String>,
    pub no_collide_with: Vec<String>,
}

impl Filter {
    fn lets_in(&self, other: &Filter) -> bool {
        let has = |list: &[String]| other.tags.iter().any(|t| list.contains(t));
        (self.can_collide_with.is_empty() || has(&self.can_collide_with))
            && !has(&self.no_collide_with)
    }

    /// Whether shapes with these filters collide.
    pub fn collides(&self, other: &Filter) -> bool {
        self.lets_in(other) && other.lets_in(self)
    }
}

/// Spheres and which of their shapes collide.
#[derive(Debug, Clone, Default)]
pub struct Collision {
    pub spheres: Vec<Sphere>,
    pub filters: Vec<Filter>,
    /// The ground under the character: no sphere goes below this height
    /// (metres, the world's Z), when set (the plugin's `bGround`).
    pub ground: Option<f32>,
    /// Pairs of bodies whose spheres never collide (`no-collide-with-bone`
    /// on a bone), smaller index first.
    pub body_pairs: Vec<(usize, usize)>,
    /// (shape, body): the shape's spheres never collide with that body's
    /// (`no-collide-with-bone` on a shape).
    pub shape_bodies: Vec<(usize, usize)>,
    /// Per pair of shapes (row-major, `filters.len()` square): whether
    /// they collide. Filled by [`Collision::prepare`].
    pairs: Vec<bool>,
    /// Scratch for the grid, kept between steps to avoid reallocating.
    grid: HashMap<(i32, i32, i32), Vec<u32>>,
    centres: Vec<V3>,
}

impl Collision {
    /// Work out which shapes collide; call after changing the filters or
    /// exclusions.
    pub fn prepare(&mut self) {
        for p in &mut self.body_pairs {
            *p = (p.0.min(p.1), p.0.max(p.1));
        }
        self.body_pairs.sort_unstable();
        self.body_pairs.dedup();
        self.shape_bodies.sort_unstable();
        self.shape_bodies.dedup();
        let n = self.filters.len();
        self.pairs = (0..n * n)
            .map(|k| {
                let (i, j) = (k / n, k % n);
                i != j && self.filters[i].collides(&self.filters[j])
            })
            .collect();
    }

    fn excluded(&self, a: &Sphere, b: &Sphere) -> bool {
        let pair = (a.body.min(b.body), a.body.max(b.body));
        self.body_pairs.binary_search(&pair).is_ok()
            || self.shape_bodies.binary_search(&(a.shape, b.body)).is_ok()
            || self.shape_bodies.binary_search(&(b.shape, a.body)).is_ok()
    }

    fn may_collide(&self, a: usize, b: usize) -> bool {
        let n = self.filters.len();
        self.pairs.get(a * n + b).copied().unwrap_or(false)
    }

    /// Push overlapping spheres apart, moving `bodies`.
    pub fn solve(&mut self, bodies: &mut [Body]) {
        if let Some(ground) = self.ground {
            for s in &self.spheres {
                if let Some(b) = bodies.get_mut(s.body) {
                    let c = b.pose.point(s.local);
                    let depth = ground + s.radius - c[2];
                    if depth > 0.0 && !b.is_kinematic() {
                        b.lift(c, depth);
                    }
                }
            }
        }
        if self.spheres.is_empty() || self.pairs.is_empty() {
            return;
        }
        let largest = self.spheres.iter().map(|s| s.radius).fold(0.0f32, f32::max);
        if largest.is_nan() || largest <= 0.0 {
            return;
        }
        let cell = 2.0 * largest;
        // Cells are kept (with their lists' room) from step to step; ones
        // left behind as things move are dropped now and then.
        if self.grid.len() > 4 * self.spheres.len() {
            self.grid.clear();
        }
        for list in self.grid.values_mut() {
            list.clear();
        }
        self.centres.clear();
        for (i, s) in self.spheres.iter().enumerate() {
            let c = bodies
                .get(s.body)
                .map_or([0.0; 3], |b| b.pose.point(s.local));
            self.centres.push(c);
            let key = cell_of(c, cell);
            self.grid.entry(key).or_default().push(i as u32);
        }
        for i in 0..self.spheres.len() {
            let a = self.spheres[i];
            let (x, y, z) = cell_of(self.centres[i], cell);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(list) = self.grid.get(&(x + dx, y + dy, z + dz)) else {
                            continue;
                        };
                        for &j in list {
                            let j = j as usize;
                            // Each pair once.
                            if j <= i {
                                continue;
                            }
                            let b = self.spheres[j];
                            if a.body == b.body
                                || !self.may_collide(a.shape, b.shape)
                                || self.excluded(&a, &b)
                            {
                                continue;
                            }
                            push_apart(bodies, &a, &b);
                        }
                    }
                }
            }
        }
    }
}

fn cell_of(p: V3, cell: f32) -> (i32, i32, i32) {
    let f = |v: f32| (v / cell).floor().clamp(-1e9, 1e9) as i32;
    (f(p[0]), f(p[1]), f(p[2]))
}

/// Separate two spheres if they overlap (their bodies' current poses).
fn push_apart(bodies: &mut [Body], a: &Sphere, b: &Sphere) {
    let (Some(ba), Some(bb)) = (bodies.get(a.body), bodies.get(b.body)) else {
        return;
    };
    let pa = ba.pose.point(a.local);
    let pb = bb.pose.point(b.local);
    let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let depth = a.radius + b.radius - dist;
    if depth <= 0.0 || dist < 1e-9 {
        return;
    }
    let n = [d[0] / dist, d[1] / dist, d[2] / dist];
    crate::sim::separate(bodies, a.body, pa, b.body, pb, n, depth);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Pose;

    fn filter(tags: &[&str], can: &[&str], no: &[&str]) -> Filter {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        Filter {
            tags: v(tags),
            can_collide_with: v(can),
            no_collide_with: v(no),
        }
    }

    #[test]
    fn the_ground_holds_spheres_up() {
        let mut bodies = vec![Body::new(
            Pose {
                position: [0.0, 0.0, 0.05],
                ..Pose::IDENTITY
            },
            1.0,
            [0.0; 3],
        )];
        let mut c = Collision {
            spheres: vec![Sphere {
                body: 0,
                local: [0.0; 3],
                radius: 0.1,
                shape: 0,
            }],
            filters: vec![Filter::default()],
            ground: Some(0.0),
            ..Default::default()
        };
        c.prepare();
        c.solve(&mut bodies);
        assert!((bodies[0].pose.position[2] - 0.1).abs() < 1e-5);
    }

    #[test]
    fn tags_decide_who_collides() {
        let body = filter(&["body"], &[], &[]);
        let cape = filter(&["cape"], &["body"], &[]);
        let hair = filter(&["hair"], &[], &["cape"]);
        assert!(cape.collides(&body));
        assert!(!cape.collides(&hair), "the cape only lets the body in");
        assert!(hair.collides(&body));
        assert!(!hair.collides(&filter(&["cape"], &[], &[])));
    }

    #[test]
    fn overlapping_spheres_are_pushed_apart() {
        let mut bodies = vec![
            // The animated body: kinematic.
            Body::new(Pose::IDENTITY, 0.0, [0.0; 3]),
            Body::new(
                Pose {
                    position: [0.15, 0.0, 0.0],
                    ..Pose::IDENTITY
                },
                1.0,
                [0.0; 3],
            ),
        ];
        let mut c = Collision {
            spheres: vec![
                Sphere {
                    body: 0,
                    local: [0.0; 3],
                    radius: 0.1,
                    shape: 0,
                },
                Sphere {
                    body: 1,
                    local: [0.0; 3],
                    radius: 0.1,
                    shape: 1,
                },
            ],
            filters: vec![filter(&["body"], &[], &[]), filter(&["cape"], &[], &[])],
            ..Default::default()
        };
        c.prepare();
        c.solve(&mut bodies);
        assert_eq!(
            bodies[0].pose.position, [0.0; 3],
            "kinematic: does not move"
        );
        assert!((bodies[1].pose.position[0] - 0.2).abs() < 1e-5);
        // Bones that may not collide pass through each other.
        bodies[1].pose.position = [0.15, 0.0, 0.0];
        c.body_pairs.push((1, 0));
        c.prepare();
        c.solve(&mut bodies);
        assert_eq!(bodies[1].pose.position[0], 0.15);
        c.body_pairs.clear();
        // So do a shape and a bone it may not touch.
        c.shape_bodies.push((1, 0));
        c.prepare();
        c.solve(&mut bodies);
        assert_eq!(bodies[1].pose.position[0], 0.15);
        c.shape_bodies.clear();
        // Shapes that may not collide pass through each other.
        bodies[1].pose.position = [0.15, 0.0, 0.0];
        c.filters[1] = filter(&["cape"], &[], &["body"]);
        c.prepare();
        c.solve(&mut bodies);
        assert_eq!(bodies[1].pose.position[0], 0.15);
    }
}
