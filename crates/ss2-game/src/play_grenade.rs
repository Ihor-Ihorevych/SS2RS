//! The player's throw of a hand grenade (T09-206, [`crate::hand_grenade`]).

use ss2_core::math::{Quat, Vec3};
use ss2_vfs::Vfs;

use super::{PLAYER_TARGET, PlaySession};
use crate::hand_grenade::HandGrenade;
use crate::items::PowerUpIndex;
use crate::power_ups;
use crate::projectile::{ProjectileId, ProjectileSpawn};
use crate::weapon_data::{AmmoKind, Inventory};

/// What the session keeps between two throws.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Throwing {
    /// Read at the first throw.
    pub(super) data: Option<HandGrenade>,
    /// Seconds until the next throw.
    wait: f32,
}

impl Throwing {
    pub(super) fn step(&mut self, dt: f32) {
        self.wait = (self.wait - dt).max(0.0);
    }

    /// A new world: the next throw waits for nothing (the numbers read stay).
    pub(super) fn forget_the_wait(&mut self) {
        self.wait = 0.0;
    }
}

impl PlaySession {
    /// The numbers of a throw: those of an earlier one, those read with the level, or read now (a deathmatch's own
    /// file, T09-820). The kind of game does not change within a session, so what was read stays right.
    fn grenade_data(&mut self, deathmatch: bool, vfs: &dyn Vfs) -> Result<HandGrenade, String> {
        let data = match self.grenade.data.or(self.shot_files.grenade) {
            Some(data) => data,
            None => HandGrenade::load_for(vfs, deathmatch)?,
        };
        self.grenade.data = Some(data);
        Ok(data)
    }

    /// The throw button was pressed: one grenade out of `ammo` leaves the eye. `Ok(None)` when
    /// nothing is thrown (dead, riding, carrying a prop, a scene playing, too soon after the last one, none left).
    /// Like the original, a press with none left still starts the interval. In a `deathmatch` the grenade is the
    /// deathmatch file's and the serious-damage multiplier is that of a deathmatch (T09-820).
    ///
    /// # Errors
    /// The throw's data cannot be read from `vfs`.
    pub fn throw_hand_grenade(
        &mut self,
        ammo: &mut Inventory,
        deathmatch: bool,
        vfs: &dyn Vfs,
    ) -> Result<Option<ProjectileId>, String> {
        if !self.vitals.is_alive()
            || self.riding().is_some()
            || self.carrying()
            // T08-160: a scene plays; the key of a guest who does not know yet comes with his input.
            || self.gameplay.current_camera().is_some()
            // A rounding's worth of slack, so that whole ticks add up.
            || self.grenade.wait > 1.0e-4
        {
            return Ok(None);
        }
        let data = self.grenade_data(deathmatch, vfs)?;
        self.grenade.wait = data.interval;
        if !ammo.take(AmmoKind::HandGrenades, 1) {
            return Ok(None);
        }
        Ok(Some(self.launch_grenade(&data, deathmatch)))
    }

    /// On a co-op client, its own throw key went down (T08-070): the grenade of this throw is spawned at once as a
    /// predicted one (see `ProjectileWorld::set_launch_predicted`), the way T08-067 does a missile, tagged with the
    /// fire sequence the throw's input carries. The host decides everything: nothing is taken from `ammo` (the host's
    /// count comes with the snapshots), and a throw that the host refuses leaves a grenade that disappears by itself.
    /// `Ok(None)` off a replica, or when the throw is not possible here (the same checks as the host's).
    ///
    /// # Errors
    /// The throw's data cannot be read from `vfs`.
    pub fn predict_hand_grenade(
        &mut self,
        ammo: &Inventory,
        deathmatch: bool,
        vfs: &dyn Vfs,
    ) -> Result<Option<u8>, String> {
        if self.replica.is_none()
            || !self.vitals.is_alive()
            || self.riding().is_some()
            || self.carrying()
            || self.gameplay.current_camera().is_some()
            || self.grenade.wait > 1.0e-4
        {
            return Ok(None);
        }
        let data = self.grenade_data(deathmatch, vfs)?;
        self.grenade.wait = data.interval;
        if ammo.count(AmmoKind::HandGrenades) == 0 {
            return Ok(None);
        }
        let Some(seq) = self.begin_predicted_shot() else {
            return Ok(None);
        };
        self.launch_grenade(&data, deathmatch);
        self.end_predicted_shot(true);
        Ok(Some(seq))
    }

    /// The grenade leaves the eye: behind the player, thrown at what the crosshair is on (T09-222).
    fn launch_grenade(&mut self, data: &HandGrenade, deathmatch: bool) -> ProjectileId {
        let camera = self.aim_camera();
        let rotation: Quat = camera.rotation;
        let (direction, speed) = data.launch(rotation * Vec3::NEG_Z, rotation * Vec3::X);
        let damage_multiplier = if self.is_power_up_active(PowerUpIndex::Damage) {
            power_ups::damage_multiplier(deathmatch)
        } else {
            1.0
        };
        self.projectiles.spawn(ProjectileSpawn {
            class: data.class,
            position: camera.position,
            direction,
            launch_velocity: Some(speed),
            shooter_velocity: self.player_velocity(),
            fire_power: 0.0,
            owner: PLAYER_TARGET,
            damage_multiplier,
            homing_target: None,
            max_bounces: u32::MAX,
        })
    }
}

#[cfg(test)]
#[path = "play_grenade_tests.rs"]
mod tests;
