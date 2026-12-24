//! Flown rides (roadmap T09-168): how the player flies an aircraft he sits in, the player's
//! helicopter (`PlayerHelicopter.ep`, the Transformer's arena `6_5_bossarena`) and the air fighter
//! (`AirFighter_Rockets.ep`, `7_1_city_part_i`). Data and arithmetic only;
//! [`crate::play::PlaySession`] drives it.
//!
//! **What the original does** (read in its decompiled game code: the aircraft puppet's step that
//! sets its flight joint, the joint's setters, and the parameter class's constructor and members;
//! `docs/re/vehicles.md` for the numbers). An aircraft (`SAircraftPuppetParams`) is held in the
//! air by a joint with three velocity motors, along its front, its right and the world's up, and
//! three angular ones (heading, pitch, bank). While a player operates it, his move keys go to the
//! axes `app_apcPlayerControls` names (the five `AircraftAction`s; every shipped file says: side
//! keys strafe, forward and back keys fly along the front, up and down keys climb and sink, the
//! look turns the heading, the look up and down does nothing), each wanted speed the key's share of
//! the axis's top speed (`app_fMaxFrontVel`, `app_fMaxRightVel`, `app_fMaxUpVel`). A motor speeds
//! up at the axis's acceleration and brakes at its deceleration (`app_f*Acceleration`,
//! `app_f*Deceleration`, as forces times the body's mass). The heading follows the look at most at
//! `app_fAngVelH` (degrees a second). The front is level (`app_bFrontDirInXZPlane`, set in every
//! file). The aircraft leans as it speeds up: its wanted pitch (`app_bLeanPWhenMovingFB`) is the
//! angle between the level front and the sum of the speeding up along it (plus
//! `app_fAirResistanceForLeaningP` times the speed along it) and the level's gravity turned up,
//! less a right angle, times `app_fMaxLeanP` over 90 degrees; its wanted bank
//! (`app_bLeanBWhenMovingFBRotatingH`) is the same along its right with the bank's numbers, and
//! as the speed along the right is measured on the turned axis, a turn banks it. The angular
//! motors take it there at most at `app_fAngVelP`/`app_fAngVelB`. Above the height a script gave
//! (`macSetMaxAltitude`; none by default) the up key does nothing.
//!
//! **Here** the motors are arithmetic on the velocity ([`Flight::step`]), the angular ones the
//! turret's accelerating turn ([`crate::turret::spin_step`]) at `app_fAngAccel*`; the body is its
//! mechanism's hulls swept through the level ([`fly_through`]), and what it flies into takes the
//! kick of a kicker (T09-247). An aircraft nobody flies stays where it is, as the original's joint
//! holds it at no speed.
//!
//! **Stand-ins, labelled.** A cylinder is swept as the box round it, turned as it is (a cylinder
//! cannot be swept); the hulls
//! are swept without turning (a turn into a wall is only kept from going deeper), and it slides
//! along what it meets without bouncing or taking damage (whether the original hurts it there was
//! not established); the heading's turning speed up is
//! `app_fAngAccelH` as an angular acceleration (the original's motor force over an inertia that
//! was not read); which way the lean pitches and banks is chosen so that the aircraft tilts
//! towards where it speeds up (the original's joint angle sign was not read); the pitch controls
//! (`AircraftAction` 2) and a front that is not level are not done (no shipped file uses them).
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{ParamObject, ParamValue};
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};

/// `AircraftAction` values, as the parameter class's constructor and the step read them.
pub mod action {
    /// Nothing.
    pub const NONE: u32 = 0;
    /// Turn the heading (a move key) or follow the look's heading (the look).
    pub const HEADING: u32 = 1;
    /// Pitch (not done here: no shipped file uses it).
    pub const PITCH: u32 = 2;
    /// Bank (the original reads it and does nothing with it).
    pub const BANK: u32 = 3;
    /// Fly along the front.
    pub const FRONT: u32 = 4;
    /// Strafe.
    pub const RIGHT: u32 = 5;
    /// Climb and sink.
    pub const UP: u32 = 6;
    /// Strafe, as [`RIGHT`].
    pub const RIGHT_TOO: u32 = 7;
}

