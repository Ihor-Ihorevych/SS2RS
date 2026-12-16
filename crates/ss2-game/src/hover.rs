//! A hovercraft's suspension, jets and jump (roadmap T09-243, follow-up to T09-225).
//!
//! The original's hover fighter and saucer do not stand on the floor as a walker does: a spring
//! joint under the body (`hpp_fSpringCoef`, `hpp_fDampingCoef`, per unit of mass) pushes it off the
//! ground, so it **bobs over bumps and settles after a landing**; its jets accelerate it along its
//! own front axis and its side axis separately (`hpp_fFrontAcceleration`, `hpp_fSideAcceleration`
//! and their decelerations), and the jump kicks it off the ground **along the ground's normal**,
//! at a speed between `hpp_fMinJumpVelocity` and `hpp_fMaxJumpVelocity` by how fast it goes, at
//! most once in `hpp_fMinJumpingPeriod` and only from ground less steep than
//! `hpp_fMaxValidSlopeForJump`. The jets and the jump work only while it touches the ground.
//!
//! Here the walker still carries the ride over the ground (collisions, steps, gravity); the
//! [`Suspension`] is a spring between that body and the model, so the model is drawn a little
//! above or below it while the spring is stretched or squeezed, and tilted to the ground it
//! floats over.
//!
//! **From the model's hover joint** (T09-435, [`crate::hover_joint`]): the spring rests where its
//! two rays are squeezed just enough to carry the craft against gravity, so the model floats at
//! the rays' length less that sag above the joint's own height, and the squeeze and stretch end
//! where a ray is fully squeezed or no longer reaches the ground. The tilt follows the ground
//! under the two rays (pitch along the craft's heading; the original has no ray to the sides),
//! and the jets push along the craft's own heading, which trails the view at the turning speed.
//! **Stand-ins**: the solver's own damping is a fixed step; the tilt follows a smoothed
//! target instead of the rigid body's angular response; a craft whose model has no readable
//! joint rests at the walker's own height with the old bump stops and one smoothed ground normal.

use ss2_core::math::{Quat, Vec3};

use crate::hover_joint::Joint;

/// What a hovercraft's parameter file says about its suspension and its jets.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Hover {
    /// The spring, per unit of mass (`hpp_fSpringCoef`), 1/s^2.
    pub spring: f32,
    /// The damping (`hpp_fDampingCoef`), 1/s.
    pub damping: f32,
    /// The least time between two jumps, seconds (`hpp_fMinJumpingPeriod`).
    pub min_jump_period: f32,
    /// The cosine of the steepest ground it jumps from (`hpp_fMaxValidSlopeForJump`).
    pub jump_slope_cos: f32,
    /// The jump's speed standing still and at full speed (`hpp_fMinJumpVelocity`,
    /// `hpp_fMaxJumpVelocity`), metres per second.
    pub jump: (f32, f32),
    /// The side jets' acceleration and deceleration (`hpp_fSideAcceleration`,
    /// `hpp_fSideDecceleration`), metres per second squared.
    pub side: (f32, f32),
    /// The hover joint of the craft's model (T09-435); `None` when it could not be read.
    pub joint: Option<Joint>,
}

impl Default for Hover {
    fn default() -> Self {
        Self {
            spring: 30.0,
            damping: 0.1,
            min_jump_period: 0.5,
            jump_slope_cos: 70f32.to_radians().cos(),
            jump: (0.0, 0.0),
            side: (30.0, 15.0),
            joint: None,
        }
    }
}

/// Where the spring rests and how far it goes either way: the model's height above (+) the body
/// the walker carries, metres.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Range {
    /// Where the spring balances gravity.
    pub rest: f32,
    /// The lowest the model goes (the rays fully squeezed).
    pub low: f32,
    /// The highest (the rays no longer reach the ground).
    pub high: f32,
}

impl Default for Range {
    /// The bump stops of a craft whose joint could not be read, about the walker's own height.
    fn default() -> Self {
        Self {
            rest: 0.0,
            low: -MAX_SQUEEZE,
            high: MAX_STRETCH,
        }
    }
}

