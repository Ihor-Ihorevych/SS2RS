//! Weight plates and the things put on them (roadmap T09-158): the generic motor, the body on a
//! slider joint it holds, and how a prop is carried and thrown.
//!
//! **What the original does** (`docs/re/bouncer-motor-joint-rules.md` section 4,
//! `docs/re/puppet-carry-rides.md` section 1, and the retail data). A weight plate is a prop whose
//! mechanism is one body on a slider joint, held up by a generic motor of the level that a script
//! drives. The motor's force is a limit: whatever weighs more than it can hold pushes the plate
//! down, to where a custom detector the script registered the plate with sees it. `1_1_jungle`'s
//! plate is 100 kg on 0.3 m of travel under a motor of 5500 N and the level's gravity of 30 m/s²:
//! it stays up by itself and goes down under the player (100 kg) or under three of the 33 kg
//! stones lying beside it.
//!
//! **Stand-ins, labelled.** One axis only: a motor moves nothing but a slider (a motor on a free
//! body does nothing here, and the angular axes none at all). What stands or lies on the plate
//! adds its mass to it; there is no impact of a landing.
//!
//! Sim-safe: plain arithmetic.

use ss2_core::math::{Quat, Vec3};

/// The mass of the player's mechanism, kilograms (`Player.mch`, template `Default`).
pub const PLAYER_MASS: f32 = 100.0;
/// The mass at which the player's grip is at its slowest (`pp_omObjectManipulation`, the
/// default): a prop of that mass or more is still taken (the big banana of `1_2` is 187 kg) but
/// follows the view at the slowest speed, and a throw of it is capped.
pub const CARRY_MASS_LIMIT: f32 = 100.0;
/// The part of the distance to a motor's target position it closes in one step
/// (`phy_fLimitSp`).
const POSITION_GAIN: f32 = 0.2;
/// The step a slider is moved by, seconds.
pub const SLIDER_STEP: f32 = 1.0 / 60.0;

/// What a script has set on one axis of a motor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotorAxis {
    /// The most force the motor pushes with, newtons; 0 or less: the axis is no motor.
    pub force: f32,
    /// The speed it drives at; with [`Self::position`] set, the fastest it goes there.
    pub velocity: f32,
    /// Where it holds, if anywhere, metres from where the joint was made.
    pub position: Option<f32>,
}

/// A slider body as it is now: how far along its line, and how fast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider {
    /// The line, world space, unit length.
    pub axis: Vec3,
    /// The ends of the travel, metres from where the level has the body.
    pub min: f32,
    /// See [`Self::min`].
    pub max: f32,
    /// Where it is.
    pub offset: f32,
    /// Metres per second along [`Self::axis`].
    pub speed: f32,
}

impl Slider {
    /// A body at rest where the level has it.
    #[must_use]
    pub fn new(axis: Vec3, min: f32, max: f32) -> Self {
        Self {
            axis: axis.normalize_or_zero(),
            min: min.min(0.0),
            max: max.max(0.0),
            offset: 0.0,
            speed: 0.0,
        }
    }

    /// Move on by `h` seconds: the body weighs `mass` kilograms with all that is on it, the
    /// level pulls down at `gravity` and `motors` drive it (their numbers along [`Self::axis`]).
    pub fn step(&mut self, mass: f32, gravity: f32, motors: &[MotorAxis], h: f32) {
        if !(mass > 0.0 && h > 0.0) {
            return;
        }
        self.speed -= gravity * self.axis.y * h;
        for motor in motors.iter().filter(|m| m.force > 0.0) {
            let target = match motor.position {
                // A target position with no speed to go there does nothing.
                Some(_) if motor.velocity <= 0.0 => continue,
                Some(at) => {
                    ((at - self.offset) * POSITION_GAIN / h).clamp(-motor.velocity, motor.velocity)
                }
                None => motor.velocity,
            };
            let most = motor.force * h / mass;
            self.speed += (target - self.speed).clamp(-most, most);
        }
        self.offset += self.speed * h;
        if self.offset <= self.min {
            (self.offset, self.speed) = (self.min, self.speed.max(0.0));
        } else if self.offset >= self.max {
            (self.offset, self.speed) = (self.max, self.speed.min(0.0));
        }
    }

