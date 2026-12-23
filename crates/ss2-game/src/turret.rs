//! Fixed mounts: what a turret puppet (`STurretCharacterEntity`) does with its brain's aim.
//!
//! A turret is bolted to the ground. Its brain can see, choose a foe and shoot, but it never
//! walks: the only movement it has is the gun turning towards the foe, at the parameter file's
//! rotation speed (`STurretPuppetParams.1`, `tpp_fRotationSpeed`, degrees per second; 180 in
//! every shipped turret file). The shipped gun also has an acceleration and a deceleration
//! (`tpp_fGunAcceleration`, `tpp_fGunDecceleration`, 400 in the files read): the original drives
//! the gun's joint towards the wanted heading with a motor whose top speed is the rotation speed
//! and whose force is the gun's inertia times the acceleration. [`spin_step`] is that as
//! arithmetic (T09-169): the gun speeds up at the acceleration, never faster than the rotation
//! speed, and slows down at the deceleration so that it stops on the heading. The player's
//! turret turns so, and (T09-225) so does a turret's own brain ([`GunMotion`], [`aimed_spin`]); both
//! also tilt the gun up and down towards what they aim at ([`GunMotion::pitch`]).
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

/// One step of `dt` seconds of a gun at heading `current` turning at `speed` radians per second
/// (positive towards -X) towards heading `desired`, with a top speed of `max_speed`, speeding up at
/// `accel` and slowing down at `decel` radians per second squared (module docs). Returns the turn
/// of this step and the new speed. The gun slows down soon enough to stop on the heading, and does
/// not pass it.
#[must_use]
pub fn spin_step(
    current: f32,
    desired: f32,
    speed: f32,
    max_speed: f32,
    (accel, decel): (f32, f32),
    dt: f32,
) -> (f32, f32) {
    let max_speed = max_speed.abs();
    let (accel, decel) = (accel.abs(), decel.abs());
    if dt.is_nan() || dt <= 0.0 || !speed.is_finite() {
        return (0.0, 0.0);
    }
    let left = turn_step(current, desired, f32::INFINITY);
    // The speed it may have here and still stop on the heading at the deceleration.
    let stopping = (2.0 * decel * left.abs()).sqrt();
    let wanted = left.signum() * max_speed.min(stopping);
    let wanted = if left == 0.0 { 0.0 } else { wanted };
    // Speeding up in the same direction is the acceleration; anything else is braking.
    let rate = if wanted * speed >= 0.0 && wanted.abs() > speed.abs() {
        accel
    } else {
        decel
    };
    let change = (wanted - speed).clamp(-rate * dt, rate * dt);
    let speed = speed + change;
    let step = speed * dt;
    if step * left >= 0.0 && step.abs() >= left.abs() {
        // There: stop on it.
        return (left, 0.0);
    }
    (step, speed)
}

/// How far a gun tilts when its model's joint says nothing, radians: down and up (the range of the
/// turrets' ride camera, 30 degrees down and 45 up). Every retail turret has its own joint limits
/// ([`crate::turret_joint::pitch_limits`], `tpe_fDnJointLimitEul` and `tpe_fUpJointLimitEul`),
/// which [`GunMotion::limits`] holds.
pub const PITCH_RANGE: (f32, f32) = (-std::f32::consts::FRAC_PI_6, std::f32::consts::FRAC_PI_4);

/// What a fixed mount's gun is doing (T09-225): how fast it turns about the vertical and which
/// way it tilts. The turn is the puppet's own heading ([`yaw_of`]); the tilt is only drawn (the gun
/// part of the model is turned about its pivot, `ss2-app`) and moves the muzzles of a ridden gun.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GunMotion {
    /// The turning speed about the vertical, radians per second, positive towards -X.
    pub yaw_speed: f32,
    /// The tilt, radians, positive up.
    pub pitch: f32,
    /// The tilting speed, radians per second.
    pub pitch_speed: f32,
    /// How far it may tilt, down (negative) and up, radians: its model's joint limits (T09-245);
    /// `None` until they are read ([`PITCH_RANGE`] meanwhile).
    pub limits: Option<(f32, f32)>,
}

impl GunMotion {
    /// How far the gun may tilt now, radians: down (negative) and up.
    #[must_use]
    pub fn range(&self) -> (f32, f32) {
        self.limits.unwrap_or(PITCH_RANGE)
    }

