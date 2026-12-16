//! How an enemy aircraft leans as it flies (roadmap T09-513): the helicopter pitches its nose
//! down as it speeds up and banks into its turns, as the original's aircraft step does for every
//! aircraft, not only for the ones a player flies ([`crate::ride_flight`]).
//!
//! **What the original does** (`docs/re/vehicles.md`, `ride_flight`'s module docs): the aircraft's
//! wanted pitch (`app_bLeanPWhenMovingFB`) is the angle between the level front and the sum of the
//! speeding up along it (plus `app_fAirResistanceForLeaningP` times the speed along it) and the
//! level's gravity turned up, less a right angle, times `app_fMaxLeanP` over 90 degrees; the wanted
//! bank (`app_bLeanBWhenMovingFBRotatingH`) is the same along its right with the bank's numbers.
//! The angular motors take the aircraft there at most at `app_fAngVelP`/`app_fAngVelB` and at the
//! angular accelerations of the file.
//!
//! **Here** the flight of an enemy aircraft is kinematic (the mover's step at its nominal speed,
//! [`crate::air_flight`]), so the speeding up is the change of the step's velocity from one tick to
//! the next, held to what the file's motors could give (`app_fFrontAcceleration`,
//! `app_fRightAcceleration` and their decelerations): a step that starts at full speed at once does
//! not throw the aircraft on its nose. **Stand-ins:** the speeding up is not the original's joint's;
//! which way the lean pitches and banks is chosen so that the aircraft tilts towards where it
//! speeds up (as in `ride_flight`); the lean is drawn and carried by the hit shapes, nothing else.
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::ParamObject;

use crate::ride_flight::{Axis, Flight, LeanRule, Spin, front_of, right_of};

/// The numbers of an aircraft's lean, read from its parameter file.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AirLean {
    front: Axis,
    right: Axis,
    pitch: Spin,
    bank: Spin,
    rule_pitch: Option<LeanRule>,
    rule_bank: Option<LeanRule>,
}

impl AirLean {
    /// The lean of an aircraft's parameter file root; `None` when it is none (no aircraft, or one
    /// that neither pitches nor banks).
    #[must_use]
    pub fn read(root: &ParamObject) -> Option<Self> {
        let flight = Flight::read(root)?;
        if flight.lean_pitch.is_none() && flight.lean_bank.is_none() {
            return None;
        }
        Some(Self {
            front: flight.front,
            right: flight.right,
            pitch: flight.pitch,
            bank: flight.bank,
            rule_pitch: flight.lean_pitch,
            rule_bank: flight.lean_bank,
        })
    }

    /// One step of `dt` seconds: the aircraft at heading `yaw` flew at `velocity` (metres per
    /// second) under gravity of magnitude `gravity`; its lean in `state` goes on towards the wanted
    /// one.
    pub fn step(&self, state: &mut Lean, velocity: Vec3, yaw: f32, gravity: f32, dt: f32) {
        if !(dt.is_finite() && dt > 0.0 && velocity.is_finite() && yaw.is_finite()) {
            return;
        }
        let (front, right) = (front_of(yaw), right_of(yaw));
        let before = state.last;
        state.last = velocity;
        let down = Vec3::new(0.0, -gravity, 0.0);
        let wanted = |rule: Option<LeanRule>, axis: Vec3, limits: Axis| {
            rule.map_or(0.0, |r| {
                let (now, then) = (velocity.dot(axis), before.dot(axis));
                let change = (now - then) / dt;
                let limit = if now.abs() >= then.abs() {
                    limits.accel
                } else {
                    limits.decel
                }
                .abs();
                r.wanted(axis, now * r.drag + change.clamp(-limit, limit), down)
            })
        };
        let wanted_pitch = wanted(self.rule_pitch, front, self.front);
        let wanted_bank = wanted(self.rule_bank, right, self.right);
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

/// Where an aircraft is in its lean.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Lean {
    /// Its pitch, radians (positive: the nose up), and how fast it changes.
    pub pitch: f32,
    pitch_speed: f32,
    /// Its bank, radians (positive: the right side up), and how fast it changes.
    pub bank: f32,
    bank_speed: f32,
    /// The velocity of the last step.
    last: Vec3,
}

impl Lean {
    /// Whether it is level and settled.
    #[must_use]
    pub fn is_level(&self) -> bool {
        self.pitch.abs() < 1e-4 && self.bank.abs() < 1e-4
    }

    /// Its rotation at heading `yaw`: turned, then pitched, then banked.
    #[must_use]
    pub fn rotation(&self, yaw: f32) -> Quat {
        Quat::from_rotation_y(yaw)
            * Quat::from_rotation_x(self.pitch)
            * Quat::from_rotation_z(self.bank)
    }
}

#[cfg(test)]
#[path = "air_lean_tests.rs"]
mod tests;
