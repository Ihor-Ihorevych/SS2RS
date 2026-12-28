//! The hand grenade (T09-206): not a weapon, the player throws it beside whatever is in hand
//! (`docs/re/projectile-launch.md` section 7).
//!
//! One press of the throw button throws one. Holding it does nothing more: the throw is as hard as
//! the view is high ([`HandGrenade::launch`]). The numbers are `playerpuppet.ep`'s, the flight, fuse,
//! damage, model, sounds and effects its projectile file's.

use ss2_core::math::Vec3;
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

use crate::projectile::ProjectileClass;
use crate::projectile_data::load_projectile_class;
use crate::weapon_data::nth_member;

const PLAYER_PARAMS: &str = "content/serioussam2/databases/entityparams/playerpuppet.ep";
const PLAYER_PARAMS_DM: &str = "content/serioussam2/databases/entityparams/playerpuppet_dm.ep";
const OWNER: &str = "SPlayerPuppetParams";

/// What the player's parameter file says about throwing.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HandGrenade {
    /// `ppp_pgppHandGrenade`.
    pub class: ProjectileClass,
    /// `ppp_fMinBombThrowVelocity`, m/s.
    pub min_velocity: f32,
    /// `ppp_fMaxBombThrowVelocity`, m/s.
    pub max_velocity: f32,
    /// `ppp_fAddedPitchDeg`: the grenade leaves this far above the view.
    pub added_pitch_deg: f32,
    /// `ppp_fMinBombThrowPitchDeg`: at this launch pitch and below, the least speed.
    pub min_pitch_deg: f32,
    /// `ppp_fMaxBombThrowPitchDeg`: at this launch pitch and above, the most.
    pub max_pitch_deg: f32,
    /// `ppp_fHandGreandeRecoil` (sic): seconds between two throws.
    pub interval: f32,
}

impl HandGrenade {
    /// The player puppet's parameter file of a game: a deathmatch has its own, with its own grenade file
    /// (`HandGrenadeDM.ep`, T09-820); single player and co-op use `playerpuppet.ep`.
    #[must_use]
    pub const fn params_path(deathmatch: bool) -> &'static str {
        if deathmatch {
            PLAYER_PARAMS_DM
        } else {
            PLAYER_PARAMS
        }
    }

    /// The single player's, from `playerpuppet.ep`.
    ///
    /// # Errors
    /// The file or the projectile file it names cannot be read, or a number is missing.
    pub fn load(vfs: &dyn Vfs) -> Result<Self, String> {
        Self::load_for(vfs, false)
    }

    /// The numbers of a throw in a game of this kind ([`Self::params_path`]).
    ///
    /// # Errors
    /// As [`Self::load`].
    pub fn load_for(vfs: &dyn Vfs, deathmatch: bool) -> Result<Self, String> {
        let player_params = Self::params_path(deathmatch);
        let path = VfsPath::new(player_params).map_err(|e| format!("{player_params}: {e}"))?;
        let bytes = vfs
            .read(&path)
            .map_err(|e| format!("{player_params}: {e}"))?;
        let params =
            EntityParams::from_bytes(&bytes).map_err(|e| format!("{player_params}: {e}"))?;
        let member = |pos| nth_member(&params.root, OWNER, pos);
        let number = |pos| {
            member(pos)
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
                .ok_or_else(|| format!("{player_params}: no throw number at {pos}"))
        };
        let file = member(0)
            .and_then(ParamValue::as_file)
            .ok_or_else(|| format!("{player_params}: no hand grenade"))?;
        let file = VfsPath::new(file).map_err(|e| format!("{file}: {e}"))?;
        Ok(Self {
            class: load_projectile_class(vfs, &file)?,
            min_velocity: number(1)?,
            max_velocity: number(2)?,
            added_pitch_deg: number(3)?,
            min_pitch_deg: number(4)?,
            max_pitch_deg: number(5)?,
            interval: number(6)?,
        })
    }

    /// The direction and speed of a throw from a view looking along `forward` with `right` to its
    /// right. The launch is the view's pitch plus the added one, and the speed grows with it
    /// between the two pitch limits.
    #[must_use]
    pub fn launch(&self, forward: Vec3, right: Vec3) -> (Vec3, f32) {
        let view = forward.normalize_or_zero().y.clamp(-1.0, 1.0).asin();
        let pitch = view.to_degrees() + self.added_pitch_deg;
        let span = self.max_pitch_deg - self.min_pitch_deg;
        let share = if span > 0.0 {
            ((pitch - self.min_pitch_deg) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let speed = self.min_velocity + (self.max_velocity - self.min_velocity) * share;
        // Level ahead, also when looking straight up or down.
        let ahead = Vec3::Y.cross(right).normalize_or_zero();
        let (sin, cos) = pitch.to_radians().sin_cos();
        (ahead * cos + Vec3::Y * sin, speed)
    }
}

#[cfg(test)]
#[path = "hand_grenade_tests.rs"]
pub(crate) mod tests;
