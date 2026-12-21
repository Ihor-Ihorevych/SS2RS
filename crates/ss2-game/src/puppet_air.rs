//! The air control of a thrown puppet (roadmap T09-253; `docs/re/bouncer-motor-joint-rules.md`
//! section 2). A launch pad hands a legged puppet three numbers with the throw (the window in
//! seconds, the force factor and the wished-speed multiplier); this is what the puppet's motion
//! joint then does with them in the air.
//!
//! **What the original does.** Every step in the air the joint's two force limits are zero unless
//! the window is open (the throw, or the last time the feet were on the floor, is at most the
//! window ago) **and** the puppet has asked to move more than 0.2 s after leaving the floor (its
//! last step with thrust is more than 0.2 s after the take-off). With air control both limits are
//! the land numbers times the factor and the wished speed is multiplied by the multiplier.
//!
//! **Here.** [`AirFlight`] keeps the three numbers, the time since the throw and the time of the
//! last thrust; [`AirFlight::steer`] gives the new horizontal velocity of a puppet in flight from
//! the velocity it wishes (what its brain's walk asked for this tick).
//!
//! **Stand-ins, labelled.** The land force numbers are the player's air numbers
//! ([`ss2_physics::controller::WalkConfig::PROVISIONAL`]: 37.5 and 22.5 for the ordinary factor
//! 0.5), not the puppet's own `pep_fAcceleration` (the puppet record's numbers are not read
//! here); the "floor touch" of a thrown puppet is the throw.
//!
//! Sim-safe: deterministic, no clock.

use ss2_core::math::Vec3;
use ss2_physics::controller::{AIR_CONTROL_FACTOR, AirControl, WalkConfig};

/// A puppet must have pushed this long (seconds) after the throw before it steers (the legged
/// air-control rule's 0.2 s).
pub const PUSH_LEAST: f32 = 0.2;

/// The state of one thrown puppet's air control.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AirFlight {
    /// What the pad handed over.
    pub window: AirControl,
    /// Seconds since the throw.
    pub age: f32,
    /// Seconds after the throw of the last step in which the puppet asked to move (0 before any).
    pub last_push: f32,
}

impl AirFlight {
    /// A throw with `window` just now.
    #[must_use]
    pub fn new(window: AirControl) -> Self {
        Self {
            window: window.sanitised(),
            age: 0.0,
            last_push: 0.0,
        }
    }

    /// Whether the puppet steers right now: the window is open and the last push came more than
    /// [`PUSH_LEAST`] after the throw.
    #[must_use]
    pub fn steers(&self) -> bool {
        self.age <= self.window.period && self.last_push > PUSH_LEAST
    }

    /// One step of `dt` seconds. `velocity` is the puppet's horizontal velocity (its y is left
    /// alone and returned as given), `wish` the velocity its walk asked for (zero when it stands).
    /// Returns the velocity after the step.
    pub fn steer(&mut self, velocity: Vec3, wish: Vec3, dt: f32) -> Vec3 {
        self.age += dt;
        let wish = Vec3::new(wish.x, 0.0, wish.z);
        if wish.length_squared() > 1e-8 {
            self.last_push = self.age;
        }
        if !self.steers() {
            return velocity;
        }
        let cfg = WalkConfig::PROVISIONAL;
        let scale = self.window.factor / AIR_CONTROL_FACTOR;
        let (accel, brake) = (cfg.air_accel * scale * dt, cfg.air_brake * scale * dt);
        let target = wish * self.window.velocity_multiplier;
        let horizontal = Vec3::new(velocity.x, 0.0, velocity.z);
        let new = motor(horizontal, target, accel, brake);
        Vec3::new(new.x, velocity.y, new.z)
    }

    /// Whether the window is over for good (the puppet need not be steered any more).
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.age > self.window.period
    }
}

