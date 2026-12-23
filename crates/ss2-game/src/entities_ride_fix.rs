//! A tilted ride and its "to fix" prompt (roadmap T09-245). A child of `entities`.
//!
//! **What the original does** (`IsRideFixed`, `AutoFixRide`, `AutoFixingRideState`, read in the
//! decompiled game code): a ride is "fixed" while the absolute pitch and the absolute bank of its
//! orientation are both at most [`FALL_OUT_LIMIT`] (80 degrees, `ggp_fWheeledVehicleFallOutPitch`
//! and `ggp_fWheeledVehicleFallOutBanking`). The use prompt over a ride that is not fixed reads
//! "Press {plcmdUse} to fix" (`UseButtonToFix`) instead of "to enter", and the use key does not
//! seat the player: it tells the ride to right itself with the player as its fixer. The ride's
//! balance joint then turns it upright at [`CORRECTION_SPEED`] (30 degrees a second) for up to
//! [`FIX_SECONDS`] (10 s), ending earlier once the doubled pitch and bank are within the limit
//! (both within 40 degrees); the ride is a ride again after that.
//!
//! **Here** a placed ride can only be tilted by its placement (a ride's body does not tip over),
//! and righting it turns the model upright (about its own heading, whatever the fixer's side) at
//! the same speed until it is upright; the original's balance joint leaves a ride where the
//! physics holds it, which is not modelled. Stand-in, labelled: the pose maths of the original's
//! joint (which axes, which sign) was not read in full.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_sim::EntityId;
use ss2_sim::model::Transform;

use super::GameplayWorld;

/// The pitch and the bank, radians, beyond which a ride is not fixed (80 degrees).
pub const FALL_OUT_LIMIT: f32 = 80.0 * std::f32::consts::PI / 180.0;
/// How fast the ride rights itself, radians per second (30 degrees).
pub const CORRECTION_SPEED: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// How long the righting goes on at most, seconds.
pub const FIX_SECONDS: f32 = 10.0;

/// The pitch and the bank of an orientation, absolute values in radians.
#[must_use]
pub fn tilt_of(rotation: Quat) -> (f32, f32) {
    let forward = rotation * Vec3::NEG_Z;
    let (right, up) = (rotation * Vec3::X, rotation * Vec3::Y);
    // The pitch is up to a quarter turn; the bank goes round to upside down.
    (
        forward.y.clamp(-1.0, 1.0).asin().abs(),
        right.y.atan2(up.y).abs(),
    )
}

/// The upright orientation a ride in `rotation` is righted to: the same heading, taken from its
/// front, or from its side when it stands on its nose.
#[must_use]
pub fn upright_of(rotation: Quat) -> Quat {
    let forward = rotation * Vec3::NEG_Z;
    if forward.x * forward.x + forward.z * forward.z > 0.04 {
        return Quat::from_rotation_y(crate::turret::yaw_of(rotation));
    }
    let right = rotation * Vec3::X;
    Quat::from_rotation_y((-right.z).atan2(right.x))
}

/// Whether an orientation is one the ride can be entered at (`IsRideFixed`).
#[must_use]
pub fn is_fixed(rotation: Quat) -> bool {
    let (pitch, bank) = tilt_of(rotation);
    pitch <= FALL_OUT_LIMIT && bank <= FALL_OUT_LIMIT
}

impl GameplayWorld {
    /// Whether the ride `ride` stands so that a player can get in (`IsRideFixed`); a ride that
    /// does not exist counts as fixed.
    #[must_use]
    pub fn ride_is_fixed(&self, ride: EntityId) -> bool {
        self.puppets.get(&ride).is_none_or(|p| {
            let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
            is_fixed(rotation)
        })
    }

    /// Whether the ride rights itself now.
    #[must_use]
    pub fn ride_is_fixing(&self, ride: EntityId) -> bool {
        self.rides.fixing.contains_key(&ride)
    }

    /// The use key over a ride that is not fixed (`AutoFixRide`): it starts to right itself.
    /// `false` when it is fixed, or already at it.
    pub fn fix_ride(&mut self, ride: EntityId) -> bool {
        if self.ride_is_fixed(ride) || self.rides.fixing.contains_key(&ride) {
            return false;
        }
        self.rides.fixing.insert(ride, FIX_SECONDS);
        true
    }

    /// One step of every ride that rights itself.
    pub(super) fn step_ride_fixing(&mut self, dt: f32) {
        let ids: Vec<EntityId> = self.rides.fixing.keys().copied().collect();
        for id in ids {
            let Some(left) = self.rides.fixing.get(&id).copied() else {
                continue;
            };
            let Some(puppet) = self.puppets.get_mut(&id) else {
                self.rides.fixing.remove(&id);
                continue;
            };
            let (_, rotation, position) = puppet.model_transform.to_scale_rotation_translation();
            let upright = upright_of(rotation);
            let angle = rotation.angle_between(upright);
            let turned = if angle <= CORRECTION_SPEED * dt {
                upright
            } else {
                rotation.slerp(upright, CORRECTION_SPEED * dt / angle)
            };
            let transform = Transform::new(turned.to_array(), position.to_array());
            if self.model.set_world_transform(id, transform).is_ok() {
                puppet.model_transform = Mat4::from_rotation_translation(turned, position);
            }
            // Over after the time, or once the doubled pitch and bank are within the limit.
            let (pitch, bank) = tilt_of(turned);
            let left = left - dt;
            if left <= 0.0 || (2.0 * pitch <= FALL_OUT_LIMIT && 2.0 * bank <= FALL_OUT_LIMIT) {
                self.rides.fixing.remove(&id);
                // The original's joint stops holding it; here it is upright.
                if let Some(puppet) = self.puppets.get_mut(&id) {
                    let upright = upright_of(turned);
                    let transform = Transform::new(upright.to_array(), position.to_array());
                    if self.model.set_world_transform(id, transform).is_ok() {
                        puppet.model_transform = Mat4::from_rotation_translation(upright, position);
                    }
                }
            } else {
                self.rides.fixing.insert(id, left);
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_ride_fix_tests.rs"]
mod tests;