/// Which axis each of the player's controls drives (`SAircraftPlayerControls`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    /// `apc_aaMoveLR`: the side keys.
    pub move_lr: u32,
    /// `apc_aaMoveFB`: the forward and back keys.
    pub move_fb: u32,
    /// `apc_aaMoveUD`: the up and down keys.
    pub move_ud: u32,
    /// `apc_aaLookLR`: the look left and right.
    pub look_lr: u32,
    /// `apc_aaLookFB`: the look up and down.
    pub look_fb: u32,
}

impl Default for Controls {
    /// The parameter class's own defaults: the side keys turn, the others fly along and up.
    fn default() -> Self {
        Self {
            move_lr: action::HEADING,
            move_fb: action::FRONT,
            move_ud: action::UP,
            look_lr: action::NONE,
            look_fb: action::NONE,
        }
    }
}

/// One linear axis: its top speed, metres per second, and how fast its motor speeds up and brakes,
/// metres per second squared.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Axis {
    /// Top speed.
    pub top: f32,
    /// Speeding up.
    pub accel: f32,
    /// Braking.
    pub decel: f32,
}

impl Axis {
    /// The speed `current` one step of `dt` seconds towards `wanted`: speeding up in the same
    /// direction is the acceleration, anything else (slowing, turning round) the deceleration.
    #[must_use]
    pub fn approach(&self, current: f32, wanted: f32, dt: f32) -> f32 {
        let rate = if wanted * current >= 0.0 && wanted.abs() > current.abs() {
            self.accel
        } else {
            self.decel
        };
        current + (wanted - current).clamp(-rate.abs() * dt, rate.abs() * dt)
    }
}

/// One angular motor: its top speed, radians per second, and its acceleration, radians per second
/// squared.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Spin {
    /// Top speed.
    pub speed: f32,
    /// Speeding up and slowing down.
    pub accel: f32,
}

/// How an aircraft leans as it speeds up along one axis.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LeanRule {
    /// `app_fMaxLeanP`/`app_fMaxLeanB`, degrees: the lean at a right angle of tilt.
    pub max: f32,
    /// `app_fAirResistanceForLeaningP`/`…B`: the speed along the axis counts this many times as
    /// speeding up.
    pub drag: f32,
}

impl LeanRule {
    /// The wanted lean, radians, for speeding up by `accel` along the level unit axis `axis`
    /// under `gravity`: negative when it speeds up forwards (the nose or the right side goes
    /// down).
    #[must_use]
    pub fn wanted(&self, axis: Vec3, accel: f32, gravity: Vec3) -> f32 {
        let felt = (-gravity + axis * accel).normalize_or_zero();
        if felt == Vec3::ZERO || !accel.is_finite() {
            return 0.0;
        }
        let tilt = axis.dot(felt).clamp(-1.0, 1.0).acos() - std::f32::consts::FRAC_PI_2;
        tilt * self.max / 90.0
    }
}

/// How an aircraft flies (`SAircraftPuppetParams`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Flight {
    /// What the player's controls drive.
    pub controls: Controls,
    /// Along the front.
    pub front: Axis,
    /// Up.
    pub up: Axis,
    /// Along the right.
    pub right: Axis,
    /// The heading.
    pub heading: Spin,
    /// The pitch (the lean).
    pub pitch: Spin,
    /// The bank (the lean).
    pub bank: Spin,
    /// `app_bSlowDownWhenTurning`: it may turn on the spot. One that may not, and cannot strafe,
    /// flies on at full speed wherever its goal is (the five mental fighter files).
    #[serde(default = "turns_in_place")]
    pub turns_in_place: bool,
    /// The pitch lean, when the file asks for one.
    pub lean_pitch: Option<LeanRule>,
    /// The bank lean, when the file asks for one.
    pub lean_bank: Option<LeanRule>,
}