    /// A motor's `axes` (turned with the motor by `rotation`) as they act along this slider: the
    /// motor's axis nearest to its line.
    #[must_use]
    pub fn drive(&self, rotation: Quat, axes: &[MotorAxis; 3]) -> MotorAxis {
        let along = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| (rotation * axis).dot(self.axis));
        let i = (0..3)
            .max_by(|&a, &b| along[a].abs().total_cmp(&along[b].abs()))
            .unwrap_or(1);
        let sign = if along[i] < 0.0 { -1.0 } else { 1.0 };
        let motor = axes[i];
        MotorAxis {
            force: motor.force,
            position: motor.position.map(|p| p * sign),
            velocity: if motor.position.is_some() {
                motor.velocity
            } else {
                motor.velocity * sign
            },
        }
    }
}

/// How fully a throw is wound up after the fire key was held `seconds`: 0 to 1.
#[must_use]
pub fn throw_ratio(seconds: f32) -> f32 {
    ((seconds - 0.05) / 0.5).clamp(0.0, 1.0)
}

/// How fast a thing of `mass` kilograms leaves a throw wound up to `ratio`, metres per second:
/// 1 to 30, with the impulse of a thing of more than 10 kg capped at 300.
#[must_use]
pub fn throw_speed(mass: f32, ratio: f32) -> f32 {
    let mass = mass.max(1e-3);
    ((1.0 + 29.0 * ratio) * mass).min(300.0) / mass
}

/// The fastest a carried thing of `mass` kilograms follows the view, metres per second.
#[must_use]
pub fn carry_speed(mass: f32) -> f32 {
    20.0 - 15.0 * (mass / CARRY_MASS_LIMIT).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAVITY: f32 = 30.0;

    fn held() -> [MotorAxis; 1] {
        [MotorAxis {
            force: 5500.0,
            velocity: 10.0,
            position: Some(0.0),
        }]
    }

    fn run(plate: &mut Slider, mass: f32, seconds: f32) {
        for _ in 0..(seconds / SLIDER_STEP) as u32 {
            plate.step(mass, GRAVITY, &held(), SLIDER_STEP);
        }
    }

    #[test]
    fn the_jungle_plate_stays_up_alone_and_sinks_under_the_player_or_three_stones() {
        let mut plate = Slider::new(Vec3::Y, -0.3, 0.0);
        run(&mut plate, 100.0, 2.0);
        assert!(plate.offset > -0.005, "alone: {}", plate.offset);
        run(&mut plate, 100.0 + 2.0 * 33.3, 2.0);
        assert!(plate.offset > -0.005, "two stones: {}", plate.offset);
        run(&mut plate, 100.0 + 3.0 * 33.3, 2.0);
        assert!(plate.offset < -0.29, "three stones: {}", plate.offset);
        run(&mut plate, 100.0, 1.0);
        assert!(plate.offset > -0.005, "taken off: {}", plate.offset);
        run(&mut plate, 100.0 + PLAYER_MASS, 1.0);
        assert!(plate.offset < -0.29, "the player: {}", plate.offset);
    }

    #[test]
    fn a_motor_turned_with_its_plate_still_drives_it_up_and_down() {
        let plate = Slider::new(Vec3::Y, -0.3, 0.0);
        let mut axes = [MotorAxis::default(); 3];
        axes[1].force = 5.0;
        axes[1].velocity = 2.0;
        let yaw = Quat::from_rotation_y(2.9);
        assert_eq!(plate.drive(yaw, &axes), axes[1]);
        let down = Slider::new(Vec3::NEG_Y, -0.3, 0.0);
        assert_eq!(down.drive(yaw, &axes).velocity, -2.0);
    }

    #[test]
    fn a_throw_is_wound_up_in_half_a_second_and_a_heavy_thing_goes_slower() {
        assert_eq!(throw_ratio(0.05), 0.0);
        assert!((throw_ratio(0.3) - 0.5).abs() < 1e-6);
        assert_eq!(throw_ratio(0.6), 1.0);
        assert!((throw_speed(4.0, 0.5) - 15.5).abs() < 1e-4);
        assert!((throw_speed(50.0, 0.5) - 6.0).abs() < 1e-4);
        assert_eq!(carry_speed(25.0), 16.25);
    }
}
