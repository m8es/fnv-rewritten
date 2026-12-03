//! Cameras. The game's world is Z-up, right-handed, in game units
//! (about 1.4 cm each); matrices here keep that convention.

pub use glam::{Mat4, Vec3, Vec4};

/// Right-handed view matrix looking from `eye` toward `center`.
pub fn look_at_rh(eye: Vec3, center: Vec3, up: Vec3) -> Mat4 {
    let f = (center - eye).normalize();
    let s = f.cross(up).normalize();
    let u = s.cross(f);
    Mat4::from_cols(
        Vec4::new(s.x, u.x, -f.x, 0.0),
        Vec4::new(s.y, u.y, -f.y, 0.0),
        Vec4::new(s.z, u.z, -f.z, 0.0),
        Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
    )
}

/// Right-handed perspective projection with depth mapped to 0..1 (wgpu).
pub fn perspective_rh(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let h = 1.0 / (fov_y * 0.5).tan();
    let w = h / aspect;
    let r = far / (near - far);
    Mat4::from_cols(
        Vec4::new(w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, r, -1.0),
        Vec4::new(0.0, 0.0, r * near, 0.0),
    )
}

/// Anything that can produce a view-projection matrix for the renderer.
pub trait Camera {
    fn view_projection(&self, aspect: f32) -> Mat4;
    /// Eye position in world space (for fog and lighting).
    fn position(&self) -> Vec3;
}

impl Camera for OrbitCamera {
    fn view_projection(&self, aspect: f32) -> Mat4 {
        OrbitCamera::view_projection(self, aspect)
    }
    fn position(&self) -> Vec3 {
        self.eye()
    }
}

/// Free-flying camera for exploring cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlyCamera {
    pub position: Vec3,
    /// Heading around Z, radians (0 looks along +X).
    pub yaw: f32,
    /// Up/down, radians, kept off the poles.
    pub pitch: f32,
    pub fov_y: f32,
}

impl FlyCamera {
    /// Start where an orbit camera is, looking the same way.
    pub fn from_orbit(o: &OrbitCamera) -> Self {
        Self {
            position: o.eye(),
            yaw: o.yaw + std::f32::consts::PI,
            pitch: -o.pitch,
            fov_y: o.fov_y,
        }
    }

    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(cy * cp, sy * cp, sp)
    }

    pub fn right(&self) -> Vec3 {
        self.forward().cross(Vec3::Z).normalize_or_zero()
    }

    /// Mouse look by angle deltas (radians).
    pub fn look(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(-1.5, 1.5);
    }

    /// Move by `(forward, right, up)` in units.
    pub fn translate(&mut self, forward: f32, right: f32, up: f32) {
        self.position += self.forward() * forward + self.right() * right + Vec3::Z * up;
    }
}

impl Camera for FlyCamera {
    fn position(&self) -> Vec3 {
        self.position
    }

    fn view_projection(&self, aspect: f32) -> Mat4 {
        // Near/far suited to walking through cells (units ~1.4 cm).
        perspective_rh(self.fov_y, aspect.max(1e-3), 5.0, 200_000.0)
            * look_at_rh(self.position, self.position + self.forward(), Vec3::Z)
    }
}

/// Orbits a target point: the model viewer's camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    /// Angle around Z, radians.
    pub yaw: f32,
    /// Angle above the XY plane, radians.
    pub pitch: f32,
    pub fov_y: f32,
}

