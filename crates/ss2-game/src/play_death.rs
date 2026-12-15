//! A death in single player (T10-020b): the original opens no screen. The world goes on, the
//! view sinks over the body in a second, "Press fire to respawn" shows, and only a fire press
//! made after that second puts the player back.

use ss2_core::math::{Quat, Vec3};
use ss2_render_api::Camera;

use super::{Mode, PlayInput, PlaySession};
use crate::chapter_start::PlayerBoot;

/// How long the view takes to reach its place over the body, and how long fire is ignored.
pub const DEATH_VIEW_SECONDS: f32 = 1.0;
/// The height the view ends at over the body's feet, metres.
const DEATH_VIEW_HEIGHT: f32 = 0.5;
/// The pitch and the roll the view ends with: looking a little down, the head on its side.
const DEATH_VIEW_TILT: f32 = -10.0 * std::f32::consts::PI / 180.0;

impl PlaySession {
    /// Whether a death waits for the fire key (the running game) or respawns at once (the
    /// default, for tools and headless drives that have no one to press it).
    pub fn set_respawn_on_fire(&mut self, on: bool) {
        self.respawn_on_fire = on;
    }

    /// Whether the player lies dead and fire brings him back: the prompt's condition. With no
    /// lives left nothing does ([`PlaySession::game_over`]).
    #[must_use]
    pub fn waiting_to_respawn(&self) -> bool {
        self.dying.is_some() && !self.game_over()
    }

    /// The player has just died and a respawn is due.
    pub(super) fn die_and_wait(&mut self) {
        if self.respawn_on_fire {
            self.lie_dead();
        } else {
            self.ask_respawn();
        }
    }

    /// The player lies dead: the view sinks over the body and his input is cut.
    pub(super) fn lie_dead(&mut self) {
        if self.respawn_on_fire {
            self.dying = Some(0.0);
            self.gameplay.release_prop(Vec3::ZERO);
        }
    }

    fn ask_respawn(&mut self) {
        self.return_pending = true;
        self.boot = Some(PlayerBoot::Respawn);
    }

    /// What of `input` the player still has this step: all of it alive; dead, only the fire key,
    /// whose press after [`DEATH_VIEW_SECONDS`] asks for the respawn.
    pub(super) fn step_death(&mut self, input: &PlayInput, dt: f32) -> PlayInput {
        let Some(seconds) = self.dying else {
            return *input;
        };
        let seconds = seconds + dt;
        self.dying = Some(seconds);
        if seconds >= DEATH_VIEW_SECONDS && input.fire && !self.fire_before && !self.game_over() {
            // The press is spent on the respawn: the new player's weapon waits for the next.
            self.fire_taken = true;
            self.ask_respawn();
        }
        PlayInput {
            fire: input.fire,
            ..PlayInput::default()
        }
    }

    /// The view of a player lying dead, on foot; `None` alive (or in a ride).
    pub(super) fn death_camera(&self) -> Option<Camera> {
        let seconds = self.dying?;
        if self.drive.is_some() || self.mode != Mode::Walk {
            return None;
        }
        let t = (seconds / DEATH_VIEW_SECONDS).clamp(0.0, 1.0);
        let mut camera = self.camera.camera();
        let rest = self.walker.position + Vec3::Y * DEATH_VIEW_HEIGHT;
        camera.position = camera.position.lerp(rest, t);
        let pitch = self.camera.pitch();
        camera.rotation = Quat::from_rotation_y(self.camera.yaw())
            * Quat::from_rotation_x(pitch + (DEATH_VIEW_TILT - pitch) * t)
            * Quat::from_rotation_z(DEATH_VIEW_TILT * t);
        Some(camera)
    }
}

#[cfg(test)]
#[path = "play_death_tests.rs"]
mod tests;
