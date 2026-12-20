//! A death in single player (T10-020b): the original opens no screen. The world goes on, the
//! view sinks over the body in a second, "Press fire to respawn" shows, and only a fire press
//! made after that second puts the player back.
//!
//! **An abyss** (T09-572, read in the original's puppet code): a puppet whose last damage was of
//! type `DMT_ABYSS` renders in the third person while it lies dead (any other dead puppet does
//! not), and the camera of that view stays at the point the puppet stood at when the lethal
//! hit came and looks at the body wherever it has got to (straight along the line to it; with
//! the body right under or over the camera the heading is 0). The named `3rdPersonDeathCamera`
//! is not used for a player's death, so its missing entry in `Cameras.rsc` costs nothing.
//! **Falling out of the level** (T09-573) is such a death: this engine's safety net 100 m under
//! the level deals the lethal abyss damage through the normal death path (a life is spent).

use ss2_core::math::{Quat, Vec3};
use ss2_render_api::Camera;

use super::{Mode, PlayInput, PlaySession};
use crate::chapter_start::PlayerBoot;
use crate::damage::{Damage, Dealer};
use crate::entities::KILL_SENTINEL;
use crate::projectile::DamageType;

/// How long the view takes to reach its place over the body, and how long fire is ignored.
pub const DEATH_VIEW_SECONDS: f32 = 1.0;
/// The height the view ends at over the body's feet, metres.
const DEATH_VIEW_HEIGHT: f32 = 0.5;
/// The pitch and the roll the view ends with: looking a little down, the head on its side.
const DEATH_VIEW_TILT: f32 = -10.0 * std::f32::consts::PI / 180.0;
/// How steep the line from the abyss view to the body may be before the heading is set to 0:
/// the sine of the pitch.
const STRAIGHT_UP_OR_DOWN: f32 = 0.99999;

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
        self.dying.is_some() && !self.seat_out()
    }

    /// Whether this seat lies dead: the death the session went through, or, on a client's
    /// replica (which never runs the death itself), the host's word that the seat is dead
    /// (T08-055).
    pub(super) fn lies_dead(&self) -> bool {
        self.dying.is_some() || (self.replica.is_some() && !self.vitals.is_alive())
    }

    /// The living teammate a dead player of a team watches: the next living seat after this one
    /// in slot order (T08-052). `None` for a lone player, a living one, or when nobody lives.
    #[must_use]
    pub fn spectated_slot(&self) -> Option<crate::coop::PlayerSlot> {
        if !self.is_coop() || !self.lies_dead() {
            return None;
        }
        let me = self.active.index();
        let count = self.seat_info.len();
        (1..count)
            .map(|step| (me + step) % count)
            .find(|&i| {
                self.seat_info[i].is_some()
                    && self.parked[i].as_ref().is_some_and(|p| p.vitals.is_alive())
            })
            .map(|i| crate::coop::PlayerSlot(i as u8))
    }

    /// Whether a seat other than the active one has a living body.
    pub(super) fn teammate_alive(&self) -> bool {
        self.seat_info.iter().enumerate().any(|(i, seat)| {
            seat.is_some()
                && i != self.active.index()
                && self.parked[i].as_ref().is_some_and(|p| p.vitals.is_alive())
        })
    }

    /// Hurts the active seat's player as the world does (a hazard, not a fight), for tests that
    /// need a death or a team wipe (T08-057).
    pub fn hurt_by_world(&mut self, amount: f32) {
        self.apply_damage_to_player(Damage {
            amount,
            damage_type: DamageType::Unset,
            dealer: Dealer::World,
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        });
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
            if self.carrying() {
                self.gameplay.release_prop(Vec3::ZERO);
            }
        }
    }

    pub(super) fn ask_respawn(&mut self) {
        // T08-035: in a team a player comes back alone; the world is not reset for it.
        // With everybody dead the team starts the chapter again, as a lone player's death does
        // (T08-052).
        if self.is_coop() && self.teammate_alive() {
            self.respawn_due = true;
            return;
        }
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
        if seconds >= DEATH_VIEW_SECONDS && input.fire && !self.fire_before && !self.seat_out() {
            // The press is spent on the respawn: the new player's weapon waits for the next.
            self.fire_taken = true;
            self.ask_respawn();
        }
        PlayInput {
            fire: input.fire,
            ..PlayInput::default()
        }
    }

    /// Remember where the player stood if the hit that killed him came from an abyss, on foot.
    pub(super) fn note_abyss_death(&mut self, damage: &Damage) {
        if damage.damage_type == DamageType::Abyss
            && self.drive.is_none()
            && self.mode == Mode::Walk
        {
            self.abyss_fall = Some(self.walker.position);
        }
    }

    /// The player went out of the level (the safety net under it): the lethal abyss damage of a
    /// killer, which is a death like any other (T09-573). `respawns` counts these falls.
    pub(super) fn fall_out_of_the_level(&mut self) {
        if !self.vitals.is_alive() {
            return;
        }
        self.respawns += 1;
        if self.drive.is_some() {
            self.dismount();
        }
        self.apply_damage_to_player(Damage {
            amount: KILL_SENTINEL,
            damage_type: DamageType::Abyss,
            dealer: Dealer::World,
            direction: Vec3::ZERO,
            point: self.walker.position,
        });
    }

    /// Whether the player lies dead where his body is drawn behind him: after an abyss.
    #[must_use]
    pub fn shows_dead_body(&self) -> bool {
        self.dying.is_some() && self.abyss_fall.is_some()
    }

    /// The view of a player killed by an abyss: from where he fell, at the body.
    fn abyss_camera(&self, from: Vec3) -> Camera {
        let mut camera = self.camera.camera();
        camera.position = from;
        let to = self.walker.position - from;
        let (yaw, pitch) = match to.try_normalize() {
            Some(d) => {
                let yaw = if d.y.abs() > STRAIGHT_UP_OR_DOWN {
                    0.0
                } else {
                    (-d.x).atan2(-d.z)
                };
                (yaw, d.y.clamp(-1.0, 1.0).asin())
            }
            // On the point itself: keep looking where the view was.
            None => (self.camera.yaw(), self.camera.pitch()),
        };
        camera.rotation = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
        camera
    }

    /// The view of a player lying dead, on foot; `None` alive (or in a ride).
    pub(super) fn death_camera(&self) -> Option<Camera> {
        let seconds = self.dying.or_else(|| {
            // A replica's seat has been dead as long as the view needs.
            (self.replica.is_some() && !self.vitals.is_alive()).then_some(DEATH_VIEW_SECONDS)
        })?;
        if seconds >= DEATH_VIEW_SECONDS
            && let Some(slot) = self.spectated_slot()
            && let Some(Some(mate)) = self.parked.get(slot.index())
        {
            // T08-052: the dead player of a team watches a living teammate's eyes until the
            // respawn (a plain stand-in for T08-024b's follow camera).
            return Some(mate.camera.camera());
        }
        if self.drive.is_some() || self.mode != Mode::Walk {
            return None;
        }
        if let Some(from) = self.abyss_fall {
            return Some(self.abyss_camera(from));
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
