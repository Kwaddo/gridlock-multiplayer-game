use crate::core::GameConfig;
use crate::types::maze::Maze;
use macroquad::prelude::*;

use super::state::DeathCameraPhase;
use super::PlayingState;

/// Duration of the zoom-out phase (seconds)
const DEATH_CAM_ZOOM_DURATION: f32 = 0.5;
/// How far behind the corpse the camera ends up
const DEATH_CAM_BEHIND_DIST: f32 = 3.0;
/// How far above the corpse the camera ends up
const DEATH_CAM_HEIGHT: f32 = 2.0;

impl PlayingState {
    pub(super) fn build_camera(&self, config: &GameConfig, maze: Option<&Maze>) -> Camera3D {
        // If in death camera mode, use the death camera instead
        if let Some((t_interp, corpse_pos, corpse_yaw)) = match self.death_camera_phase {
            DeathCameraPhase::ZoomOut { timer, corpse_pos, corpse_yaw } => {
                Some(((timer / DEATH_CAM_ZOOM_DURATION).clamp(0.0, 1.0), corpse_pos, corpse_yaw))
            }
            DeathCameraPhase::Watching { corpse_pos, corpse_yaw, .. } => {
                Some((1.0, corpse_pos, corpse_yaw))
            }
            _ => None,
        } {
            // Smooth ease-out curve
            let t = 1.0 - (1.0 - t_interp) * (1.0 - t_interp);

            // First-person eye position (start)
            let fp_eye = vec3(
                corpse_pos.x,
                corpse_pos.y + self.movement_state.height,
                corpse_pos.z,
            );

            // Third-person position: behind and above the corpse
            let behind_dir = vec3(-corpse_yaw.cos(), 0.0, -corpse_yaw.sin());
            let tp_eye = vec3(
                corpse_pos.x + behind_dir.x * DEATH_CAM_BEHIND_DIST,
                corpse_pos.y + DEATH_CAM_HEIGHT,
                corpse_pos.z + behind_dir.z * DEATH_CAM_BEHIND_DIST,
            );

            // Interpolate between first-person and third-person
            let eye = fp_eye + (tp_eye - fp_eye) * t;
            // Look at the corpse's chest area
            let look_at = vec3(corpse_pos.x, corpse_pos.y + 0.8, corpse_pos.z);

            return Camera3D {
                position: eye,
                target: look_at,
                up: vec3(0.0, 1.0, 0.0),
                fovy: config.raw_fov().to_radians(),
                aspect: None,
                z_near: 0.01,
                z_far: crate::core::VIEW_DISTANCE,
                projection: Projection::Perspective,
                render_target: None,
                viewport: None,
            };
        }

        if let Some(cam) = self.box_camera(config, maze) {
            return cam;
        }

        let bob_offset = if self.movement_state.is_sprinting && self.movement_state.is_grounded {
            self.bob_timer.sin() * 0.05
        } else if self.movement_state.is_slow_walking {
            self.bob_timer.sin() * 0.015 // gentle stalking sway
        } else {
            0.0
        };

        // the hit punch / kill kick: only roll and a FOV pinch, which leave the screen centre where
        // shots go (self.yaw/self.pitch). Tilting pitch or yaw would put the crosshair off the aim
        // for a moment, and with hits decided here, shots would seem not to register under fire
        let (_, _, punch_roll, fov_pinch) = self.hit_fx.view_offsets();
        let (yaw, pitch) = (self.yaw, self.pitch);
        let forward = vec3(yaw.cos() * pitch.cos(), pitch.sin(), yaw.sin() * pitch.cos());
        let up = if punch_roll == 0.0 { Vec3::Y } else { Quat::from_axis_angle(forward, punch_roll) * Vec3::Y };

        let eye_pos = vec3(
            self.position.x,
            self.position.y + self.movement_state.height + bob_offset,
            self.position.z,
        );

        // ADS zoom: interpolate FOV based on ads_progress
        let weapon = self.weapons.active();
        let base_fov = config.raw_fov();
        let ads_fov = weapon.stats().ads_zoom_fov;
        let fov = base_fov + (ads_fov - base_fov) * weapon.ads_progress;
        // slow walk focus, fades out as ads takes over so the two zooms dont stack
        let fov = fov * self.slow_walk_fov_factor() * (1.0 - fov_pinch);

        let first_person = Camera3D {
            position: eye_pos,
            target: eye_pos + forward,
            up,
            fovy: fov.to_radians(),
            aspect: None,
            z_near: 0.01,
            z_far: crate::core::VIEW_DISTANCE,
            projection: Projection::Perspective,
            render_target: None,
            viewport: None,
        };
        self.apply_emote_view(first_person, config, maze)
    }

    /// How much slow walk narrows the view, 1.0 = not at all. Fades out as ADS takes over so the
    /// two zooms don't stack. The mouse slows by the same factor, before this the formula was copied there.
    pub(crate) fn slow_walk_fov_factor(&self) -> f32 {
        1.0 - self.movement_config.slow_walk_zoom * self.slow_walk_zoom * (1.0 - self.weapons.active().ads_progress)
    }
}