/// Where an aircraft the player flies is in its flight.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FlightState {
    /// Its velocity, metres per second.
    pub velocity: Vec3,
    /// Its heading (0 faces -Z, positive towards -X) and how fast it turns.
    pub yaw: f32,
    /// See `yaw`.
    pub yaw_speed: f32,
    /// Its lean forwards (positive: the nose up) and how fast it changes.
    pub pitch: f32,
    /// See `pitch`.
    pub pitch_speed: f32,
    /// Its bank (positive: the right side up) and how fast it changes.
    pub bank: f32,
    /// See `bank`.
    pub bank_speed: f32,
}

impl FlightState {
    /// Its rotation in the world: turned to its heading, then pitched, then banked.
    #[must_use]
    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw)
            * Quat::from_rotation_x(self.pitch)
            * Quat::from_rotation_z(self.bank)
    }
}

/// The level front at heading `yaw`.
#[must_use]
pub fn front_of(yaw: f32) -> Vec3 {
    Vec3::new(-yaw.sin(), 0.0, -yaw.cos())
}

/// The level right at heading `yaw`.
#[must_use]
pub fn right_of(yaw: f32) -> Vec3 {
    Vec3::new(yaw.cos(), 0.0, -yaw.sin())
}

pub(crate) fn turns_in_place() -> bool {
    true
}

