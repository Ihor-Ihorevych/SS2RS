//! The player's throw of a hand grenade (T09-206, [`crate::hand_grenade`]).

use ss2_core::math::{Quat, Vec3};
use ss2_vfs::Vfs;

use super::{PLAYER_TARGET, PlaySession};
use crate::hand_grenade::HandGrenade;
use crate::items::PowerUpIndex;
use crate::power_ups;
use crate::projectile::{ProjectileId, ProjectileSpawn};
use crate::weapon_data::{AmmoKind, Inventory};

/// The speed a bounce keeps and the bounces allowed. **Stand-ins**, those of the grenade launcher
/// ([`crate::weapon_fire`]): the original leaves it to the physics of the grenade's body.
const BOUNCE_FACTOR: f32 = 0.5;
const MAX_BOUNCES: u32 = 8;

/// What the session keeps between two throws.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Throwing {
    /// Read at the first throw.
    data: Option<HandGrenade>,
    /// Seconds until the next throw.
    wait: f32,
}

impl Throwing {
    pub(super) fn step(&mut self, dt: f32) {
        self.wait = (self.wait - dt).max(0.0);
    }
}

impl PlaySession {
    /// The throw button was pressed: one grenade out of `ammo` leaves the eye. `Ok(None)` when
    /// nothing is thrown (dead, riding, carrying a prop, too soon after the last one, none left).
    /// Like the original, a press with none left still starts the interval.
    ///
    /// # Errors
    /// The throw's data cannot be read from `vfs`.
    pub fn throw_hand_grenade(
        &mut self,
        ammo: &mut Inventory,
        vfs: &dyn Vfs,
    ) -> Result<Option<ProjectileId>, String> {
        if !self.vitals.is_alive()
            || self.riding().is_some()
            || self.gameplay.carried_prop().is_some()
            // A rounding's worth of slack, so that whole ticks add up.
            || self.grenade.wait > 1.0e-4
        {
            return Ok(None);
        }
        let data = match self.grenade.data {
            Some(data) => data,
            None => *self.grenade.data.insert(HandGrenade::load(vfs)?),
        };
        self.grenade.wait = data.interval;
        if !ammo.take(AmmoKind::HandGrenades, 1) {
            return Ok(None);
        }
        // T09-222: behind the player, thrown at what the crosshair is on.
        let camera = self.aim_camera();
        let rotation: Quat = camera.rotation;
        let (direction, speed) = data.launch(rotation * Vec3::NEG_Z, rotation * Vec3::X);
        let damage_multiplier = if self.is_power_up_active(PowerUpIndex::Damage) {
            power_ups::damage_multiplier(false)
        } else {
            1.0
        };
        Ok(Some(self.projectiles.spawn(ProjectileSpawn {
            class: data.class,
            position: camera.position,
            direction,
            launch_velocity: Some(speed),
            shooter_velocity: self.player_velocity(),
            fire_power: 0.0,
            owner: PLAYER_TARGET,
            damage_multiplier,
            homing_target: None,
            bounce_factor: BOUNCE_FACTOR,
            max_bounces: MAX_BOUNCES,
        })))
    }
}

#[cfg(test)]
#[path = "play_grenade_tests.rs"]
mod tests;
