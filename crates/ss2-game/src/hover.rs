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
//!
//! **What the rider asks for** (T09-895): the keys are turned by the way he looks and shared out on the craft's own axes
//! ([`asked`]), so a craft still turning to his look already goes there, and forward and aside together are no more than
//! one of them alone. The front jets brake a ridden craft as hard as they speed it up (`hpp_fFrontAcceleration`); the
//! front deceleration is only that of a craft that steers itself and stops where it was going, which none does here.
//!
//! **The rays carry the craft** (T09-436): a craft with a readable joint is a small rigid body
//! of its own above the walker. Each ray pushes it up with the spring and the damper only while
//! it meets ground within its length (one that meets nothing pushes nothing, so that end falls
//! with gravity, and a craft with no ray on the ground falls altogether); the two pushes at their
//! offsets from the joint raise it and pitch it ([`Suspension::float_on_rays`]), so the tilt is
//! the body's own response, held to the joint's steepest angle, not a smoothed target. The
//! original's damper is `hpp_fDampingCoef` times the spring (it is a time, not a rate), and its
//! solver, which takes a spring and a damper as one soft row per ray, comes to the implicit step
//! used here, so there is no extra damping step to guess. How hard it is to pitch comes from the
//! shapes of its body, all of one density (T09-428; a body without shapes is a solid rod as long
//! as the rays reach).
//!
//! **Bank and turning point** (T09-796): the bank is the ride's, not the suspension's
//! ([`crate::rides::Lean`]); it is steered only while a ray touches ground ([`Suspension::loose`]).
//! The model pitches and banks about its body's centre of mass ([`Joint::shift`]), because the
//! joint pins no point of it. The rays have no sideways offset, so the ground never rolls it.
//!
//! **Stand-ins**: a craft whose model has no readable joint turns about its origin, rests at the walker's own height
//! with the old bump stops and one smoothed ground normal.

use ss2_core::math::{Quat, Vec3};

use crate::hover_joint::Joint;

/// The seconds between two jumps of a rolling ball.
const BALL_JUMP_PERIOD: f32 = 0.5;

/// How a rolling ball jumps (`rbpp_fMinJumpVelocity`, `rbpp_fMaxJumpVelocity`,
/// `rbpp_fMaxValidSlopeForJump`).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BallJump {
    /// The upward speed a standing ball adds, and the one at its top rolling speed, m/s.
    pub jump: (f32, f32),
    /// The cosine of the steepest floor it jumps off.
    pub slope_cos: f32,
}

/// What a hovercraft's parameter file says about its suspension and its jets.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Hover {
    /// The spring, per unit of mass (`hpp_fSpringCoef`), 1/s^2.
    pub spring: f32,
    /// The damping (`hpp_fDampingCoef`), seconds: the original's damper is this times the
    /// spring ([`Hover::damper`]).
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
    /// The damper per unit of mass, 1/s: the damping coefficient times the spring.
    #[must_use]
    pub fn damper(&self) -> f32 {
        (self.damping * self.spring).max(0.0)
    }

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