/// The motion joint: push along the wished direction by at most `accel`, brake by at most
/// `brake`, and shed what goes across it at `brake`; with no wish shed it all at `brake`.
fn motor(velocity: Vec3, target: Vec3, accel: f32, brake: f32) -> Vec3 {
    let speed = target.length();
    if speed < 1e-6 {
        return towards(velocity, Vec3::ZERO, brake);
    }
    let axis = target / speed;
    let along = velocity.dot(axis);
    let across = velocity - axis * along;
    let along = if along < speed {
        (along + accel).min(speed)
    } else {
        (along - brake).max(speed)
    };
    axis * along + towards(across, Vec3::ZERO, brake)
}

fn towards(from: Vec3, to: Vec3, max: f32) -> Vec3 {
    let d = to - from;
    let len = d.length();
    if len <= max || len < 1e-9 {
        to
    } else {
        from + d / len * max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 30.0;

    fn run(air: &mut AirFlight, wish: Vec3, seconds: f32) -> Vec3 {
        let mut v = Vec3::new(0.0, 5.0, 0.0);
        let mut t = 0.0;
        while t < seconds {
            v = air.steer(v, wish, DT);
            t += DT;
        }
        v
    }

    #[test]
    fn a_puppet_that_never_pushes_does_not_steer() {
        let mut air = AirFlight::new(AirControl::default());
        let v = air.steer(Vec3::new(3.0, 1.0, 0.0), Vec3::ZERO, DT);
        assert_eq!(v, Vec3::new(3.0, 1.0, 0.0));
        assert!(!air.steers());
    }

    #[test]
    fn it_steers_only_after_pushing_more_than_a_fifth_of_a_second() {
        let mut air = AirFlight::new(AirControl {
            period: 10.0,
            factor: 1.0,
            velocity_multiplier: 1.0,
        });
        let wish = Vec3::new(4.0, 0.0, 0.0);
        let v = run(&mut air, wish, 0.15);
        assert_eq!(v.x, 0.0, "no push for 0.2 s yet");
        let v = run(&mut air, wish, 0.6);
        assert!(v.x > 0.0, "{v:?}");
    }

    #[test]
    fn the_window_closes() {
        let mut air = AirFlight::new(AirControl {
            period: 0.5,
            factor: 1.0,
            velocity_multiplier: 1.0,
        });
        let v = run(&mut air, Vec3::new(4.0, 0.0, 0.0), 2.0);
        // Steered only inside 0.5 s: 0.3 s of it, at 75 m/s^2 at most.
        assert!(v.x > 0.0 && v.x <= 4.0, "{v:?}");
        let again = air.steer(v, Vec3::new(-4.0, 0.0, 0.0), DT);
        assert_eq!(again, v);
        assert!(air.is_over());
    }

    #[test]
    fn a_factor_of_zero_never_steers() {
        let mut air = AirFlight::new(AirControl {
            period: 10000.0,
            factor: 0.0,
            velocity_multiplier: 1.0,
        });
        let v = run(&mut air, Vec3::new(4.0, 0.0, 0.0), 2.0);
        assert_eq!(v.x, 0.0);
    }

    #[test]
    fn the_multiplier_scales_the_wished_speed_and_a_stray_one_counts_as_one() {
        let mk = |m| {
            AirFlight::new(AirControl {
                period: 10000.0,
                factor: 10.0,
                velocity_multiplier: m,
            })
        };
        let wish = Vec3::new(4.0, 0.0, 0.0);
        assert!((run(&mut mk(2.0), wish, 2.0).x - 8.0).abs() < 1e-4);
        assert!((run(&mut mk(f32::NAN), wish, 2.0).x - 4.0).abs() < 1e-4);
    }

    #[test]
    fn a_bigger_factor_gets_up_to_speed_sooner() {
        let at = |factor| {
            let mut air = AirFlight::new(AirControl {
                period: 10000.0,
                factor,
                velocity_multiplier: 1.0,
            });
            run(&mut air, Vec3::new(20.0, 0.0, 0.0), 0.6).x
        };
        assert!(at(1.0) > at(0.5));
    }

    #[test]
    fn the_vertical_speed_is_left_alone() {
        let mut air = AirFlight::new(AirControl {
            period: 10000.0,
            factor: 1.0,
            velocity_multiplier: 1.0,
        });
        let v = run(&mut air, Vec3::new(4.0, 0.0, 0.0), 1.0);
        assert_eq!(v.y, 5.0);
    }
}
