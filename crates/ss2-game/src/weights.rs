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
//! **Stand-ins, labelled.** Here one axis only, on a slider. The one angular case of the retail
//! levels, the pitch of a hinge platform, is in [`crate::hanging`] and the motor handling of the
//! gameplay world. A motor on a free body does nothing, and so does the heading axis: no shipped
//! level has either (measured, T09-293). What stands or lies on the plate adds its mass to it;
//! there is no impact of a landing.
//!
//! Sim-safe: plain arithmetic.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

/// The mass of the player's mechanism, kilograms (`Player.mch`, template `Default`).
pub const PLAYER_MASS: f32 = 100.0;
/// The part of the distance to a motor's target position it closes in one step
/// (`phy_fLimitSp`).
const POSITION_GAIN: f32 = 0.2;
/// A body this near to the limit it went past is on it, metres.
const LIMIT_REACHED: f32 = 1.0e-3;
/// The step a slider is moved by, seconds.
pub const SLIDER_STEP: f32 = 1.0 / 60.0;

/// What a script has set on one axis of a motor.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MotorAxis {
    /// The most force the motor pushes with, newtons; 0 or less: the axis is no motor.
    pub force: f32,
    /// The speed it drives at; with [`Self::position`] set, the fastest it goes there.
    pub velocity: f32,
    /// Where it holds, if anywhere, metres from where the joint was made.
    pub position: Option<f32>,
}

/// A slider body as it is now: how far along its line, and how fast.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
        let from = self.offset;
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
        // T09-867: the joint's limit acts only on a body that is past it, so one that arrives goes
        // past by up to a step of its speed and is then led back by [`POSITION_GAIN`] of the rest
        // each step (`docs/re/bouncer-motor-joint-rules.md` 4.2): the last centimetres by which
        // the black piano keys of `2_5` reach their detectors. One that lies on it stays there.
        for (limit, out) in [(self.min, -1.0), (self.max, 1.0)] {
            let (was, past) = ((from - limit) * out, (self.offset - limit) * out);
            if past < 0.0 {
                continue;
            }
            if was >= 0.0 {
                let left = past.min(was * (1.0 - POSITION_GAIN));
                self.offset = limit + out * if left < LIMIT_REACHED { 0.0 } else { left };
            }
            if self.speed * out > 0.0 {
                self.speed = 0.0;
            }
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

/// What a puppet may carry and how hard it throws (`pp_omObjectManipulation`, the data's
/// `CThrowingParams`; `docs/re/puppet-carry-rides.md` section 1.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectManipulation {
    /// The mass at which the grip is at its slowest, kilograms.
    pub max_carrying_mass: f32,
    /// The slowest a carried thing follows the view (a thing of the limit's mass), m/s.
    pub min_grab_velocity: f32,
    /// The fastest it follows the view (a thing of no mass), m/s.
    pub max_grab_velocity: f32,
    /// The mass up to which a throw gives the full speed; heavier things get the same impulse.
    pub max_throw_velocity_mass: f32,
    /// The speed of a throw that was not wound up, m/s.
    pub min_throw_velocity: f32,
    /// The speed of a fully wound-up throw of a thing up to [`Self::max_throw_velocity_mass`], m/s.
    pub max_throw_velocity: f32,
}

impl ObjectManipulation {
    /// The single player's (`playerpuppet.ep`, the normal set; the proteins set only lifts the
    /// two mass limits to 1000 and the grip's slowest speed to 5). **Not** the defaults of the
    /// engine's class (100 kg, 10 kg, 5 to 20 m/s, 30 m/s) that every other puppet has: the
    /// player's limits are 201 kg for both and 50 m/s, so a stone or the big banana of `1_2`
    /// (187 kg) is thrown at the full speed. [`Self::load`] reads them back from the data.
    pub const PLAYER: Self = Self {
        max_carrying_mass: 201.0,
        min_grab_velocity: 10.0,
        max_grab_velocity: 20.0,
        max_throw_velocity_mass: 201.0,
        min_throw_velocity: 1.0,
        max_throw_velocity: 50.0,
    };

    /// The player's set while the proteins power-up runs (serious strength, T09-817): both mass
    /// limits are 1000 kg and the grip's slowest speed 5 m/s. The original copies it over the
    /// shared normal set and never puts that back (its bug); here it lasts as long as the power-up.
    pub const PROTEINS: Self = Self {
        max_carrying_mass: 1000.0,
        min_grab_velocity: 5.0,
        max_throw_velocity_mass: 1000.0,
        ..Self::PLAYER
    };

    /// The normal set of the puppet file `path` (the first `CThrowingParams` it holds).
    ///
    /// # Errors
    /// The file cannot be read or holds no such record.
    pub fn load(vfs: &dyn Vfs, path: &str) -> Result<Self, String> {
        let file = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
        let bytes = vfs.read(&file).map_err(|e| format!("{path}: {e}"))?;
        let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
        Self::find(&params.root).ok_or_else(|| format!("{path}: no object manipulation"))
    }

