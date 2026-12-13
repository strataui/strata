//! OrbitControls: Interactive 3D Camera Controller with Spherical Kinematics, Panning, and Damping.
//!
//! Provides mouse/touch orbit rotation, screen-space camera plane panning,
//! and geometric zooming with pole gimbal-lock prevention.

use crate::math3d::{Mat4, Vec3};
use crate::scene3d::{Camera3D, Scene3D};

/// Configurable world up axis for [`OrbitControls`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum OrbitUpAxis {
    /// Standard graphics `+Y` up (default).
    #[default]
    YUp,
    /// Engineering / CAD / GIS / robotics `+Z` up.
    ZUp,
    /// Arbitrary custom world up direction (normalized automatically).
    Custom(Vec3),
}

impl OrbitUpAxis {
    /// Returns the normalized up vector.
    #[inline]
    pub fn up_vec(self) -> Vec3 {
        match self {
            Self::YUp => Vec3::new(0.0, 1.0, 0.0),
            Self::ZUp => Vec3::new(0.0, 0.0, 1.0),
            Self::Custom(v) => {
                let len = v.length();
                if len > 1e-6 {
                    v / len
                } else {
                    Vec3::new(0.0, 1.0, 0.0)
                }
            }
        }
    }

    /// Returns a right-handed orthonormal spherical basis `(right, up, forward_ref)` where
    /// `right.cross(up) == forward_ref`.
    ///
    /// - `YUp`: `(+X, +Y, +Z)`
    /// - `ZUp`: `(+X, +Z, -Y)` (orbiting around `+Z` with `+X` right and `theta = 0` looking `+Y`)
    #[inline]
    pub fn basis(self) -> (Vec3, Vec3, Vec3) {
        match self {
            Self::YUp => (
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ),
            Self::ZUp => (
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(0.0, -1.0, 0.0),
            ),
            Self::Custom(_) => {
                let up = self.up_vec();
                let ref_axis = if up.z.abs() < 0.9 {
                    Vec3::new(0.0, 0.0, 1.0)
                } else {
                    Vec3::new(1.0, 0.0, 0.0)
                };
                let right = up.cross(ref_axis).normalize();
                let forward_ref = right.cross(up).normalize();
                (right, up, forward_ref)
            }
        }
    }
}

/// Active mouse or pointer drag interaction mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrbitInteractionMode {
    #[default]
    None,
    Rotate,
    Pan,
    Zoom,
}

/// Interactive 3D Camera Orbit Controller.
#[derive(Debug, Clone, PartialEq)]
pub struct OrbitControls {
    // Current spherical coordinates
    pub radius: f32,
    pub phi: f32,
    pub theta: f32,
    pub target: Vec3,

    // Target spherical coordinates for damping / inertia
    target_radius: f32,
    target_phi: f32,
    target_theta: f32,
    target_center: Vec3,

    /// World up axis used for polar/azimuthal orbit and screen-space panning (`+Y` by default).
    pub up_axis: OrbitUpAxis,

    /// Magnification zoom factor applied to [`Camera3D::Orthographic`] frustum bounds (`1.0` = base bounds, `> 1.0` = zoomed in).
    pub ortho_zoom: f32,
    target_ortho_zoom: f32,
    /// Minimum orthographic zoom factor (`0.05` default).
    pub min_ortho_zoom: f32,
    /// Maximum orthographic zoom factor (`100.0` default).
    pub max_ortho_zoom: f32,
    /// Base orthographic frustum `[left, right, top, bottom]` captured from [`Camera3D::Orthographic`].
    ortho_base_bounds: Option<[f32; 4]>,

    // Limits and tuning
    pub min_distance: f32,
    pub max_distance: f32,
    pub min_polar_angle: f32,
    pub max_polar_angle: f32,
    pub rotate_speed: f32,
    pub zoom_speed: f32,
    pub pan_speed: f32,
    pub enable_damping: bool,
    pub damping_factor: f32,

    // Pointer interaction tracking
    pub active_mode: OrbitInteractionMode,
    last_pointer_x: f32,
    last_pointer_y: f32,
}

impl Default for OrbitControls {
    fn default() -> Self {
        Self::new_with_target_and_eye(Vec3::ZERO, Vec3::new(0.0, 2.0, 5.0))
    }
}

