//! How the space behind a door lines up with the space in front of it.
//!
//! Two doors that lead to each other (`XTEL` both ways) stand in
//! different spaces: a building's door in the worldspace, its inside door
//! in the interior cell. Each door's `XTEL` names where a traveller
//! arrives on the other side and which way they face: just inside the
//! interior door, facing into the room, and just outside the building,
//! facing away from it. Walking through, a traveller who reaches the
//! outer door's plane continues from the inner door's plane, facing on.
//!
//! [`Link`] is that correspondence as a rigid transform (a turn about the
//! vertical axis and a shift) from the near space into the far one.
//! Where the two door planes are comes from each door's position along
//! the facing direction; where across the doorway, from the arrival
//! points (doors' own origins are often at a hinge, arrival points are
//! in front of the middle).

use crate::{CellIndex, Door, Space};

/// The far side of a door as a transform of the near side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    /// The space on the far side.
    pub to: Space,
    /// Turn about +Z in radians, anticlockwise seen from above.
    pub turn: f32,
    /// Added after turning.
    pub shift: [f32; 3],
}

/// The game's heading (clockwise from north, +Y) as a unit vector.
fn facing(heading: f32) -> [f32; 2] {
    [heading.sin(), heading.cos()]
}

fn dot2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

impl Link {
    /// A point of the near space, in the far space.
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let (s, c) = self.turn.sin_cos();
        [
            c * p[0] - s * p[1] + self.shift[0],
            s * p[0] + c * p[1] + self.shift[1],
            p[2] + self.shift[2],
        ]
    }

    /// The way back: a point of the far space, in the near one.
    pub fn inverse(&self) -> Link {
        let (s, c) = (-self.turn).sin_cos();
        let [x, y, z] = self.shift;
        Link {
            to: self.to,
            turn: -self.turn,
            shift: [-(c * x - s * y), -(s * x + c * y), -z],
        }
    }

    /// Column-major 4x4 matrix of [`Link::point`].
    pub fn to_cols_array(&self) -> [f32; 16] {
        let (s, c) = self.turn.sin_cos();
        let [x, y, z] = self.shift;
        [
            c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
        ]
    }

    /// The link from `near`'s space through it, given the door it leads
    /// to (`far`, standing on the other side).
    pub fn between(near: &Door, far: &Door, to: Space) -> Link {
        // Arriving outside `near` (from `far`'s teleport), facing away
        // from it; arriving beyond `far` (from `near`'s teleport).
        let (out_at, out_heading) = (far.teleport.position, far.teleport.rotation[2]);
        let (in_at, in_heading) = (near.teleport.position, near.teleport.rotation[2]);
        // Facing the near door from outside it, and into the far side.
        let towards = facing(out_heading + std::f32::consts::PI);
        let onwards = facing(in_heading);
        // The door planes, measured from the arrival points.
        let to_near = dot2(
            [near.position[0] - out_at[0], near.position[1] - out_at[1]],
            towards,
        );
        let past_far = dot2(
            [in_at[0] - far.position[0], in_at[1] - far.position[1]],
            onwards,
        );
        let near_plane = [
            out_at[0] + towards[0] * to_near,
            out_at[1] + towards[1] * to_near,
            out_at[2],
        ];
        let far_plane = [
            in_at[0] - onwards[0] * past_far,
            in_at[1] - onwards[1] * past_far,
            in_at[2],
        ];
        // Headings turn clockwise; the link's turn is anticlockwise.
        let turn = -(in_heading - (out_heading + std::f32::consts::PI));
        let turned = Link {
            to,
            turn,
            shift: [0.0; 3],
        }
        .point(near_plane);
        Link {
            to,
            turn,
            shift: [
                far_plane[0] - turned[0],
                far_plane[1] - turned[1],
                far_plane[2] - turned[2],
            ],
        }
    }
}

impl CellIndex {
    /// How the space behind `door` lines up with the space it stands in,
    /// if the door on the other side exists.
    pub fn link(&self, door: &Door) -> Option<Link> {
        let destination = self.destination(door)?;
        let far = self
            .doors(destination.space)
            .binary_search_by_key(&door.teleport.door, |d| d.reference)
            .ok()
            .map(|i| &self.doors(destination.space)[i])?;
        Some(Link::between(door, far, destination.space))
    }
}
