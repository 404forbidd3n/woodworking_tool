//! The orbit camera's angles and the presets the sidebar buttons use.
//!
//! The camera circles a `focus` point at a `distance`. `yaw` turns it around
//! the vertical, and `pitch` raises it above the floor. Input that changes
//! these numbers lives in `edit/camera.rs`.

use bevy::prelude::*;

use crate::layout::model::Room;

/// Pitch bounds (radians) shared by the room and component-planner orbit cameras
/// so the camera never dips into the floor or flips over the zenith.
pub const ORBIT_MIN_PITCH: f32 = 0.08;
pub const ORBIT_MAX_PITCH: f32 = 1.45;

/// Camera transform positioned `distance` away from `focus` at `yaw` and
/// clamped `pitch`, looking back at `focus`.
pub fn orbit_pose(focus: Vec3, yaw: f32, pitch: f32, distance: f32) -> Transform {
    let pitch = pitch.clamp(ORBIT_MIN_PITCH, ORBIT_MAX_PITCH);
    let horizontal = distance * pitch.cos();
    let eye = focus
        + Vec3::new(
            horizontal * yaw.cos(),
            distance * pitch.sin(),
            horizontal * yaw.sin(),
        );
    Transform::from_translation(eye).looking_at(focus, Vec3::Y)
}

/// World-space focus offset for one screen-space pan step (`x` right, `y` up),
/// scaled to the camera's current `distance`.
pub fn orbit_pan_delta(
    focus: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
    x: f32,
    y: f32,
) -> Vec3 {
    if x == 0.0 && y == 0.0 {
        return Vec3::ZERO;
    }
    let pose = orbit_pose(focus, yaw, pitch, distance);
    let right = pose.rotation * Vec3::X;
    let up = pose.rotation * Vec3::Y;
    let step = (distance * 0.08).clamp(0.05, 2.0);
    right * x * step + up * y * step
}

/// Angles for the modelling camera. The transform on the same entity is
/// rewritten from these every frame, so the sidebar can change the view by
/// editing the angles alone.
#[derive(Component)]
pub struct OrbitCamera {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl OrbitCamera {
    /// The starting camera: from the front-left corner, framing the whole room.
    pub fn looking_at_room(room: &Room) -> Self {
        let mut camera = Self {
            focus: Vec3::ZERO,
            // From the front-left corner, a little above the cabinets.
            yaw: 2.25,
            pitch: 0.62,
            distance: 8.0,
        };
        camera.frame_room(room);
        camera
    }

    /// Aim at the middle of the room, far enough back to see all of it.
    pub fn frame_room(&mut self, room: &Room) {
        let size = room.size_meters();
        self.focus = Vec3::new(size.x * 0.5, size.y * 0.28, size.z * 0.45);
        self.distance = size.x.hypot(size.z).max(2.0) * 0.95;
    }

    /// Aim at one piece (or a group), close enough to fill the view.
    pub fn frame_piece(&mut self, base: Vec3, size: Vec3) {
        self.focus = base + Vec3::Y * size.y * 0.5;
        self.distance = size.x.max(size.y).max(size.z).max(0.4) * 3.2;
    }

    /// From the front-left corner, slightly above.
    pub fn corner_view(&mut self) {
        self.yaw = 2.25;
        self.pitch = 0.62;
    }

    /// Straight at the back wall.
    pub fn front_view(&mut self) {
        // yaw of a quarter turn puts the camera on the +Z side, looking back
        // toward the back wall.
        self.yaw = std::f32::consts::FRAC_PI_2;
        self.pitch = 0.18;
    }

    /// Almost straight down, like a floor plan.
    pub fn top_view(&mut self) {
        // Steep, but not straight down: a vertical look direction makes the
        // camera's "up" undefined.
        self.yaw = std::f32::consts::FRAC_PI_2;
        self.pitch = 1.42;
    }

    /// The camera transform for the current angles.
    pub fn pose(&self) -> Transform {
        orbit_pose(self.focus, self.yaw, self.pitch, self.distance)
    }