impl OrbitControls {
    /// Creates OrbitControls initialized from target focus point and camera eye position (`+Y` up).
    pub fn new_with_target_and_eye(target: Vec3, eye: Vec3) -> Self {
        Self::new_with_target_and_eye_up(target, eye, OrbitUpAxis::YUp)
    }

    /// Creates OrbitControls initialized from target focus point, eye position, and explicit [`OrbitUpAxis`].
    pub fn new_with_target_and_eye_up(target: Vec3, eye: Vec3, up_axis: OrbitUpAxis) -> Self {
        let (e_right, e_up, e_fwd) = up_axis.basis();
        let offset = eye - target;
        let radius = offset.length().max(0.1);
        let comp_u = offset.dot(e_up);
        let comp_r = offset.dot(e_right);
        let comp_f = offset.dot(e_fwd);
        let phi = if radius > 1e-5 {
            (comp_u / radius).clamp(-1.0, 1.0).acos()
        } else {
            std::f32::consts::FRAC_PI_2
        };
        let theta = comp_r.atan2(comp_f);

        Self {
            radius,
            phi,
            theta,
            target,
            target_radius: radius,
            target_phi: phi,
            target_theta: theta,
            target_center: target,
            up_axis,
            ortho_zoom: 1.0,
            target_ortho_zoom: 1.0,
            min_ortho_zoom: 0.05,
            max_ortho_zoom: 100.0,
            ortho_base_bounds: None,
            min_distance: 0.2,
            max_distance: 2000.0,
            min_polar_angle: 0.01,
            max_polar_angle: std::f32::consts::PI - 0.01,
            rotate_speed: 1.0,
            zoom_speed: 1.0,
            pan_speed: 1.0,
            enable_damping: true,
            damping_factor: 0.1,
            active_mode: OrbitInteractionMode::None,
            last_pointer_x: 0.0,
            last_pointer_y: 0.0,
        }
    }

    /// Initializes OrbitControls from an existing [`Camera3D`] (`+Y` up).
    pub fn from_camera(camera: &Camera3D) -> Self {
        Self::from_camera_with_up(camera, OrbitUpAxis::YUp)
    }

    /// Initializes OrbitControls from an existing [`Camera3D`] and world [`OrbitUpAxis`].
    pub fn from_camera_with_up(camera: &Camera3D, up_axis: OrbitUpAxis) -> Self {
        match camera {
            Camera3D::Perspective {
                position, target, ..
            } => {
                let eye = Vec3::new(position[0], position[1], position[2]);
                let tgt = Vec3::new(target[0], target[1], target[2]);
                Self::new_with_target_and_eye_up(tgt, eye, up_axis)
            }
            Camera3D::Orthographic {
                left,
                right,
                top,
                bottom,
                position,
                target,
                ..
            } => {
                let eye = Vec3::new(position[0], position[1], position[2]);
                let tgt = Vec3::new(target[0], target[1], target[2]);
                let mut ctrl = Self::new_with_target_and_eye_up(tgt, eye, up_axis);
                ctrl.ortho_base_bounds = Some([*left, *right, *top, *bottom]);
                ctrl
            }
        }
    }

    /// Initializes OrbitControls from a [`Scene3D`], inferring [`OrbitUpAxis`] from `scene.camera_up()`.
    pub fn from_scene(scene: &Scene3D) -> Self {
        let up_axis = match scene.camera_up() {
            Some([x, y, z]) => {
                let v = Vec3::new(x as f32, y as f32, z as f32);
                let len = v.length();
                if len <= 1e-6 {
                    OrbitUpAxis::YUp
                } else {
                    let u = v / len;
                    if (u.y - 1.0).abs() < 1e-4 && u.x.abs() < 1e-4 && u.z.abs() < 1e-4 {
                        OrbitUpAxis::YUp
                    } else if (u.z - 1.0).abs() < 1e-4 && u.x.abs() < 1e-4 && u.y.abs() < 1e-4 {
                        OrbitUpAxis::ZUp
                    } else {
                        OrbitUpAxis::Custom(u)
                    }
                }
            }
            None => OrbitUpAxis::YUp,
        };
        Self::from_camera_with_up(&scene.camera, up_axis)
    }