    /// One step of `dt` seconds of the tilt towards `desired` (clamped to [`Self::range`]), at the
    /// gun's top speed `max_speed` and its acceleration and deceleration `accel`.
    pub fn tilt_towards(&mut self, desired: f32, max_speed: f32, accel: (f32, f32), dt: f32) {
        let range = self.range();
        let desired = desired.clamp(range.0, range.1);
        let (step, speed) = spin_step(self.pitch, desired, self.pitch_speed, max_speed, accel, dt);
        self.pitch = (self.pitch + step).clamp(range.0, range.1);
        self.pitch_speed = speed;
    }

    /// The gun is at rest.
    pub fn stop(&mut self) {
        self.yaw_speed = 0.0;
        self.pitch_speed = 0.0;
    }
}

/// The tilt that points from `from` at `to`, radians, positive up; `None` when the two are one
/// above the other (or the same).
#[must_use]
pub fn pitch_towards(from: Vec3, to: Vec3) -> Option<f32> {
    let d = to - from;
    let level = (d.x * d.x + d.z * d.z).sqrt();
    (level > 1e-3 || d.y.abs() > 1e-3).then(|| d.y.atan2(level))
}

/// [`aimed`] with the gun's own speeding up and slowing down: `rotation` turned about the
/// vertical towards the heading that faces `to` from `from`, at the top speed `top` radians per
/// second, `accel` (acceleration, deceleration) in radians per second squared, starting from the
/// speed `motion.yaw_speed`, which this updates. `None` when nothing turns.
#[must_use]
pub fn aimed_spin(
    rotation: Quat,
    from: Vec3,
    to: Vec3,
    top: f32,
    accel: (f32, f32),
    motion: &mut GunMotion,
    dt: f32,
) -> Option<Quat> {
    let Some(desired) = yaw_towards(from, to) else {
        motion.yaw_speed = 0.0;
        return None;
    };
    let (step, speed) = spin_step(yaw_of(rotation), desired, motion.yaw_speed, top, accel, dt);
    motion.yaw_speed = speed;
    (step.abs() > 1e-7).then(|| (Quat::from_rotation_y(step) * rotation).normalize())
}

/// `tpp_fGunAcceleration` and `tpp_fGunDecceleration` of a parameter file, in radians per second
/// squared; infinite (the gun turns at its full speed at once) where the file has none.
#[must_use]
pub fn gun_acceleration_of(root: &ParamObject) -> (f32, f32) {
    let read = |name: &str| {
        root.find(name)
            .and_then(ParamValue::as_f64)
            .map(|v| (v as f32).to_radians())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(f32::INFINITY)
    };
    (read("tpp_fGunAcceleration"), read("tpp_fGunDecceleration"))
}

/// `STurretPuppetParams.1` of a parameter file, in radians per second, if the file is a turret's.
#[must_use]
pub fn turn_rate_of(root: &ParamObject) -> Option<f32> {
    match root.get("STurretPuppetParams", "1")? {
        ParamValue::Float(degrees) => Some((*degrees as f32).to_radians()),
        _ => None,
    }
}

/// `tpp_fGunAcceleration` and `tpp_fGunDecceleration` of the parameter file at `path` (see
/// [`gun_acceleration_of`]); `None` when the file cannot be read.
#[must_use]
pub fn read_gun_acceleration(vfs: &dyn Vfs, path: &str) -> Option<(f32, f32)> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    Some(gun_acceleration_of(
        &EntityParams::from_bytes(&bytes).ok()?.root,
    ))
}