fn number(of: &ParamObject, name: &str) -> Option<f32> {
    of.find(name)
        .and_then(ParamValue::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}

fn action_of(of: &ParamObject, name: &str, default: u32) -> u32 {
    match of.find(name) {
        Some(ParamValue::Enum { value, .. }) => *value,
        Some(other) => other
            .as_i64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(default),
        None => default,
    }
}

impl Flight {
    /// The flight of an aircraft's parameter file root; `None` when it is not one (no
    /// `app_fMaxFrontVel`). A member the file lacks takes the parameter class's default.
    #[must_use]
    pub fn read(root: &ParamObject) -> Option<Self> {
        let top_front = number(root, "app_fMaxFrontVel")?;
        let n = |name: &str, default: f32| number(root, name).unwrap_or(default);
        let flag = |name: &str| number(root, name).is_none_or(|v| v != 0.0);
        let deg = |name: &str, default: f32| n(name, default).to_radians();
        let base = Controls::default();
        let controls = root
            .find("app_apcPlayerControls")
            .and_then(ParamValue::as_object)
            .map_or(base, |c| Controls {
                move_lr: action_of(c, "apc_aaMoveLR", base.move_lr),
                move_fb: action_of(c, "apc_aaMoveFB", base.move_fb),
                move_ud: action_of(c, "apc_aaMoveUD", base.move_ud),
                look_lr: action_of(c, "apc_aaLookLR", base.look_lr),
                look_fb: action_of(c, "apc_aaLookFB", base.look_fb),
            });
        let lean = |on: &str, max: &str, drag: &str| {
            let max = n(max, 0.0);
            (flag(on) && max > 0.0).then(|| LeanRule {
                max,
                drag: n(drag, 0.0),
            })
        };
        Some(Self {
            turns_in_place: flag("app_bSlowDownWhenTurning"),
            controls,
            front: Axis {
                top: top_front,
                accel: n("app_fFrontAcceleration", 30.0),
                decel: n("app_fFrontDeceleration", 30.0),
            },
            up: Axis {
                top: n("app_fMaxUpVel", 15.0),
                accel: n("app_fUpAcceleration", 30.0),
                decel: n("app_fUpDeceleration", 30.0),
            },
            right: Axis {
                top: n("app_fMaxRightVel", 15.0),
                accel: n("app_fRightAcceleration", 30.0),
                decel: n("app_fRightDeceleration", 30.0),
            },
            heading: Spin {
                speed: deg("app_fAngVelH", 30.0),
                accel: deg("app_fAngAccelH", 500.0),
            },
            pitch: Spin {
                speed: deg("app_fAngVelP", 30.0),
                accel: deg("app_fAngAccelP", 500.0),
            },
            bank: Spin {
                speed: deg("app_fAngVelB", 30.0),
                accel: deg("app_fAngAccelB", 1000.0),
            },
            lean_pitch: lean(
                "app_bLeanPWhenMovingFB",
                "app_fMaxLeanP",
                "app_fAirResistanceForLeaningP",
            ),
            lean_bank: lean(
                "app_bLeanBWhenMovingFBRotatingH",
                "app_fMaxLeanB",
                "app_fAirResistanceForLeaningB",
            ),
        })
    }

    /// One step of `dt` seconds of `state` with the player's move keys `input` (`x` right, `y` up,
    /// `z` forward, each -1 to 1) and his look's heading `look_yaw`, under `gravity`: the heading
    /// turns, the motors take the velocity towards the wanted one, and the aircraft leans.
    /// Moving it is the caller's ([`fly_through`]).
    pub fn step(
        &self,
        state: &mut FlightState,
        input: Vec3,
        look_yaw: f32,
        gravity: Vec3,
        dt: f32,
    ) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let input = Vec3::new(
            input.x.clamp(-1.0, 1.0),
            input.y.clamp(-1.0, 1.0),
            input.z.clamp(-1.0, 1.0),
        );
        let c = self.controls;
        // The heading: after the look, or turned by the side keys (the other way round while
        // flying backwards, as a car reverses).
        if c.look_lr == action::HEADING {
            let (step, speed) = crate::turret::spin_step(
                state.yaw,
                look_yaw,
                state.yaw_speed,
                self.heading.speed,
                (self.heading.accel, self.heading.accel),
                dt,
            );
            state.yaw += step;
            state.yaw_speed = speed;
        } else {
            let mut wanted = if c.move_lr == action::HEADING {
                -input.x * self.heading.speed
            } else {
                0.0
            };
            if c.move_fb == action::FRONT && input.z < 0.0 {
                wanted = -wanted;
            }
            let rate = self.heading.accel * dt;
            state.yaw_speed += (wanted - state.yaw_speed).clamp(-rate, rate);
            state.yaw += state.yaw_speed * dt;
        }
        state.yaw = state.yaw.rem_euclid(std::f32::consts::TAU);
        let (front, right) = (front_of(state.yaw), right_of(state.yaw));
        let on = |a: u32, axis: u32| if a == axis { 1.0_f32 } else { 0.0 };
        let strafe = on(c.move_lr, action::RIGHT).max(on(c.move_lr, action::RIGHT_TOO));
        let wanted_front = self.front.top * input.z * on(c.move_fb, action::FRONT);
        let wanted_up = self.up.top * input.y * on(c.move_ud, action::UP);
        let wanted_right = self.right.top * input.x * strafe;
        // The old velocity on the turned axes, then each motor.
        let old = state.velocity;
        let (vf, vr, vu) = (old.dot(front), old.dot(right), old.y);
        let nf = self.front.approach(vf, wanted_front, dt);
        let nr = self.right.approach(vr, wanted_right, dt);
        let nu = self.up.approach(vu, wanted_up, dt);
        state.velocity = front * nf + right * nr + Vec3::Y * nu;
        // The lean: the speeding up along each level axis, measured on the turned axes.
        let lean = |rule: Option<LeanRule>, axis: Vec3, now: f32, before: f32| {
            rule.map_or(0.0, |r| {
                r.wanted(axis, now * r.drag + (now - before) / dt, gravity)
            })
        };
        let wanted_pitch = lean(self.lean_pitch, front, nf, vf);
        let wanted_bank = lean(self.lean_bank, right, nr, vr);
        let (step, speed) = crate::turret::spin_step(
            state.pitch,
            wanted_pitch,
            state.pitch_speed,
            self.pitch.speed,
            (self.pitch.accel, self.pitch.accel),
            dt,
        );
        state.pitch += step;
        state.pitch_speed = speed;
        let (step, speed) = crate::turret::spin_step(
            state.bank,
            wanted_bank,
            state.bank_speed,
            self.bank.speed,
            (self.bank.accel, self.bank.accel),
            dt,
        );
        state.bank += step;
        state.bank_speed = speed;
    }
}