    /// Changes the world up axis while preserving the current eye and target positions.
    pub fn set_up_axis(&mut self, up_axis: OrbitUpAxis) {
        let eye = self.eye_position();
        let (e_right, e_up, e_fwd) = up_axis.basis();
        let offset = eye - self.target;
        let radius = offset.length().max(self.min_distance.max(0.1));
        let phi = (offset.dot(e_up) / radius)
            .clamp(-1.0, 1.0)
            .acos()
            .clamp(self.min_polar_angle, self.max_polar_angle);
        let theta = offset.dot(e_right).atan2(offset.dot(e_fwd));
        self.up_axis = up_axis;
        self.radius = radius;
        self.phi = phi;
        self.theta = theta;
        self.target_radius = radius;
        self.target_phi = phi;
        self.target_theta = theta;
    }

    /// Builder helper setting the world up axis while preserving current eye/target.
    pub fn with_up_axis(mut self, up_axis: OrbitUpAxis) -> Self {
        self.set_up_axis(up_axis);
        self
    }

    /// Sets the base orthographic frustum `[left, right, top, bottom]` scaled by `ortho_zoom`.
    pub fn set_ortho_bounds(&mut self, left: f32, right: f32, top: f32, bottom: f32) {
        self.ortho_base_bounds = Some([left, right, top, bottom]);
    }

    /// Computes the current 3D eye position in Cartesian coordinates.
    #[inline]
    pub fn eye_position(&self) -> Vec3 {
        let (e_right, e_up, e_fwd) = self.up_axis.basis();
        let sin_phi = self.phi.sin();
        let cos_phi = self.phi.cos();
        let sin_theta = self.theta.sin();
        let cos_theta = self.theta.cos();

        self.target
            + e_right * (self.radius * sin_phi * sin_theta)
            + e_up * (self.radius * cos_phi)
            + e_fwd * (self.radius * sin_phi * cos_theta)
    }

    /// Rotates azimuthal (theta) and polar (phi) angles by given deltas.
    pub fn rotate_by(&mut self, delta_theta: f32, delta_phi: f32) {
        self.target_theta += delta_theta * self.rotate_speed;
        self.target_phi = (self.target_phi + delta_phi * self.rotate_speed)
            .clamp(self.min_polar_angle, self.max_polar_angle);

        if !self.enable_damping {
            self.theta = self.target_theta;
            self.phi = self.target_phi;
        }
    }

    /// Zooms camera radius (perspective) and orthographic frustum zoom factor (orthographic).
    pub fn zoom_delta(&mut self, delta: f32) {
        let factor = (1.0 - delta * 0.1 * self.zoom_speed).clamp(0.1, 10.0);
        self.target_radius =
            (self.target_radius * factor).clamp(self.min_distance, self.max_distance);
        self.target_ortho_zoom =
            (self.target_ortho_zoom / factor).clamp(self.min_ortho_zoom, self.max_ortho_zoom);

        if !self.enable_damping {
            self.radius = self.target_radius;
            self.ortho_zoom = self.target_ortho_zoom;
        }
    }

    /// Pans camera target point in screen-space camera plane.
    pub fn pan_by(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        viewport_width: f32,
        viewport_height: f32,
        fov_degrees: f32,
    ) {
        let eye = self.eye_position();
        let forward = (self.target - eye).normalize();
        let world_up = self.up_axis.up_vec();
        let mut right = forward.cross(world_up);
        if right.length_squared() < 1e-6 {
            let (basis_r, _, _) = self.up_axis.basis();
            right = basis_r;
        } else {
            right = right.normalize();
        }
        let up = right.cross(forward).normalize();

        let (span_x, span_y) = if let Some([l, r, t, b]) = self.ortho_base_bounds {
            let zoom = self.ortho_zoom.max(1e-4);
            ((r - l).abs() / zoom, (t - b).abs() / zoom)
        } else {
            let fov_rad = fov_degrees.to_radians();
            let factor = 2.0 * self.radius * (fov_rad * 0.5).tan();
            (factor * (viewport_width / viewport_height.max(1.0)), factor)
        };

        let dx = (-delta_x / viewport_width.max(1.0)) * span_x * self.pan_speed;
        let dy = (delta_y / viewport_height.max(1.0)) * span_y * self.pan_speed;

        let pan_offset = right * dx + up * dy;
        self.target_center = self.target_center + pan_offset;

        if !self.enable_damping {
            self.target = self.target_center;
        }
    }

    // --- Pointer Input Event Handlers ---