/// How far the gun of the turret whose parameter file is at `path` tilts, radians, down
/// (negative) and up: its model's up-down joint ([`crate::turret_joint::pitch_limits`]); `None`
/// when the file or the joint cannot be read.
#[must_use]
pub fn read_pitch_limits(vfs: &dyn Vfs, path: &str) -> Option<(f32, f32)> {
    let model = crate::model_clips::puppet_model_path(vfs, path)?;
    crate::turret_joint::pitch_limits(&vfs.read(&VfsPath::new(&model).ok()?).ok()?)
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
    fn the_gun_speeds_up_turns_and_stops_on_the_heading() {
        let (top, accel) = (PI, 400f32.to_radians());
        let dt = 1.0 / 60.0;
        // The first step only starts it.
        let (step, speed) = spin_step(0.0, 2.0, 0.0, top, (accel, accel), dt);
        assert!((speed - accel * dt).abs() < 1e-5 && step > 0.0 && step < 0.01);
        let (mut at, mut speed, mut peak) = (0.0f32, 0.0f32, 0.0f32);
        for _ in 0..600 {
            let (step, s) = spin_step(at, 2.0, speed, top, (accel, accel), dt);
            at += step;
            speed = s;
            peak = peak.max(speed);
            assert!(at <= 2.0 + 1e-5, "it does not pass the heading");
        }
        assert!((at - 2.0).abs() < 1e-4 && speed == 0.0, "{at} {speed}");
        assert!(peak <= top + 1e-5 && peak > 0.9 * top, "{peak}");
        // Turning the other way it first brakes.
        let (_, s) = spin_step(0.0, -1.0, top, top, (accel, accel), dt);
        assert!(s < top && s > 0.0);
        // Without an acceleration it turns at its full speed at once.
        let inf = f32::INFINITY;
        let (step, _) = spin_step(0.0, 2.0, 0.0, top, (inf, inf), dt);
        assert!((step - top * dt).abs() < 1e-5);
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
    fn a_turret_s_own_brain_turns_its_gun_with_the_acceleration_and_stops_on_the_foe() {
        let from = Vec3::new(10.0, 3.0, 10.0);
        let foe = Vec3::new(10.0, 3.0, 50.0); // half a turn away from a puppet facing -Z
        let accel = (400f32.to_radians(), 400f32.to_radians());
        let dt = 1.0 / 60.0;
        let mut motion = GunMotion::default();
        let mut rotation = Quat::IDENTITY;
        let first = aimed_spin(rotation, from, foe, PI, accel, &mut motion, dt).unwrap();
        assert!(
            yaw_of(first).abs() < 0.01,
            "the first step only starts it: {}",
            yaw_of(first)
        );
        let mut peak = 0.0f32;
        for _ in 0..600 {
            if let Some(next) = aimed_spin(rotation, from, foe, PI, accel, &mut motion, dt) {
                rotation = next;
            }
            peak = peak.max(motion.yaw_speed.abs());
        }
        assert!(
            (yaw_of(rotation).abs() - PI).abs() < 1e-3,
            "{}",
            yaw_of(rotation)
        );
        assert!(
            motion.yaw_speed == 0.0 && peak <= PI + 1e-4 && peak > 0.9 * PI,
            "{peak}"
        );
        // Without an acceleration it is the constant rate again.
        let mut motion = GunMotion::default();
        let inf = (f32::INFINITY, f32::INFINITY);
        let step = aimed_spin(Quat::IDENTITY, from, foe, PI, inf, &mut motion, 0.1).unwrap();
        assert!((yaw_of(step).abs() - 0.1 * PI).abs() < 1e-4);
    }

    #[test]
    fn the_gun_tilts_towards_a_foe_above_and_below_within_its_range() {
        let up = pitch_towards(Vec3::ZERO, Vec3::new(0.0, 10.0, -10.0)).unwrap();
        assert!((up - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        let down = pitch_towards(Vec3::ZERO, Vec3::new(3.0, -3.0, 0.0)).unwrap();
        assert!(down < 0.0);
        assert!(pitch_towards(Vec3::ONE, Vec3::ONE).is_none());
        let mut gun = GunMotion::default();
        let inf = (f32::INFINITY, f32::INFINITY);
        for _ in 0..100 {
            gun.tilt_towards(2.0, PI, inf, 0.1);
        }
        assert!((gun.pitch - PITCH_RANGE.1).abs() < 1e-5, "{}", gun.pitch);
        for _ in 0..100 {
            gun.tilt_towards(-2.0, PI, inf, 0.1);
        }
        assert!((gun.pitch - PITCH_RANGE.0).abs() < 1e-5);
    }

    /// T09-245: a gun with joint limits of its own goes no further than they say (the cannon's
    /// are 5 degrees down and 20 up), however it is asked.
    #[test]
    fn the_joint_limits_of_the_model_bound_the_tilt() {
        let mut gun = GunMotion {
            limits: Some((-5f32.to_radians(), 20f32.to_radians())),
            ..GunMotion::default()
        };
        let inf = (f32::INFINITY, f32::INFINITY);
        for _ in 0..100 {
            gun.tilt_towards(2.0, PI, inf, 0.1);
        }
        assert!(
            (gun.pitch - 20f32.to_radians()).abs() < 1e-5,
            "{}",
            gun.pitch
        );
        for _ in 0..100 {
            gun.tilt_towards(-2.0, PI, inf, 0.1);
        }
        assert!(
            (gun.pitch + 5f32.to_radians()).abs() < 1e-5,
            "{}",
            gun.pitch
        );
        assert_eq!(GunMotion::default().range(), PITCH_RANGE);
    }

    #[test]
    fn a_foe_straight_above_gives_no_heading() {
        assert!(yaw_towards(Vec3::ZERO, Vec3::new(0.0, 9.0, 0.0)).is_none());
    }
}