/// How far the body may be squeezed below, or stretched above, its place, metres (a bump stop
/// for a craft without a readable joint).
const MAX_SQUEEZE: f32 = 0.2;
const MAX_STRETCH: f32 = 0.35;
/// The longest slice the spring is stepped in, seconds.
const SLICE: f32 = 1.0 / 120.0;
/// The longest slice the rays' spring and pitch are stepped in, seconds.
const RAY_SLICE: f32 = 1.0 / 480.0;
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
    /// The model's origin height in the world while the rays carry it (T09-436); `None` until
    /// the first step with a readable joint.
    pub origin_y: Option<f32>,
    /// How far the end of the rays' positive offsets is up (+) from level, radians, and how fast
    /// it changes (T09-436).
    pub pitch: f32,
    pub pitch_speed: f32,
    /// Whether neither ray met ground at the last step: the joint then holds nothing, so the
    /// bank is not steered either (T09-796).
    pub loose: bool,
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
            origin_y: None,
            pitch: 0.0,
            pitch_speed: 0.0,
            loose: false,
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
        let damping = hover.damper();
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

    /// Whether the rays carry the model (a readable joint, T09-436), not the walker's bump stops.
    #[must_use]
    pub fn floats_on_rays(&self) -> bool {
        self.origin_y.is_some()
    }

    /// The model origin's height in the world, for a body standing at height `body_y` with the
    /// model origin `lift` above it.
    #[must_use]
    pub fn origin_height(&self, body_y: f32, lift: f32) -> f32 {
        self.origin_y.unwrap_or(body_y + lift + self.offset)
    }

    /// Let the joint's rays carry the model for `dt` seconds (T09-436). `ground` is the height of
    /// the ground under each ray's start (`None`: it met none), `body_y` the walker's height and
    /// `lift` the model origin's height above it, `gravity` in m/s^2 (either sign).
    ///
    /// A ray whose ground is nearer than its length pushes along the body's up axis with the
    /// spring times its squeeze and the damper times how fast it closes in, never pulling; a ray
    /// that reaches no ground pushes nothing. The pushes act on the joint's height and, at their
    /// offsets from it, on the pitch (with gravity pulling on the whole); the pitch stops at the
    /// joint's steepest tilt. Afterwards [`Self::offset`] and [`Self::speed`] are the model's
    /// height above the walker's body and how fast it rises, which the walker's own motion (a
    /// step up a ledge, a jump's kick given to [`Self::speed`]) does not disturb.
    pub fn float_on_rays(
        &mut self,
        hover: &Hover,
        joint: &Joint,
        ground: [Option<f32>; 2],
        (body_y, lift): (f32, f32),
        gravity: f32,
        dt: f32,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let mut origin = self.origin_height(body_y, lift);
        let reach = joint
            .rays
            .iter()
            .fold(0.5f32, |reach, ray| reach.max(ray.offset.abs()));
        // The body's own, else a solid rod as long as the rays reach.
        let inertia = joint.inertia.unwrap_or(reach * reach / 3.0).max(0.01);
        let g = -gravity.abs();
        let spring = hover.spring.max(0.0);
        let damper = hover.damper().min(0.25 / RAY_SLICE);
        let limit = joint.max_tilt.clamp(0.0, 1.5);
        let mut left = dt;
        let mut loose = true;
        while left > 1e-7 {
            let h = left.min(RAY_SLICE);
            left -= h;
            let (sin, cos) = self.pitch.sin_cos();
            let (mut push, mut torque) = (0.0, 0.0);
            loose = true;
            for (ray, ground) in joint.rays.iter().zip(ground) {
                let Some(ground) = ground else { continue };
                let start = origin + joint.at.y + ray.offset * sin;
                let dist = (start - ground).max(0.0) * cos;
                if dist >= ray.length {
                    continue;
                }
                loose = false;
                let closing = -(self.speed + ray.offset * cos * self.pitch_speed) * cos;
                let force = (spring * (ray.length - dist) + damper * closing).max(0.0);
                push += force * cos;
                torque += force * ray.offset * cos;
            }
            self.speed += h * (g + push);
            self.pitch_speed += h * torque / inertia;
            self.pitch += h * self.pitch_speed;
            origin += h * self.speed;
            if self.pitch.abs() > limit {
                self.pitch = limit.copysign(self.pitch);
                if self.pitch_speed * self.pitch > 0.0 {
                    self.pitch_speed = 0.0;
                }
            }
        }
        // Never below the body's feet, nor above where the rays no longer reach.
        let (low, high) = (body_y - joint.at.y, body_y + self.range.high + lift);
        if origin < low {
            origin = low;
            self.speed = self.speed.max(0.0);
        } else if origin > high {
            origin = high;
            self.speed = self.speed.min(0.0);
        }
        if origin.is_finite() && self.speed.is_finite() && self.pitch.is_finite() {
            self.origin_y = Some(origin);
            self.loose = loose;
            self.offset = origin - body_y - lift;
        } else {
            *self = Self {
                since_jump: self.since_jump,
                range: self.range,
                ..Self::default()
            };
        }
    }

    /// Tilt the drawn model to the pitch of the rays' body, for a craft turned by `yaw` (the
    /// model turned about the vertical axis, as it is drawn).
    pub fn follow_pitch(&mut self, joint: &Joint, yaw: f32) {
        let front = Quat::from_rotation_y(yaw) * joint.front;
        let front = Vec3::new(front.x, 0.0, front.z).normalize_or_zero();
        if self.pitch.abs() < 1e-4 || front == Vec3::ZERO {
            self.normal = Vec3::ZERO;
            return;
        }
        self.normal = (Vec3::Y * self.pitch.cos() - front * self.pitch.sin()).normalize_or_zero();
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

    /// The jump of a rolling ball (T09-849): the upward speed to add, between the least and the
    /// most by `speed_share` (its speed over its top speed, not capped: downhill it may be more
    /// than 1). `None` when it is in the air, jumped too lately, or the floor is too steep.
    pub fn ball_jump(
        &mut self,
        ball: &BallJump,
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
            || ball.jump.1 <= 0.0
            || self.since_jump <= BALL_JUMP_PERIOD
            || normal.y < ball.slope_cos
        {
            return None;
        }
        self.since_jump = 0.0;
        Some(Vec3::Y * (ball.jump.0 + (ball.jump.1 - ball.jump.0) * speed_share.max(0.0)))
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

/// What the movement keys `keys` (z forward, x to the right) ask of a hovercraft along its own front and to its own
/// right, -1 to 1 each: the keys of a player who looks `turn` radians to the left of the craft's heading. Forward and
/// aside together are no longer than one of them alone.
#[must_use]
pub fn asked(turn: f32, keys: Vec3) -> (f32, f32) {
    let long = keys.x.hypot(keys.z).max(1.0);
    let (ahead, aside) = (keys.z / long, keys.x / long);
    let (sin, cos) = turn.sin_cos();
    (ahead * cos + aside * sin, aside * cos - ahead * sin)
}

/// The ground speed of a hovercraft after `dt` seconds of its jets, from its `velocity` (the
/// horizontal part is used), in the frame of the craft's own heading `yaw` (the jets push along
/// the body's axes, which trail the view's: T09-435): `along`
/// and `side` (-1 to 1; side positive to the right) are what is asked of it ([`asked`]), `top` the speeds at full
/// keys (forward, backward, side), `front` how hard the front jets push where it speeds up and where it slows down or
/// turns round (the same for a ridden craft). The side jets slow it down by their deceleration only when nothing is
/// asked of them.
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
    let (accel, decel) = hover.side;
    let aside = if side == 0.0 { decel } else { accel };
    let new_side = approach(have_side, want_side, (aside, aside), dt);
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