    /// Pan the focus point across the current screen plane.
    pub fn pan_screen(&mut self, x: f32, y: f32) {
        self.focus += orbit_pan_delta(self.focus, self.yaw, self.pitch, self.distance, x, y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::BuilderOrbit;

    #[test]
    fn orbit_pose_clamps_pitch_and_looks_at_focus() {
        let focus = Vec3::new(1.5, 0.8, -0.4);
        let yaw = 1.1;
        let distance = 6.0;

        let below = orbit_pose(focus, yaw, -0.5, distance);
        let at_min = orbit_pose(focus, yaw, ORBIT_MIN_PITCH, distance);
        assert!((below.translation - at_min.translation).length() < 1e-5);

        let above = orbit_pose(focus, yaw, 3.0, distance);
        let at_max = orbit_pose(focus, yaw, ORBIT_MAX_PITCH, distance);
        assert!((above.translation - at_max.translation).length() < 1e-5);

        for pitch in [ORBIT_MIN_PITCH, 0.62, ORBIT_MAX_PITCH] {
            let pose = orbit_pose(focus, yaw, pitch, distance);
            let actual_distance = (pose.translation - focus).length();
            assert!((actual_distance - distance).abs() < 1e-4);

            let to_focus = (focus - pose.translation).normalize();
            let forward = *pose.forward();
            assert!((forward.dot(to_focus) - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn orbit_pan_delta_zero_scaling_and_orthogonality() {
        let focus = Vec3::new(2.0, 0.5, 1.0);
        let yaw = 2.25;
        let pitch = 0.62;

        assert_eq!(orbit_pan_delta(focus, yaw, pitch, 8.0, 0.0, 0.0), Vec3::ZERO);

        // Distance scaling clamps to 0.05..=2.0.
        let near = orbit_pan_delta(focus, yaw, pitch, 0.2, 1.0, 0.0);
        assert!((near.length() - 0.05).abs() < 1e-5);

        let mid = orbit_pan_delta(focus, yaw, pitch, 10.0, 1.0, 0.0);
        assert!((mid.length() - 0.8).abs() < 1e-5);

        let far = orbit_pan_delta(focus, yaw, pitch, 50.0, 0.0, 1.0);
        assert!((far.length() - 2.0).abs() < 1e-5);

        // Screen-space pan stays orthogonal to camera forward and follows right/up.
        let pose = orbit_pose(focus, yaw, pitch, 10.0);
        let forward = *pose.forward();
        let right = pose.rotation * Vec3::X;
        let up = pose.rotation * Vec3::Y;

        let pan_right = orbit_pan_delta(focus, yaw, pitch, 10.0, 1.0, 0.0);
        let pan_up = orbit_pan_delta(focus, yaw, pitch, 10.0, 0.0, 1.0);
        let pan_diag = orbit_pan_delta(focus, yaw, pitch, 10.0, -1.0, 1.0);

        assert!(pan_right.dot(forward).abs() < 1e-5);
        assert!(pan_up.dot(forward).abs() < 1e-5);
        assert!(pan_diag.dot(forward).abs() < 1e-5);
        assert!((pan_right.normalize().dot(right) - 1.0).abs() < 1e-5);
        assert!((pan_up.normalize().dot(up) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn orbit_camera_and_builder_orbit_pan_screen_match() {
        let focus = Vec3::new(1.0, 0.4, -0.5);
        let yaw = 1.7;
        let pitch = 0.55;
        let distance = 4.5;

        let mut room_orbit = OrbitCamera {
            focus,
            yaw,
            pitch,
            distance,
        };
        let mut builder_orbit = BuilderOrbit {
            focus,
            yaw,
            pitch,
            distance,
        };

        assert_eq!(room_orbit.pose(), builder_orbit.pose());

        room_orbit.pan_screen(1.0, -0.5);
        builder_orbit.pan_screen(1.0, -0.5);

        assert!((room_orbit.focus - builder_orbit.focus).length() < 1e-6);
        assert!((room_orbit.pose().translation - builder_orbit.pose().translation).length() < 1e-6);
    }
}
