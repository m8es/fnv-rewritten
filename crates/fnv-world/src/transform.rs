//! Reference placement as a matrix.
//!
//! Behaviour (matches the original engine):
//! * A reference stores a position, three rotation angles in radians and a
//!   uniform scale.
//! * Each single-axis rotation uses the engine's convention, which is the
//!   transpose of the usual counter-clockwise matrix; the three combine as
//!   `X · Y · Z`. Matrices are row-major and act on column vectors, like the
//!   NIF transforms in `fnv_nif::mesh`.
//! * Actors (NPCs and creatures) only use the Z angle, so they stay upright.

/// Row-major 3×3 matrix.
pub type Mat3 = [[f32; 3]; 3];

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// Rotation for angles (x, y, z) in radians, engine convention.
pub fn rotation(angles: [f32; 3]) -> Mat3 {
    let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(f32::sin_cos);
    let x = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
    let y = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
    let z = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mul(&x, &mul(&y, &z))
}

/// A placed reference's full transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub rotation: Mat3,
    pub scale: f32,
    pub translation: [f32; 3],
}

impl Placement {
    pub fn new(position: [f32; 3], angles: [f32; 3], scale: f32, actor: bool) -> Self {
        let angles = if actor { [0.0, 0.0, angles[2]] } else { angles };
        Self {
            rotation: rotation(angles),
            scale,
            translation: position,
        }
    }

    pub fn point(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.rotation;
        std::array::from_fn(|i| {
            (m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2]) * self.scale + self.translation[i]
        })
    }

    /// Column-major 4×4 matrix (mesh space to world space), the layout GPU
    /// instance buffers use.
    pub fn to_cols_array(&self) -> [f32; 16] {
        let m = &self.rotation;
        let s = self.scale;
        let t = self.translation;
        [
            m[0][0] * s,
            m[1][0] * s,
            m[2][0] * s,
            0.0,
            m[0][1] * s,
            m[1][1] * s,
            m[2][1] * s,
            0.0,
            m[0][2] * s,
            m[1][2] * s,
            m[2][2] * s,
            0.0,
            t[0],
            t[1],
            t[2],
            1.0,
        ]
    }

    /// Rotate a direction (normals, tangents); scale is uniform so no
    /// renormalisation is needed.
    pub fn dir(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.rotation;
        std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn single_axis_rotations_are_clockwise_seen_from_the_positive_axis() {
        // Z by 90°: +X goes to -Y (the engine's convention), not +Y.
        let p = Placement::new([0.0; 3], [0.0, 0.0, FRAC_PI_2], 1.0, false);
        assert!(close(p.point([1.0, 0.0, 0.0]), [0.0, -1.0, 0.0]));
        // X by 90°: +Y goes to -Z.
        let p = Placement::new([0.0; 3], [FRAC_PI_2, 0.0, 0.0], 1.0, false);
        assert!(close(p.point([0.0, 1.0, 0.0]), [0.0, 0.0, -1.0]));
    }

    #[test]
    fn order_is_x_then_y_then_z_applied_right_to_left() {
        // With X·Y·Z acting on a column vector, Z is applied first.
        let a = [0.3, -0.7, 1.1];
        let r = rotation(a);
        let step = |m: Mat3, v: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|i| (0..3).map(|k| m[i][k] * v[k]).sum())
        };
        let v = [0.2, 0.5, -0.9];
        let manual = step(
            rotation([a[0], 0.0, 0.0]),
            step(
                rotation([0.0, a[1], 0.0]),
                step(rotation([0.0, 0.0, a[2]]), v),
            ),
        );
        assert!(close(step(r, v), manual));
    }

    #[test]
    fn matrix_form_matches_point_transform() {
        let p = Placement::new([5.0, -3.0, 2.0], [0.4, -1.2, 2.5], 1.5, false);
        let m = p.to_cols_array();
        let v = [0.7, -0.2, 3.0];
        let by_matrix: [f32; 3] =
            std::array::from_fn(|i| m[i] * v[0] + m[4 + i] * v[1] + m[8 + i] * v[2] + m[12 + i]);
        assert!(close(by_matrix, p.point(v)));
    }

    #[test]
    fn actors_ignore_x_and_y_and_scale_and_translation_apply() {
        let p = Placement::new([10.0, 20.0, 30.0], [1.0, 1.0, 0.0], 2.0, true);
        assert!(close(p.point([1.0, 0.0, 0.0]), [12.0, 20.0, 30.0]));
        assert!(close(p.dir([0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]));
    }
}