impl OrbitCamera {
    /// Frame an axis-aligned box from the default viewing angle, moving
    /// back just far enough that all eight corners fit with a small margin
    /// (assuming a 16:9 view; narrower views zoom out slightly further).
    pub fn framing(min: Vec3, max: Vec3) -> Self {
        let mut cam = Self {
            target: (min + max) * 0.5,
            distance: 1.0,
            yaw: -0.6,
            pitch: 0.35,
            fov_y: 50f32.to_radians(),
        };
        let half_v = (cam.fov_y * 0.5).tan() * 0.9;
        let half_h = half_v * (16.0 / 9.0);
        // View-space axes for this yaw/pitch.
        let fwd = (cam.target - cam.eye()).normalize();
        let right = fwd.cross(Vec3::Z).normalize();
        let up = right.cross(fwd);
        let mut needed: f32 = 1.0;
        for i in 0..8 {
            let c = Vec3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            ) - cam.target;
            // Distance from the target to the camera so this corner fits:
            // depth along the view axis plus what the lateral offset needs.
            let depth = c.dot(fwd);
            let need_h = c.dot(right).abs() / half_h;
            let need_v = c.dot(up).abs() / half_v;
            needed = needed.max(need_h.max(need_v) - depth);
        }
        cam.distance = needed;
        cam
    }

    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cy * cp, sy * cp, sp) * self.distance
    }

    pub fn view(&self) -> Mat4 {
        look_at_rh(self.eye(), self.target, Vec3::Z)
    }

    /// Projection with a near plane scaled to the distance, so small and
    /// huge models both keep depth precision.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        let near = (self.distance * 0.01).max(0.5);
        let far = self.distance * 10.0 + 10_000.0;
        perspective_rh(self.fov_y, aspect.max(1e-3), near, far)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// Rotate by mouse-style deltas (radians), keeping pitch off the poles.
    pub fn rotate(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(-1.5, 1.5);
    }

    /// Zoom by a factor (>1 moves away).
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(1.0, 1.0e6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_puts_the_box_in_view() {
        let cam =
            OrbitCamera::framing(Vec3::new(-100.0, -50.0, 0.0), Vec3::new(100.0, 50.0, 300.0));
        let vp = cam.view_projection(16.0 / 9.0);
        for corner in [
            Vec3::new(-100.0, -50.0, 0.0),
            Vec3::new(100.0, 50.0, 300.0),
            Vec3::new(100.0, -50.0, 0.0),
        ] {
            let c = vp.project_point3(corner);
            assert!(
                c.x.abs() <= 1.0 && c.y.abs() <= 1.0 && (0.0..=1.0).contains(&c.z),
                "{corner} -> {c}"
            );
        }
    }

    #[test]
    fn projection_maps_near_and_far_to_depth_range() {
        let p = perspective_rh(1.0, 1.5, 2.0, 100.0);
        assert!((p.project_point3(Vec3::new(0.0, 0.0, -2.0)).z - 0.0).abs() < 1e-5);
        assert!((p.project_point3(Vec3::new(0.0, 0.0, -100.0)).z - 1.0).abs() < 1e-5);
        // Camera at +X looking at the origin: the origin is straight ahead.
        let v = look_at_rh(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z);
        let o = v.transform_point3(Vec3::ZERO);
        assert!(o.x.abs() < 1e-5 && o.y.abs() < 1e-5 && (o.z + 10.0).abs() < 1e-5);
    }

    #[test]
    fn fly_camera_starts_where_the_orbit_camera_looks() {
        let o = OrbitCamera::framing(Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 100.0));
        let f = FlyCamera::from_orbit(&o);
        assert!((f.position - o.eye()).length() < 1e-3);
        let to_target = (o.target - o.eye()).normalize();
        assert!(
            (f.forward() - to_target).length() < 1e-4,
            "{:?} vs {to_target:?}",
            f.forward()
        );
        // The target projects to the centre of the screen.
        let c = f.view_projection(1.5).project_point3(o.target);
        assert!(c.x.abs() < 1e-3 && c.y.abs() < 1e-3);
        let mut g = f;
        g.translate(10.0, 0.0, 0.0);
        assert!(((g.position - f.position).length() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn pitch_is_clamped() {
        let mut cam = OrbitCamera::framing(Vec3::ZERO, Vec3::ONE);
        cam.rotate(0.0, 10.0);
        assert!(cam.pitch <= 1.5);
        cam.zoom(0.0);
        assert!(cam.distance >= 1.0);
    }
}