impl Hover {
    /// The range of the spring of a craft whose model origin is `lift` above its body, under
    /// gravity `gravity` (m/s^2, either sign).
    #[must_use]
    pub fn range(&self, lift: f32, gravity: f32) -> Range {
        let Some(joint) = &self.joint else {
            return Range::default();
        };
        let low = -joint.at.y - lift;
        let high = joint.rays[0].length.max(joint.rays[1].length) - joint.at.y - lift;
        let rest = joint.rest_height(self.spring, gravity) - lift;
        Range {
            low,
            rest: rest.clamp(low, high),
            high,
        }
    }
}

/// How the solver of the original damps a spring on top of its own damping coefficient: an
/// implicit step of this many seconds (a stand-in: the step it ran at was not read) adds the
/// spring times the step to the damping.
const SOLVER_STEP: f32 = 0.05;
/// How far the body may be squeezed below, or stretched above, its place, metres (a bump stop
/// for a craft without a readable joint).
const MAX_SQUEEZE: f32 = 0.2;
const MAX_STRETCH: f32 = 0.35;
/// The longest slice the spring is stepped in, seconds.
const SLICE: f32 = 1.0 / 120.0;
/// How fast the drawn tilt follows the ground's normal, seconds (the time it takes to cover
/// about two thirds of the way).
const TILT_TIME: f32 = 0.15;

/// What the body did in one step: where it was and how fast it went up, before and after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyStep {
    /// Height and vertical speed at the start (the speed after a jump's kick).
    pub before: (f32, f32),
    /// Height and vertical speed at the end.
    pub after: (f32, f32),
    /// Whether it stood on the ground at the start and at the end.
    pub grounded: (bool, bool),
}

/// The state of a hovercraft's spring, jump timer and tilt.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Suspension {
    /// How far the model is above (+) its body, metres.
    pub offset: f32,
    /// How fast that offset changes, metres per second.
    pub speed: f32,
    /// Seconds since the last jump.
    pub since_jump: f32,
    /// The ground's normal as last seen under the body (under its two rays, T09-435), and the
    /// smoothed one the model is tilted to; the zero vector is level.
    pub ground: Vec3,
    pub normal: Vec3,
    /// Where the spring rests and its stops.
    pub range: Range,
}

impl Default for Suspension {
    fn default() -> Self {
        Self {
            offset: 0.0,
            speed: 0.0,
            since_jump: 0.0,
            ground: Vec3::ZERO,
            normal: Vec3::ZERO,
            range: Range::default(),
        }
    }
}

impl Suspension {
    /// The state of a craft that has just been mounted: it may jump at once, and rises from
    /// where it stands to where its spring rests (`lift`: the model origin's height above its
    /// body; `gravity`: m/s^2).
    #[must_use]
    pub fn fresh(hover: &Hover, lift: f32, gravity: f32) -> Self {
        Self {
            since_jump: hover.min_jump_period,
            range: hover.range(lift, gravity),
            ..Self::default()
        }
    }

    /// Account for the body's step `body` taking `dt` seconds, and let the spring act. The
    /// body's jolts (a landing, a step up, a ledge) move the model on as it was going and the
    /// spring then pulls it back; a body that flies or rolls smoothly does not move it.
    pub fn settle(&mut self, hover: &Hover, body: &BodyStep, gravity: f32, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let (y0, v0) = body.before;
        let (y1, v1) = body.after;
        if body.grounded.0 || body.grounded.1 {
            let (g0, g1) = if body.grounded.0 {
                (0.0, 0.0)
            } else {
                (gravity * dt, 0.5 * gravity * dt * dt)
            };
            self.offset += y0 + v0 * dt + g1 - y1;
            self.speed += v0 + g0 - v1;
        }
        let damping = hover.damping + hover.spring * SOLVER_STEP;
        let rest = self.range.rest;
        let mut left = dt;
        while left > 1e-6 {
            let h = left.min(SLICE);
            left -= h;
            // Implicit Euler, so a stiff spring cannot blow up.
            let speed = (self.speed - h * hover.spring * (self.offset - rest))
                / (1.0 + h * damping + h * h * hover.spring);
            self.speed = speed;
            self.offset += h * speed;
        }
        if self.offset < self.range.low {
            self.offset = self.range.low;
            self.speed = self.speed.max(0.0);
        } else if self.offset > self.range.high {
            self.offset = self.range.high;
            self.speed = self.speed.min(0.0);
        }
        if !(self.offset.is_finite() && self.speed.is_finite()) {
            self.offset = 0.0;
            self.speed = 0.0;
        }
    }