    fn find(object: &ParamObject) -> Option<Self> {
        if object.class == "CThrowingParams" {
            let at = |pos| {
                object
                    .members
                    .iter()
                    .filter(|m| m.owner == "CThrowingParams")
                    .nth(pos)
                    .and_then(|m| m.value.as_f64())
                    .map(|v| v as f32)
            };
            return Some(Self {
                max_carrying_mass: at(0)?,
                min_grab_velocity: at(1)?,
                max_grab_velocity: at(2)?,
                max_throw_velocity_mass: at(3)?,
                min_throw_velocity: at(4)?,
                max_throw_velocity: at(5)?,
            });
        }
        object.members.iter().find_map(|m| match &m.value {
            ParamValue::Object(o) => Self::find(o),
            ParamValue::List(items) => items.iter().find_map(|i| match i {
                ParamValue::Object(o) => Self::find(o),
                _ => None,
            }),
            _ => None,
        })
    }

    /// The fastest a carried thing of `mass` kilograms follows the view, metres per second.
    #[must_use]
    pub fn carry_speed(&self, mass: f32) -> f32 {
        let r = (mass / self.max_carrying_mass).clamp(0.0, 1.0);
        self.max_grab_velocity + (self.min_grab_velocity - self.max_grab_velocity) * r
    }

    /// How fast a thing of `mass` kilograms leaves a throw wound up to `ratio`, metres per
    /// second: the impulse is the speed times the mass, up to `max_throw_velocity_mass` times
    /// `max_throw_velocity`, and the thing gets the impulse over its mass.
    #[must_use]
    pub fn throw_speed(&self, mass: f32, ratio: f32) -> f32 {
        let mass = mass.max(1e-3);
        let wanted = self.min_throw_velocity
            + (self.max_throw_velocity - self.min_throw_velocity) * ratio.clamp(0.0, 1.0);
        (wanted * mass).min(self.max_throw_velocity_mass * self.max_throw_velocity) / mass
    }
}

/// How fast a thing of `mass` kilograms leaves the player's throw wound up to `ratio`, metres per
/// second ([`ObjectManipulation::PLAYER`]): 1 to 50 for anything up to 201 kg.
#[must_use]
pub fn throw_speed(mass: f32, ratio: f32) -> f32 {
    ObjectManipulation::PLAYER.throw_speed(mass, ratio)
}

/// The fastest a carried thing of `mass` kilograms follows the player's view, metres per second.
#[must_use]
pub fn carry_speed(mass: f32) -> f32 {
    ObjectManipulation::PLAYER.carry_speed(mass)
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

    /// T09-867: a plate that sinks fast goes past its limit by less than a step, once, and then
    /// lies on it.
    #[test]
    fn a_plate_arrives_a_little_past_its_limit_and_comes_back_to_it() {
        let mut plate = Slider::new(Vec3::Y, -0.45, 0.0);
        let mut deepest = 0.0_f32;
        for _ in 0..60 {
            plate.step(150.0, GRAVITY, &held(), SLIDER_STEP);
            deepest = deepest.min(plate.offset);
        }
        assert!(
            plate.offset > -0.005,
            "the motor holds it: {}",
            plate.offset
        );
        for _ in 0..60 {
            plate.step(300.0, GRAVITY, &held(), SLIDER_STEP);
            deepest = deepest.min(plate.offset);
        }
        assert!((-0.55..-0.46).contains(&deepest), "went to {deepest}");
        assert_eq!(plate.offset, -0.45);
        plate.step(300.0, GRAVITY, &held(), SLIDER_STEP);
        assert_eq!(plate.offset, -0.45, "and lies there");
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
        // The player's limits (201 kg, 1 to 50 m/s): a light crate, a stone and the banana of
        // `1_2` all leave at the wound-up speed; the engine's class defaults (10 kg, 30 m/s) gave
        // 30, 9 and 1.6 m/s.
        assert!((throw_speed(4.0, 0.5) - 25.5).abs() < 1e-4);
        assert!((throw_speed(4.0, 1.0) - 50.0).abs() < 1e-4);
        assert!((throw_speed(33.3, 1.0) - 50.0).abs() < 1e-4);
        assert!((throw_speed(187.5, 1.0) - 50.0).abs() < 1e-4);
        assert!((throw_speed(187.5, 0.0) - 1.0).abs() < 1e-4);
        // Above the limit the impulse is capped: 201 x 50 over the mass.
        assert!((throw_speed(402.0, 1.0) - 25.0).abs() < 1e-4);
        let class_defaults = ObjectManipulation {
            max_carrying_mass: 100.0,
            min_grab_velocity: 5.0,
            max_grab_velocity: 20.0,
            max_throw_velocity_mass: 10.0,
            min_throw_velocity: 1.0,
            max_throw_velocity: 30.0,
        };
        assert!((class_defaults.throw_speed(33.3, 1.0) - 9.009).abs() < 1e-3);
        assert!((class_defaults.throw_speed(187.5, 1.0) - 1.6).abs() < 1e-4);
        assert_eq!(class_defaults.carry_speed(25.0), 16.25);
        assert!((carry_speed(100.5) - 15.0).abs() < 1e-4);
        assert_eq!(carry_speed(201.0), 10.0);
    }

    #[test]
    fn the_players_manipulation_limits_are_those_of_the_data() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let loaded = ObjectManipulation::load(
            &vfs,
            "content/serioussam2/databases/entityparams/playerpuppet.ep",
        )
        .unwrap();
        assert_eq!(loaded, ObjectManipulation::PLAYER);
    }
}
