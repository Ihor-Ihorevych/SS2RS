//! The player's auto-aim in a session (roadmap T09-236, [`crate::auto_aim`] has the rules): which
//! puppet the view has chosen this moment, for the shot to bend towards and for the HUD to ring.

use ss2_core::math::Vec3;
use ss2_physics::ballistics::{ignore_collider, ray_hit};

use super::PlaySession;
use crate::auto_aim;
use crate::entities::AimedPuppet;
use crate::projectile::DamageTarget as _;
use crate::rides::SEAT_OWN_WEAPON;

impl PlaySession {
    /// Tell the session what the player holds: whether either hand's weapon allows auto-aim
    /// ([`auto_aim::hands_support`]). The app sets it every frame; a session nobody tells has no
    /// auto-aim.
    pub fn set_auto_aim_hands(&mut self, supported: bool) {
        self.auto_aim_hands = supported;
    }

    /// The player's own auto-aim option (`en_bAutoAiming`, on unless something turns it off: the
    /// profile option is not in this engine).
    pub fn set_auto_aiming(&mut self, on: bool) {
        self.auto_aiming = on;
    }

    /// Whether the player's own auto-aim option is on.
    #[must_use]
    pub const fn auto_aiming(&self) -> bool {
        self.auto_aiming
    }

    /// Put the option and what the hands allow (`(auto_aiming, hands)`) in place of what is set, and give that back:
    /// a host asks for each of its players in turn (T08-092).
    pub fn swap_auto_aim(&mut self, (option, hands): (bool, bool)) -> (bool, bool) {
        (
            std::mem::replace(&mut self.auto_aiming, option),
            std::mem::replace(&mut self.auto_aim_hands, hands),
        )
    }

    /// What the player's auto-aim has chosen now (module docs of [`crate::auto_aim`]): the puppet
    /// or enemy's solid projectile under the straight view ray when the original may aim at it,
    /// else the nearest puppet the ray passes within the difficulty's margin of and can see.
    /// `None` when auto-aim is off, the
    /// the player is dead, or nothing he has supports it: the weapons in his hands, or in a ride
    /// whose seat does not let him fire them, the ride's own shooting attack (T09-240).
    #[must_use]
    pub fn auto_aimed(&self) -> Option<AimedPuppet> {
        if !self.auto_aiming || !self.vitals().is_alive() {
            return None;
        }
        let ride = self.riding();
        let supported = match ride {
            None => self.auto_aim_hands,
            Some(_) => self.rider_auto_aim(),
        };
        if !supported {
            return None;
        }
        let camera = if ride.is_some() {
            self.ride_view()
        } else {
            self.aim_camera()
        };
        // The camera of a ride hangs behind it: what is behind the ride is not aimed at.
        let ahead_of = ride
            .and_then(|r| self.gameplay.puppet(r))
            .map(|p| (p.position - camera.position).dot(camera.forward()));
        let ahead = |point: Vec3| {
            ahead_of.is_none_or(|d| (point - camera.position).dot(camera.forward()) > d)
        };
        // One view ray in the original: a projectile in front of a puppet is what it meets.
        if let Some(projectile) = self
            .aimed_projectile(&camera)
            .filter(|a| ahead(a.shoot_point))
        {
            return Some(projectile);
        }
        if let Some(direct) = self
            .aimed_puppet(&camera)
            .filter(|a| a.marked && Some(a.entity) != ride && ahead(a.shoot_point))
        {
            return Some(self.in_aim_box(direct));
        }
        let from = camera.position;
        let along = camera.forward();
        let factor = self.difficulty().auto_aim().thousandths() as f32 / 1000.0;
        let mut candidates = self.gameplay.auto_aim_candidates();
        // T08-010b: a remote player's shot is bent to where he saw them.
        for c in &mut candidates {
            let moved = self.lag_history.seen_from_now(c.key.1);
            c.point += moved;
            c.origin += moved;
        }
        let reached = auto_aim::in_reach(&candidates, from, along, &self.auto_aim_angle, factor);
        let chosen = reached.iter().find(|c| {
            if Some(c.key.0) == ride || !ahead(c.point) {
                return false;
            }
            let way = c.point - from;
            let distance = way.length();
            // Nothing of the level, or the candidate itself, is on the line: another character
            // does not hide it (T09-140).
            ray_hit(
                &self.physics,
                from,
                way,
                distance,
                &crate::hull::past_characters(),
            )
            .is_none_or(|hit| hit.collider == Some(c.key.1))
        })?;
        self.gameplay
            .aimed_entity(chosen.key.0)
            .map(|a| self.in_aim_box(a))
    }

    /// Whether the ride the player sits in gives him auto-aim (T09-240,
    /// `IsAutoAimingSupported`): by the weapons in his hands on a seat that lets him fire them,
    /// on any other when the ride's file has a shooting attack.
    fn rider_auto_aim(&self) -> bool {
        let Some((ride, seat)) = self.gameplay.ride_of(self.me()) else {
            return false;
        };
        let Some(profile) = self.gameplay.ride_profile(ride) else {
            return false;
        };
        if profile
            .seats
            .get(seat)
            .is_none_or(|s| s.flags & SEAT_OWN_WEAPON != 0)
        {
            self.auto_aim_hands
        } else {
            profile.shooting
        }
    }

    /// `aimed` with the middle and the size of its auto-aim box, which the original's ring is
    /// drawn from; for a remote player's shot, where he saw it (T08-010b).
    fn in_aim_box(&self, mut aimed: AimedPuppet) -> AimedPuppet {
        if let Some(puppet) = self.gameplay.puppet(aimed.entity) {
            let (origin, rotation, min, max) = puppet.auto_aim_box();
            aimed.centre = origin + rotation * ((min + max) * 0.5);
            aimed.diagonal = (max - min).length();
            let moved = self.lag_history.seen_from_now(puppet.collider_id());
            aimed.centre += moved;
            aimed.shoot_point += moved;
        }
        aimed
    }

    /// The enemy's solid projectile the straight view ray of `camera` meets before anything else
    /// (T09-240), as a target: the shot bends to where it is now.
    fn aimed_projectile(&self, camera: &ss2_render_api::Camera) -> Option<AimedPuppet> {
        let solid: Vec<_> = self
            .projectiles
            .solid_in_flight()
            .into_iter()
            .filter_map(|(m, owner)| Some((m, self.gameplay.evil_shooter(owner)?)))
            .collect();
        if solid.is_empty() {
            return None;
        }
        let mut missiles: Vec<_> = solid.iter().map(|(m, _)| *m).collect();
        // T08-010b: where the shooter saw them, as the shot itself has it.
        self.lag_history.missiles_as_seen(&mut missiles);
        let met = ray_hit(
            &crate::shot_down::WithMissiles::new(&self.physics, &missiles),
            camera.position,
            camera.forward(),
            super::VIEW_RAY_DISTANCE,
            &ignore_collider(None),
        )?
        .collider?;
        let missile = missiles.iter().find(|m| m.collider_id() == met)?;
        let (_, shooter) = solid.iter().find(|(m, _)| m.collider_id() == met)?;
        Some(AimedPuppet {
            entity: *shooter,
            health_ratio: 1.0,
            marked: true,
            centre: missile.at,
            diagonal: 2.0 * missile.radius * 3.0_f32.sqrt(),
            shoot_point: missile.at,
        })
    }
}