/// How far short of what it meets a flying body stops, metres.
const SKIN: f32 = 0.05;

/// The radius of a ball well inside `shape`, one [`fly_through`] can sweep.
fn core_radius(shape: &Shape) -> f32 {
    match *shape {
        // (The box round a turned one is wider than it is.)
        Shape::TurnedBox { half_extents, .. } => half_extents.min_element() * 0.5,
        Shape::TurnedCapsule { radius, .. } => radius * 0.5,
        _ => shape.bounds_at(Vec3::ZERO).half_extents().min_element() * 0.5,
    }
}

/// Move a body made of `parts` (each a shape and where its middle is from `origin`) by `velocity`
/// for `dt` seconds through what `filter` lets `physics` see, sliding along what any part meets:
/// the part of the move and of the velocity into a surface is taken away. Returns the new origin.
/// A part that starts inside something may still leave it, never go deeper. A cylinder cannot be
/// swept: it is swept as its turned box (**stand-in**). One sweep a part and slide.
pub fn fly_through<S: SpatialQuery>(
    physics: &S,
    origin: Vec3,
    parts: &[(Vec3, Shape)],
    velocity: &mut Vec3,
    dt: f32,
    filter: &QueryFilter,
) -> Vec3 {
    if !(origin.is_finite() && velocity.is_finite() && dt.is_finite() && dt > 0.0) {
        return origin;
    }
    let parts: Vec<(Vec3, Shape)> = parts
        .iter()
        .map(|&(offset, shape)| match shape {
            Shape::Cylinder {
                half_height,
                radius,
                rotation,
            } => (
                offset,
                Shape::TurnedBox {
                    half_extents: Vec3::new(radius, half_height, radius),
                    rotation,
                },
            ),
            _ => (offset, shape),
        })
        .collect();
    let mut at = origin;
    let mut left = *velocity * dt;
    for _ in 0..6 {
        let length = left.length();
        if length < 1e-6 {
            break;
        }
        // The first thing any part meets; what a part is already in only forbids going deeper.
        let mut first: Option<(f32, Vec3)> = None;
        let mut turned = false;
        for &(offset, shape) in &parts {
            let Ok(Some(hit)) = physics.shapecast(&shape, at + offset, left, filter) else {
                continue;
            };
            if hit.started_overlapping {
                let into = left.dot(hit.normal);
                if into < -1e-6 {
                    left -= hit.normal * into;
                    *velocity -= hit.normal * velocity.dot(hit.normal).min(0.0);
                    turned = true;
                    break;
                }
                // The cast says nothing beyond what the part is in: what else lies ahead is
                // found with a ball inside the part (**stand-in**).
                let core = Shape::Sphere {
                    radius: core_radius(&shape),
                };
                if let Ok(Some(hit)) = physics.shapecast(&core, at + offset, left, filter)
                    && !hit.started_overlapping
                    && first.is_none_or(|(d, _)| hit.distance < d)
                {
                    first = Some((hit.distance, hit.normal));
                }
            } else if first.is_none_or(|(d, _)| hit.distance < d) {
                first = Some((hit.distance, hit.normal));
            }
        }
        if turned {
            continue;
        }
        let Some((distance, normal)) = first else {
            at += left;
            break;
        };
        let direction = left / length;
        let travel = (distance - SKIN).clamp(0.0, length);
        at += direction * travel;
        left = direction * (length - travel);
        left -= normal * left.dot(normal).min(0.0);
        *velocity -= normal * velocity.dot(normal).min(0.0);
    }
    at
}

#[cfg(test)]
#[path = "ride_flight_tests.rs"]
mod tests;
