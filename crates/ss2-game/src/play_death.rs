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
//! **Falling out of the level** (T09-573) is such a death: it deals the lethal abyss damage
//! through the normal death path (a life is spent). It is what becomes of a player outside the
//! level's enemy heights where there is no chapter to put him back to (T09-794), and of a drive
//! that falls 100 m under the level.

use ss2_core::math::{Quat, Vec3};
use ss2_render_api::Camera;

use super::{DeathCause, Mode, PlayInput, PlaySession};
use crate::chapter_start::PlayerBoot;
use crate::damage::{Damage, Dealer};
use crate::entities::KILL_SENTINEL;
use crate::projectile::DamageType;

/// What a dead local player of a team chose to watch (T08-061).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SpectateChoice {
    pub(super) pick: Option<crate::coop::PlayerSlot>,
    pub(super) alt_before: bool,
    pub(super) jump_before: bool,
}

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
        // T09-775: a client's replica never runs the death itself; its prompt follows the host's word.
        self.lies_dead() && !self.seat_out()
    }

    /// Whether the player of a team is dead with no life left (T09-775: the HUD says so).
    #[must_use]
    pub fn out_of_lives_in_team(&self) -> bool {
        self.is_coop() && self.lies_dead() && self.seat_out()
    }

    /// Whether this seat lies dead: the death the session went through, or, on a client's
    /// replica (which never runs the death itself), the host's word that the seat is dead
    /// (T08-055).
    pub(super) fn lies_dead(&self) -> bool {
        self.dying.is_some() || (self.replica.is_some() && !self.vitals.is_alive())
    }

    /// The living teammate a dead player of a team watches (T08-052, T08-061): the one chosen
    /// with the next/previous keys while they live, otherwise the next living seat after the
    /// chosen one (or after this seat) in slot order, wrapping. `None` for a lone player, a
    /// living one, or when nobody lives.
    #[must_use]
    pub fn spectated_slot(&self) -> Option<crate::coop::PlayerSlot> {
        if !self.is_coop() || !self.lies_dead() {
            return None;
        }
        let from = match self.spectate.pick {
            Some(p) if self.active == self.local => {
                // The choice stands while that player lives.
                if self.mate_lives(p.index()) {
                    return Some(p);
                }
                p.index()
            }
            _ => self.active.index(),
        };
        self.living_mate_after(from, true)
    }

    /// Whether the seat `i` other than the active one has a living body.
    fn mate_lives(&self, i: usize) -> bool {
        i != self.active.index()
            && self.seat_info.get(i).is_some_and(Option::is_some)
            && self
                .parked
                .get(i)
                .and_then(Option::as_ref)
                .is_some_and(|p| p.vitals.is_alive())
    }

    /// The living teammate after (`forward`) or before the seat `from` in slot order, wrapping;
    /// `from` itself comes last (so a lone survivor stays chosen).
    fn living_mate_after(&self, from: usize, forward: bool) -> Option<crate::coop::PlayerSlot> {
        let me = self.active.index();
        let count = self.seat_info.len();
        (1..=count)
            .map(|step| {
                if forward {
                    (from + step) % count
                } else {
                    (from + count - step % count) % count
                }
            })
            .find(|&i| i != me && self.mate_lives(i))
            .map(|i| crate::coop::PlayerSlot(i as u8))
    }

    /// T08-061: a dead player of a team presses secondary fire for the next living teammate and
    /// jump for the previous one; alive again (a respawn, or the chapter restarted), the choice
    /// is forgotten. Only the local seat has a view to choose; a lone player is untouched.
    pub(super) fn step_spectate(&mut self, input: &PlayInput) {
        if !self.is_coop() || self.active != self.local {
            return;
        }
        let next = input.alt_fire && !self.spectate.alt_before;
        let previous = input.jump && !self.spectate.jump_before;
        self.spectate.alt_before = input.alt_fire;
        self.spectate.jump_before = input.jump;
        if !self.lies_dead() {
            self.spectate.pick = None;
            return;
        }
        let current = self.spectated_slot();
        self.spectate.pick = current;
        if let Some(current) = current
            && (next || previous)
        {
            self.spectate.pick = self
                .living_mate_after(current.index(), next)
                .or(Some(current));
        }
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
            self.gameplay.empty_hands(self.active_slot());
        }
    }

    pub(super) fn ask_respawn(&mut self) {
        // T08-035, T08-023b: in a team a player comes back alone, where the original does it
        // too: a networked respawn boots only that player, the world is never reset, not even
        // when every player lay dead at once (each comes back as his own fire press asks).
        // A team out of lives is a game over for the host's screen
        // ([`PlaySession::game_over`]), not a restart that nobody asked for.
        if self.is_coop() {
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

    /// A client's own death, shown as the host's player sees his (T08-111): the view sinks over the body in
    /// [`DEATH_VIEW_SECONDS`], and after a fall out of the level it stays where he fell and watches the body go. The
    /// death itself is the host's word (the snapshot and `PlayerDied`); this only runs the clock of the view.
    pub(super) fn step_replica_death(&mut self, dt: f32) {
        let Some(replica) = self.replica.as_mut() else {
            return;
        };
        if self.vitals.is_alive() {
            replica.died_at = None;
            self.dying = None;
            self.abyss_fall = None;
            return;
        }
        let at = *replica.died_at.get_or_insert(self.walker.position);
        self.dying = Some(self.dying.map_or(0.0, |seconds| seconds + dt));
        let cause = self.death_cause(self.local);
        if cause == DeathCause::Abyss
            && self.abyss_fall.is_none()
            && self.drive.is_none()
            && self.mode == Mode::Walk
        {
            self.abyss_fall = Some(at);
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

    /// The player went out of the level (module docs): the lethal abyss damage of a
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

    /// The view behind a teammate whose view is `eyes`: the third-person rig of the player's own
    /// camera, pulled in as far as [`Self::step_follow_camera`] found.
    fn follow_camera(&self, eyes: &crate::freefly::FreeFlyCamera) -> Camera {
        let mut camera = eyes.camera();
        // Drawn on with his body (T08-186): a host's ticks are not the frames, and the body shook before a camera that stood.
        let ahead = self.watched_ahead();
        let (target, wanted) = self.follow_rig(eyes);
        let (target, wanted) = (target + ahead, wanted + ahead);
        // What came between since that step counts at once.
        let ratio = self
            .camera_hit(target, wanted)
            .map_or(self.third_person.ratio, |r| r.min(self.third_person.ratio));
        camera.position = target + (wanted - target) * ratio;
        camera
    }

    /// How far on from the last tick the body of the watched teammate is drawn ([`Self::drawn_ahead`], as his own seat has it).
    fn watched_ahead(&self) -> Vec3 {
        self.spectated_slot()
            .and_then(|slot| self.parked.get(slot.index())?.as_ref())
            .filter(|mate| mate.mode == Mode::Walk && mate.vitals.is_alive())
            .map_or(Vec3::ZERO, |mate| {
                Self::ahead(
                    &mate.walker,
                    mate.ridden,
                    mate.drive.is_none(),
                    self.view_ahead,
                )
            })
    }

    /// Where the camera behind a teammate looks from and where it wants to be.
    fn follow_rig(&self, eyes: &crate::freefly::FreeFlyCamera) -> (Vec3, Vec3) {
        let camera = eyes.camera();
        self.player_cameras
            .place(camera.position, camera.forward(), eyes.pitch())
    }

    /// One step of the camera behind a watched teammate: as the player's own, a wall, a door or a lift pulls it in at once,
    /// and with the way clear it goes back out by and by (T07-104). `false` when nobody is watched.
    pub(super) fn step_follow_camera(&mut self, dt: f32) -> bool {
        let Some((target, wanted)) = self.watched_eyes().map(|eyes| self.follow_rig(eyes)) else {
            return false;
        };
        let hit = self.camera_hit(target, wanted);
        self.third_person.ratio = crate::third_person::pulled_in(self.third_person.ratio, hit, dt);
        true
    }

    /// For how long the player has lain dead, as far as the view goes; `None` alive.
    fn death_view_seconds(&self) -> Option<f32> {
        self.dying.or_else(|| {
            // A replica's seat has been dead as long as the view needs.
            (self.replica.is_some() && !self.vitals.is_alive()).then_some(DEATH_VIEW_SECONDS)
        })
    }

    /// The eyes of the teammate whom the screen of a dead player shows, once it does.
    fn watched_eyes(&self) -> Option<&crate::freefly::FreeFlyCamera> {
        if self.death_view_seconds()? < DEATH_VIEW_SECONDS {
            return None;
        }
        let mate = self.parked.get(self.spectated_slot()?.index())?.as_ref()?;
        Some(&mate.camera)
    }

    /// Where the player hears from: his own eyes, or those of the teammate he watches (T06-092).
    #[must_use]
    pub fn ears(&self) -> Camera {
        self.watched_eyes()
            .map_or_else(|| self.camera(), crate::freefly::FreeFlyCamera::camera)
    }

    /// The view of a player lying dead, on foot; `None` alive (or in a ride).
    pub(super) fn death_camera(&self) -> Option<Camera> {
        let seconds = self.death_view_seconds()?;
        if let Some(eyes) = self.watched_eyes() {
            // T08-052, T08-061: the dead player of a team watches a living teammate from behind,
            // the camera pulled in where a wall is in the way.
            return Some(self.follow_camera(eyes));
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