    /// The jump kick `jump` held asks for at `dt` seconds on: a velocity to add, along the ground's
    /// `normal`, at the speed between the least and the most by `speed_share` (0 to 1 of its top
    /// speed). `None` when it is not on the ground, jumped too lately, or the ground is too steep.
    pub fn jump(
        &mut self,
        hover: &Hover,
        held: bool,
        grounded: bool,
        normal: Vec3,
        speed_share: f32,
        dt: f32,
    ) -> Option<Vec3> {
        self.since_jump += dt.max(0.0);
        let normal = normal.try_normalize().unwrap_or(Vec3::Y);
        if !held
            || !grounded
            || hover.jump.1 <= 0.0
            || self.since_jump < hover.min_jump_period
            || normal.y < hover.jump_slope_cos
        {
            return None;
        }
        self.since_jump = 0.0;
        let share = speed_share.clamp(0.0, 1.0);
        let speed = hover.jump.0 + (hover.jump.1 - hover.jump.0) * share;
        Some(normal * speed)
    }

    /// Follow the ground's normal `self.ground` (the level when the craft is in the air).
    pub fn tilt(&mut self, in_air: bool, dt: f32) {
        let want = if in_air || self.ground == Vec3::ZERO {
            Vec3::Y
        } else {
            self.ground
        };
        let have = if self.normal == Vec3::ZERO {
            Vec3::Y
        } else {
            self.normal
        };
        let share = 1.0 - (-dt.max(0.0) / TILT_TIME).exp();
        let blended = have + (want - have) * share;
        self.normal = blended.try_normalize().unwrap_or(Vec3::Y);
        if (self.normal - Vec3::Y).length_squared() < 1e-8 {
            self.normal = Vec3::ZERO;
        }
    }

    /// The turn that tilts the model to the ground it floats over, to apply after its heading.
    #[must_use]
    pub fn level(&self) -> Quat {
        if self.normal == Vec3::ZERO {
            Quat::IDENTITY
        } else {
            Quat::from_rotation_arc(Vec3::Y, self.normal)
        }
    }

    /// Whether the model is drawn off its body or tilted.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.offset == 0.0 && self.speed == 0.0 && self.normal == Vec3::ZERO
    }
}

/// The ground speed of a hovercraft after `dt` seconds of its jets, from its `velocity` (the
/// horizontal part is used), in the frame of the craft's own heading `yaw` (the jets push along
/// the body's axes, which trail the view's: T09-435): `along`
/// and `side` (-1 to 1; side positive to the right) are the keys, `top` the speeds at full keys
/// (forward, backward, side), `accel` and `decel` the front jets' numbers.
#[must_use]
pub fn jets(
    hover: &Hover,
    velocity: Vec3,
    yaw: f32,
    keys: (f32, f32),
    top: (f32, f32, f32),
    front: (f32, f32),
    dt: f32,
) -> Vec3 {
    let (sin, cos) = yaw.sin_cos();
    let forward = Vec3::new(-sin, 0.0, -cos);
    let right = Vec3::new(cos, 0.0, -sin);
    let have_forward = velocity.dot(forward);
    let have_side = velocity.dot(right);
    let (along, side) = keys;
    let want_forward = if along < 0.0 {
        along * top.1
    } else {
        along * top.0
    };
    let want_side = side * top.2;
    let new_forward = approach(have_forward, want_forward, front, dt);
    let new_side = approach(have_side, want_side, hover.side, dt);
    forward * new_forward + right * new_side + Vec3::new(0.0, velocity.y, 0.0)
}

/// `have` moved towards `want` by the jets: `accel` where it speeds up, `decel` where it slows
/// down or turns round, and not past `want`.
fn approach(have: f32, want: f32, (accel, decel): (f32, f32), dt: f32) -> f32 {
    let speeds_up = want != 0.0 && want * have >= 0.0 && want.abs() >= have.abs();
    let rate = if speeds_up { accel } else { decel } * dt;
    let delta = want - have;
    if delta.abs() <= rate {
        want
    } else {
        have + rate.copysign(delta)
    }
}

#[cfg(test)]
#[path = "hover_tests.rs"]
mod tests;