    /// Handles pointer down: button 0 = rotate, 1 = zoom, 2 = pan.
    pub fn on_pointer_down(&mut self, x: f32, y: f32, button: u8) {
        self.last_pointer_x = x;
        self.last_pointer_y = y;
        self.active_mode = match button {
            0 => OrbitInteractionMode::Rotate,
            1 => OrbitInteractionMode::Zoom,
            2 => OrbitInteractionMode::Pan,
            _ => OrbitInteractionMode::Rotate,
        };
    }

    /// Handles pointer move: computes screen deltas and applies appropriate transformation.
    pub fn on_pointer_move(
        &mut self,
        x: f32,
        y: f32,
        viewport_w: f32,
        viewport_h: f32,
        fov_degrees: f32,
    ) {
        if self.active_mode == OrbitInteractionMode::None {
            return;
        }

        let dx = x - self.last_pointer_x;
        let dy = y - self.last_pointer_y;
        self.last_pointer_x = x;
        self.last_pointer_y = y;

        match self.active_mode {
            OrbitInteractionMode::Rotate => {
                let delta_theta = -dx * (2.0 * std::f32::consts::PI / viewport_w.max(1.0));
                let delta_phi = -dy * (std::f32::consts::PI / viewport_h.max(1.0));
                self.rotate_by(delta_theta, delta_phi);
            }
            OrbitInteractionMode::Pan => {
                self.pan_by(dx, dy, viewport_w, viewport_h, fov_degrees);
            }
            OrbitInteractionMode::Zoom => {
                self.zoom_delta(dy * 0.05);
            }
            OrbitInteractionMode::None => {}
        }
    }

    /// Handles pointer up: releases active drag mode.
    pub fn on_pointer_up(&mut self) {
        self.active_mode = OrbitInteractionMode::None;
    }

    /// Handles mouse wheel zoom delta.
    pub fn on_wheel(&mut self, wheel_delta_y: f32) {
        self.zoom_delta(wheel_delta_y * 0.02);
    }

    /// Advances kinematic damping simulation.
    pub fn tick(&mut self, dt: f32) {
        if !self.enable_damping {
            return;
        }

        let alpha = (self.damping_factor * (dt / 0.016)).clamp(0.01, 1.0);
        self.radius += (self.target_radius - self.radius) * alpha;
        self.ortho_zoom += (self.target_ortho_zoom - self.ortho_zoom) * alpha;
        self.phi += (self.target_phi - self.phi) * alpha;
        self.theta += (self.target_theta - self.theta) * alpha;
        self.target = self.target.lerp(self.target_center, alpha);
    }

    /// Writes updated eye position, target, and (for orthographic cameras) zoomed frustum bounds
    /// back to a [`Camera3D`].
    pub fn update_camera(&self, camera: &mut Camera3D) {
        let eye = self.eye_position();
        match camera {
            Camera3D::Perspective {
                position, target, ..
            } => {
                *position = [eye.x, eye.y, eye.z];
                *target = [self.target.x, self.target.y, self.target.z];
            }
            Camera3D::Orthographic {
                left,
                right,
                top,
                bottom,
                position,
                target,
                ..
            } => {
                *position = [eye.x, eye.y, eye.z];
                *target = [self.target.x, self.target.y, self.target.z];
                let [bl, br, bt, bb] = self
                    .ortho_base_bounds
                    .unwrap_or([*left, *right, *top, *bottom]);
                let zoom = self.ortho_zoom.max(1e-4);
                let cx = 0.5 * (bl + br);
                let cy = 0.5 * (bt + bb);
                let half_w = 0.5 * (br - bl) / zoom;
                let half_h = 0.5 * (bt - bb) / zoom;
                *left = cx - half_w;
                *right = cx + half_w;
                *bottom = cy - half_h;
                *top = cy + half_h;
            }
        }
    }

    /// Writes updated camera pose, orthographic frustum zoom, and configured up vector to `scene`.
    pub fn update_scene(&self, scene: &mut Scene3D) {
        self.update_camera(&mut scene.camera);
        if self.up_axis != OrbitUpAxis::YUp {
            let u = self.up_axis.up_vec();
            scene.set_camera_up(Some([u.x as f64, u.y as f64, u.z as f64]));
        }
    }

