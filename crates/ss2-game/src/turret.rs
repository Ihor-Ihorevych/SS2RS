//! Fixed mounts: what a turret puppet (`STurretCharacterEntity`) does with its brain's aim.
//!
//! A turret is bolted to the ground. Its brain can see, choose a foe and shoot, but it never
//! walks: the only movement it has is the gun turning towards the foe, at the parameter file's
//! rotation speed (`STurretPuppetParams.1`, `tpp_fRotationSpeed`, degrees per second; 180 in
//! every shipped turret file). The shipped gun also has an acceleration and a deceleration
//! (`tpp_fGunAcceleration`, `tpp_fGunDecceleration`, 400 in the files read); they are not
//! modelled, the gun turns at a constant rate.
//!
//! This module holds the arithmetic only ([`GameplayWorld::think_ai`](crate::entities::GameplayWorld::think_ai)
//! applies it): the heading convention is the engine's own, 0 faces -Z and a positive turn goes
//! towards -X, the same one the demo viewer draws headings in.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

/// The turn rate a turret turns at when its parameter file was never read, radians per second:
/// the 180 degrees per second every shipped turret file stores.
pub const DEFAULT_TURN_RATE: f32 = std::f32::consts::PI;

/// The class name of a placed turret (`docs/re/puppet-classes.md`: the placed turret, a fixed gun).
pub const TURRET_CLASS: &str = "STurretCharacterEntity";

/// The heading, in radians, of the model-to-world rotation `rotation` (0 faces -Z, a positive
/// turn goes towards -X).
#[must_use]
pub fn yaw_of(rotation: Quat) -> f32 {
    let forward = rotation * Vec3::NEG_Z;
    (-forward.x).atan2(-forward.z)
}

/// The heading that faces `to` from `from`, or `None` when the two are (nearly) one above the other.
#[must_use]
pub fn yaw_towards(from: Vec3, to: Vec3) -> Option<f32> {
    let (dx, dz) = (to.x - from.x, to.z - from.z);
    (dx * dx + dz * dz > 1e-6).then(|| (-dx).atan2(-dz))
}

/// The signed turn, in radians within (-pi, pi], from heading `current` to heading `desired`
/// along the shorter way, limited to `max_step` radians.
#[must_use]
pub fn turn_step(current: f32, desired: f32, max_step: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut delta = (desired - current).rem_euclid(tau);
    if delta > std::f32::consts::PI {
        delta -= tau;
    }
    delta.clamp(-max_step.abs(), max_step.abs())
}

/// `rotation` turned about the vertical axis towards the heading that faces `to` from `from`, by
/// at most `turn_rate * dt` radians (the pitch and roll the placement has are kept). `None` when
/// there is nothing to turn to or no turn happens.
#[must_use]
pub fn aimed(rotation: Quat, from: Vec3, to: Vec3, turn_rate: f32, dt: f32) -> Option<Quat> {
    let desired = yaw_towards(from, to)?;
    let step = turn_step(yaw_of(rotation), desired, turn_rate * dt);
    (step.abs() > 1e-6).then(|| (Quat::from_rotation_y(step) * rotation).normalize())
}

/// `STurretPuppetParams.1` of a parameter file, in radians per second, if the file is a turret's.
#[must_use]
pub fn turn_rate_of(root: &ParamObject) -> Option<f32> {
    match root.get("STurretPuppetParams", "1")? {
        ParamValue::Float(degrees) => Some((*degrees as f32).to_radians()),
        _ => None,
    }
}

/// [`turn_rate_of`] for the parameter file at `path`; `None` when the file cannot be read or is not
/// a turret's.
#[must_use]
pub fn read_turn_rate(vfs: &dyn Vfs, path: &str) -> Option<f32> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    turn_rate_of(&EntityParams::from_bytes(&bytes).ok()?.root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    #[test]
    fn heading_zero_faces_minus_z_and_positive_turns_towards_minus_x() {
        assert!((yaw_towards(Vec3::ZERO, Vec3::new(0.0, 0.0, -5.0)).unwrap()).abs() < 1e-6);
        let towards_minus_x = yaw_towards(Vec3::ZERO, Vec3::new(-5.0, 0.0, 0.0)).unwrap();
        assert!((towards_minus_x - FRAC_PI_2).abs() < 1e-6);
        let rotation = Quat::from_rotation_y(0.7);
        assert!((yaw_of(rotation) - 0.7).abs() < 1e-5);
    }

    #[test]
    fn the_turn_takes_the_short_way_and_is_limited_to_the_step() {
        assert!((turn_step(0.1, -0.1, 1.0) + 0.2).abs() < 1e-6);
        // 170 degrees to -170 degrees is a 20 degree turn the positive way, not 340 the other.
        let (a, b) = (170f32.to_radians(), (-170f32).to_radians());
        assert!((turn_step(a, b, 1.0) - 20f32.to_radians()).abs() < 1e-5);
        assert!((turn_step(0.0, 3.0, 0.25) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn aiming_turns_by_at_most_the_rate_and_reaches_the_foe() {
        let from = Vec3::new(10.0, 3.0, 10.0);
        let foe = Vec3::new(10.0, 3.0, 50.0); // behind a puppet that faces -Z
        let mut rotation = Quat::IDENTITY;
        let first = aimed(rotation, from, foe, PI, 0.1).unwrap();
        assert!((yaw_of(first).abs() - 0.1 * PI).abs() < 1e-4);
        for _ in 0..40 {
            if let Some(next) = aimed(rotation, from, foe, PI, 0.1) {
                rotation = next;
            }
        }
        assert!(
            (yaw_of(rotation).abs() - PI).abs() < 1e-3,
            "{}",
            yaw_of(rotation)
        );
        // Already facing it: nothing to do.
        assert!(aimed(rotation, from, foe, PI, 0.1).is_none());
    }

    #[test]
    fn a_foe_straight_above_gives_no_heading() {
        assert!(yaw_towards(Vec3::ZERO, Vec3::new(0.0, 9.0, 0.0)).is_none());
    }
}
