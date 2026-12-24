//! How a walking puppet gets up to its speed and comes to a stop (T09-099).
//!
//! The original moves a puppet with a motion joint: a target velocity and two force limits, the puppet's mass times
//! `pep_fAcceleration` while it is driven and times `pep_fDecceleration` while it brakes, each times the band's
//! multiplier (`docs/re/bouncer-motor-joint-rules.md` section 2). So a puppet needs a moment to its full speed, and one
//! that stops pushing (it ran past its foe and has to turn, it starts an attack) skids on the way it was going.
//!
//! On a floor both forces go by the floor's material and slope ([`floor_grip`], T09-800).
//!
//! **Stand-ins:** the two numbers are taken as metres per second squared one for one; the way of a driven step is the
//! wanted one at once and only the speed along it builds up, so that a puppet lands exactly on the points of its route
//! instead of circling them; a shorter step than the last one (it arrives) is taken as it is.

use ss2_core::math::Vec3;

/// The deepest ledge a skid takes a puppet down, metres (its own walk goes down deeper ones).
pub(crate) const SKID_DROP: f32 = 0.5;
/// A skid slower than this ends, metres per second.
const STOPPED: f32 = 0.3;

/// What both forces of a puppet standing on a floor are multiplied by (T09-800): the friction number of the floor's
/// material (`CMaterialAttributes.2`; 0.707 without one) and `normal_y`, the vertical part of the floor's unit normal.
/// About 1 on a flat floor of the default material, 1.39 on grass, 0.24 on ice.
#[must_use]
pub(crate) fn floor_grip(friction: f32, normal_y: f32) -> f32 {
    2.0 * 0.707 * friction.max(0.0) * normal_y.clamp(0.0, 1.0)
}

/// The two accelerations of a puppet, metres per second squared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Forces {
    /// While it is driven.
    pub(crate) drive: f32,
    /// While it brakes.
    pub(crate) brake: f32,
}

/// The step of `dt` seconds of a puppet that moved at `was` (horizontal) and wants to move by `wanted`.
#[must_use]
pub(crate) fn step(was: Vec3, wanted: Vec3, forces: Forces, dt: f32) -> Vec3 {
    let wanted = Vec3::new(wanted.x, 0.0, wanted.z);
    let was = Vec3::new(was.x, 0.0, was.z);
    let usable = |a: f32| a.is_finite() && a > 0.0;
    if !(dt > 0.0 && was.is_finite()) {
        return wanted;
    }
    let length = wanted.length();
    let Some(way) = wanted.try_normalize() else {
        let speed = was.length();
        if !usable(forces.brake) || speed <= STOPPED {
            return Vec3::ZERO;
        }
        let left = (speed - forces.brake * dt).max(0.0);
        return was * (left / speed) * dt;
    };
    if !usable(forces.drive) {
        return wanted;
    }
    let speed = was.dot(way).max(0.0) + forces.drive * dt;
    way * length.min(speed * dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const KLEER: Forces = Forces {
        drive: 200.0,
        brake: 40.0,
    };

    #[test]
    fn a_puppet_gets_up_to_speed_and_skids_to_a_stop() {
        let mut v = Vec3::ZERO;
        let wanted = Vec3::X * 14.0 * DT;
        let mut ticks = 0;
        while v.length() < 13.99 {
            v = step(v, wanted, KLEER, DT) / DT;
            ticks += 1;
            assert!(ticks < 10);
        }
        assert_eq!(ticks, 5, "14 m/s at 200 m/s2");
        // It stops pushing: 14 m/s at 40 m/s2 is 0.35 s and about 2.45 m less the discrete steps.
        let (mut way, mut seconds) = (0.0, 0.0);
        while v != Vec3::ZERO {
            let by = step(v, Vec3::ZERO, KLEER, DT);
            assert!(by.z == 0.0 && by.x >= 0.0);
            way += by.x;
            seconds += DT;
            v = by / DT;
        }
        assert!((2.2..2.5).contains(&way), "{way}");
        assert!((0.3..0.4).contains(&seconds), "{seconds}");
    }

    #[test]
    fn it_lands_on_a_point_of_its_route_and_turns_there() {
        let near = Vec3::new(0.0, 0.0, 0.02);
        assert!((step(Vec3::Z * 9.0, near, KLEER, DT) - near).length() < 1e-6);
        // Square to the way it went: the speed builds up again along the new way.
        let by = step(Vec3::Z * 9.0, Vec3::X * 9.0 * DT, KLEER, DT);
        assert!(by.z == 0.0 && (by.x / DT - 200.0 * DT).abs() < 1e-3, "{by}");
    }

    #[test]
    fn the_floor_s_grip_goes_by_its_material_and_its_slope() {
        assert!((floor_grip(std::f32::consts::FRAC_1_SQRT_2, 1.0) - 1.0).abs() < 1e-3);
        assert!((floor_grip(0.983, 1.0) - 1.39).abs() < 1e-2, "grass");
        assert!((floor_grip(0.707, 0.8) - 0.8).abs() < 1e-3, "a slope");
        assert_eq!(floor_grip(0.707, -0.5), 0.0);
    }

    #[test]
    fn a_record_without_numbers_moves_at_once() {
        let none = Forces {
            drive: 0.0,
            brake: f32::NAN,
        };
        let wanted = Vec3::X * 0.1;
        assert_eq!(step(Vec3::ZERO, wanted, none, DT), wanted);
        assert_eq!(step(Vec3::X * 5.0, Vec3::ZERO, none, DT), Vec3::ZERO);
        assert_eq!(step(Vec3::NAN, wanted, KLEER, DT), wanted);
    }
}