    /// Computes the look-at view matrix corresponding to the current camera state.
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at(self.eye_position(), self.target, self.up_axis.up_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_orbit_controls_initialization() {
        let target = Vec3::ZERO;
        let eye = Vec3::new(0.0, 0.0, 10.0);
        let controls = OrbitControls::new_with_target_and_eye(target, eye);

        assert!((controls.radius - 10.0).abs() < 1e-4);
        assert!((controls.phi - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert!(controls.theta.abs() < 1e-4);

        let eye_computed = controls.eye_position();
        assert!((eye_computed.z - 10.0).abs() < 1e-4);
    }

    #[test]
    fn test_orbit_controls_pole_clamping() {
        let mut controls = OrbitControls::default();
        controls.enable_damping = false;

        // Try rotating past north pole (phi < 0)
        controls.rotate_by(0.0, -100.0);
        assert!(controls.phi >= controls.min_polar_angle);

        // Try rotating past south pole (phi > PI)
        controls.rotate_by(0.0, 100.0);
        assert!(controls.phi <= controls.max_polar_angle);
    }

    #[test]
    fn test_orbit_controls_zoom_limits() {
        let mut controls = OrbitControls::default();
        controls.enable_damping = false;

        // Zoom in to minimum limit
        for _ in 0..100 {
            controls.zoom_delta(5.0);
        }
        assert!(controls.radius >= controls.min_distance);

        // Zoom out to maximum limit
        for _ in 0..100 {
            controls.zoom_delta(-5.0);
        }
        assert!(controls.radius <= controls.max_distance);
    }

    #[test]
    fn test_orbit_controls_pan_shifts_target() {
        let mut controls = OrbitControls::default();
        controls.enable_damping = false;
        let orig_target = controls.target;

        controls.pan_by(50.0, 0.0, 800.0, 600.0, 60.0);
        assert_ne!(controls.target, orig_target);
    }

    #[test]
    fn test_orbit_controls_z_up_orbit_and_pan() {
        let target = Vec3::ZERO;
        let eye = Vec3::new(0.0, -10.0, 4.0);
        let mut controls = OrbitControls::new_with_target_and_eye_up(target, eye, OrbitUpAxis::ZUp);
        controls.enable_damping = false;

        let roundtrip = controls.eye_position();
        assert!((roundtrip.x - eye.x).abs() < 1e-4);
        assert!((roundtrip.y - eye.y).abs() < 1e-4);
        assert!((roundtrip.z - eye.z).abs() < 1e-4);

        // Azimuthal rotation around +Z must keep eye.z constant!
        controls.rotate_by(std::f32::consts::FRAC_PI_2, 0.0);
        let rotated = controls.eye_position();
        assert!((rotated.z - eye.z).abs() < 1e-4);
        assert!(rotated.x > 5.0);

        // Vertical screen pan must move target along +Z (not +Y) when looking horizontally
        let mut horiz = OrbitControls::new_with_target_and_eye_up(
            Vec3::ZERO,
            Vec3::new(0.0, -10.0, 0.0),
            OrbitUpAxis::ZUp,
        );
        horiz.enable_damping = false;
        horiz.pan_by(0.0, 100.0, 800.0, 600.0, 60.0);
        assert!(
            horiz.target.z.abs() > 0.1,
            "Z-up vertical pan should shift Z"
        );
        assert!(
            horiz.target.y.abs() < 1e-4,
            "Z-up vertical pan should not drift Y"
        );
    }

    #[test]
    fn test_orbit_controls_orthographic_zoom_scales_frustum() {
        let mut cam = Camera3D::Orthographic {
            left: -20.0,
            right: 20.0,
            top: 15.0,
            bottom: -15.0,
            near: 0.1,
            far: 500.0,
            position: [0.0, 0.0, 50.0],
            target: [0.0, 0.0, 0.0],
        };
        let mut controls = OrbitControls::from_camera(&cam);
        controls.enable_damping = false;

        // Zoom in (positive delta => factor = 0.5 => ortho_zoom = 2.0 => half frustum size)
        controls.zoom_delta(5.0);
        assert!((controls.ortho_zoom - 2.0).abs() < 1e-4);
        controls.update_camera(&mut cam);

        match cam {
            Camera3D::Orthographic {
                left,
                right,
                top,
                bottom,
                ..
            } => {
                assert!((left - (-10.0)).abs() < 1e-4);
                assert!((right - 10.0).abs() < 1e-4);
                assert!((top - 7.5).abs() < 1e-4);
                assert!((bottom - (-7.5)).abs() < 1e-4);
            }
            _ => panic!("expected orthographic camera"),
        }
    }
}
