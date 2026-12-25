//! How a flying character moves (roadmap T09-199): in three dimensions, at the height its
//! behaviour wants over its foe.
//!
//! **What the original does** (`docs/re/behavior-mover-steering.md` 1.3 and 1.4). A mover of a character that moves in a 3-D area (a
//! flier or a swimmer) passes its goal point through `AdjustGPAltitude`: when the behaviour has an
//! altitude graph (`cb_pgrAltitudeMin`, averaged with `cb_pgrAltitudeMax` when there is one) and
//! the way to the point is not straight up or down (the horizontal part of the unit vector to it
//! is longer than 0.1), the point becomes one move-period step of travel along that way, at the
//! graph's height (over the 3-D distance to the foe) above the foe. The period is the brain's own
//! (T09-870; 0.1 s beside the foe, 0.25 s at 20 m, 2 s from 100 m on): a flier far from its foe goes
//! up or down on its way to him, and one that starts over a deck or a roof gets off it. Straight over or under the
//! point it is left as it is: a flier over its foe comes down at him. Without a graph the point
//! is the mover's own: `CMCTowardsFoe` flies at the foe in three dimensions. The body then flies
//! towards that point at its nominal speed, and the physics keeps it out of the player's body and
//! the level.
//!
//! **Here** the mover's horizontal step (crate `ai`) gives the way; [`step`] turns it into a
//! flight towards the original's goal point. The caller then keeps the body out of the players
//! ([`crate::hull::Crowd::keep_flier_out`]): before this a flier kept the height it was placed at
//! and walked the horizontal plane, so a mover that runs at the foe ended straight over his head
//! or, placed low, inside him.
//!
//! **Acceleration** (T09-208): the flight builds up and gives up its speed at the acceleration and
//! deceleration of the puppet's air record, as a flying boss does ([`aim`] says where to and
//! whether through it; the body is flown by `entities::air`). The standing breakable things stop
//! every flier, not the boss alone.
//!
//! **An aircraft** (T09-100, `SAircraftPuppetParams`; the original's aircraft step and the
//! puppet's tempo calculation, read in the decompiled game code) has a motor along its level
//! front, one along the world's up and one along its right, each with its own top speed,
//! acceleration and deceleration ([`Motors`]). While its goal is ahead and it does not fly
//! backwards, the speeds of the three are shared out so that it goes straight at the goal as fast
//! as the slowest of them lets it, and one that cannot strafe (`MA_CANSTRAFEH`) counts what lies
//! to its side as ahead: it flies along its nose and comes round by turning. That is what makes a
//! fighter, whose right motor gives 1 m/s, fly like a plane. With the goal behind, each motor
//! takes its own part of the way. One that may not fly on (it turns to its way, or its action
//! stands) brakes; it does not stop dead.
//!
//! **A goal it cannot turn to** (`ma_bUseSteeringRadius`; `docs/re/puppet-legged-movement.md`
//! 7.1): an aircraft that cannot strafe and whose file says so ([`in_steering_circle`]) stops
//! asking anything of its level motors for [`SLOW_FOR`] seconds, so it loses speed while it turns
//! instead of circling the point. In the data these are the dropship and the bomber; no walker
//! uses a steering radius. While it turns at its limit it measures the radius anew
//! ([`SteerRadius`], `ma_bAdjustSteeringRadius`). **Stand-ins:** its turn rate is our heading's,
//! which has no angular acceleration, and the original's other two answers
//! (drive away, back up), which no shipped non-strafer asks for, are not done.
//!
//! **Stand-ins, labelled:** the motors are arithmetic on the velocity, not the original's joint,
//! and the heading takes its turn rate at once (the files' angular accelerations reach it in
//! 0.02 to 0.24 s; an aircraft's falls near the end of the turn, T09-858); the level's solid geometry does not stop a legged flier (an aircraft it does,
//! T09-740); fliers pass through each other and the walking characters; a flier that comes down on
//! a player slides off his head instead of the original's physics pushing it. Flying bosses are
//! PR #1213's (T09-020b), which moves them with the same altitude rule plus acceleration.
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::Vec3;

use crate::ride_flight::{Axis, Flight as RideFlight, front_of, right_of};

/// The move period of the air-attack movers, seconds (`behavior-mover-steering.md` 8), and of a
/// flier without a behaviour of its own: its goal point is this much travel away. Every other one
/// has the brain's ([`crate::navigation::move_period_of`]).
pub const MOVE_PERIOD: f32 = 0.1;

/// The horizontal part of the unit vector to the goal under which the point is straight over or
/// under the flier and is not moved (`AdjustGPAltitude`).
const STEEP: f32 = 0.1;

/// The height over its foe a behaviour wants at `distance` (3-D, metres): the minimum graph, or
/// half way between it and the maximum graph when there is one. `None` without a minimum graph
/// or for one that cannot be evaluated.
#[must_use]
pub fn wanted_height(
    min: Option<&ss2_format_cb::Graph>,
    max: Option<&ss2_format_cb::Graph>,
    distance: f32,
) -> Option<f32> {
    let low = graph_value(min?, distance)?;
    Some(
        max.and_then(|g| graph_value(g, distance))
            .map_or(low, |high| (high + low) * 0.5),
    )
}

/// A graph's value at `x`. **Stand-in:** a step graph (`CStepUpGraph`, `CStepDownGraph`: the
/// harpy's altitude graphs) is read as the line through its control points, which its steps
/// follow; how many steps it has was not read.
fn graph_value(graph: &ss2_format_cb::Graph, x: f32) -> Option<f32> {
    match graph {
        ss2_format_cb::Graph::Other {
            class,
            scale,
            points,
        } if (class == "CStepUpGraph" || class == "CStepDownGraph") && !points.is_empty() => {
            ss2_format_cb::Graph::Linear {
                x_scale: 1.0,
                y_scale: *scale,
                points: points.clone(),
            }
            .value(x)
        }
        other => other.value(x),
    }
}

/// What one tick of flight is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    /// Where the flier is.
    pub from: Vec3,
    /// The mover's step this tick in the horizontal plane (its direction is the way to go; zero
    /// when the mover stands).
    pub step: Vec3,
    /// A marker or route point the flier is sent to: flown at straight, in three dimensions.
    pub marker: Option<Vec3>,
    /// The foe's point the mover steers by, `None` without a foe.
    pub foe: Option<Vec3>,
    /// The mover runs at the foe (`CMCTowardsFoe`): without an altitude its goal is the foe's
    /// point itself.
    pub towards_foe: bool,
    /// The height the behaviour wants to fly at (the foe's floor plus [`wanted_height`]), `None`
    /// when it has no altitude graph.
    pub altitude: Option<f32>,
    /// The nominal speed, metres per second.
    pub speed: f32,
    /// The mover's period, seconds: the goal point is this much travel away.
    pub period: f32,
    /// The tick, seconds.
    pub dt: f32,
}

/// The goal point of the original's mover for this tick (module docs), `None` when the mover has
/// nothing to change the height for.
fn target(flight: &Flight) -> Option<Vec3> {
    let Flight {
        from,
        step,
        marker,
        foe,
        towards_foe,
        altitude,
        speed,
        period,
        ..
    } = *flight;
    let way = Vec3::new(step.x, 0.0, step.z).try_normalize();
    match (marker, foe) {
        (Some(marker), _) => Some(marker),
        (None, Some(foe)) => {
            let to_foe = foe - from;
            let distance = to_foe.length();
            let flat = Vec3::new(to_foe.x, 0.0, to_foe.z).length();
            // Straight over or under the foe the running mover's point is left alone: the foe.
            let steep = distance > 1e-4 && flat <= STEEP * distance;
            match (way, altitude) {
                _ if towards_foe && steep => Some(foe),
                (Some(_), None) if towards_foe => Some(foe),
                (Some(way), Some(altitude)) => {
                    // One move period along the way (the horizontal part of the unit vector to
                    // the foe long, for a mover that runs at him), at the wanted height.
                    let along = if towards_foe && distance > 1e-4 {
                        flat / distance
                    } else {
                        1.0
                    };
                    let reach = speed * period * along;
                    Some(Vec3::new(
                        from.x + way.x * reach,
                        altitude,
                        from.z + way.z * reach,
                    ))
                }
                _ => None,
            }
        }
        (None, None) => None,
    }
}

/// Where the flier is after the tick ([`Flight`]): towards the goal point of the original, by at
/// most its speed times the tick.
#[must_use]
pub fn step(flight: &Flight) -> Vec3 {
    let Flight {
        from,
        step,
        speed,
        dt,
        ..
    } = *flight;
    let travel = (speed * dt).max(0.0);
    let Some(goal) = target(flight) else {
        // Nothing to change the height for: the mover's own step at the flier's height.
        return Vec3::new(from.x + step.x, from.y, from.z + step.z);
    };
    let to_goal = goal - from;
    let distance = to_goal.length();
    if distance <= travel || distance <= 1e-6 {
        goal
    } else {
        from + to_goal * (travel / distance)
    }
}

/// What the body flies at this tick, for a flier that accelerates ([`aim`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    /// The point to fly to.
    pub point: Vec3,
    /// The flier goes on through it at its speed (the goal is always one move period ahead, or the
    /// foe itself) instead of slowing to stop there (a marker).
    pub pass: bool,
    /// The speed it wants, metres per second.
    pub speed: f32,
}

/// The same goal as [`step`], for a flier that has an acceleration and a deceleration of its own
/// (T09-208): the point, whether it flies through it, and the speed it wants on the way. A
/// mover that only takes a step at the flier's own height wants that step's speed; one that
/// stands wants to stop.
#[must_use]
pub fn aim(flight: &Flight) -> Aim {
    let Flight {
        from,
        step,
        speed,
        dt,
        marker,
        ..
    } = *flight;
    match target(flight) {
        Some(point) => Aim {
            point,
            pass: marker.is_none(),
            speed,
        },
        None => {
            let own = Vec3::new(step.x, 0.0, step.z);
            let wanted = if dt > 0.0 { own.length() / dt } else { 0.0 };
            Aim {
                point: from + own,
                pass: wanted > 1e-3,
                speed: wanted,
            }
        }
    }
}

/// The three motors of an aircraft (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Motors {
    front: Axis,
    up: Axis,
    right: Axis,
    #[serde(default = "crate::ride_flight::turns_in_place")]
    turns_in_place: bool,
}

impl From<RideFlight> for Motors {
    fn from(flight: RideFlight) -> Self {
        Self {
            front: flight.front,
            up: flight.up,
            right: flight.right,
            turns_in_place: flight.turns_in_place,
        }
    }
}

/// How long an aircraft slows down after its goal was inside a steering circle, seconds.
pub const SLOW_FOR: f32 = 0.8;

/// Whether an aircraft at `from`, heading `yaw`, cannot turn to `goal`: it is inside one of the
/// two circles beside it. Their radius is `radius` and some more (15 percent while it moves
/// forward, half again otherwise), their centres one metre more than that to its left and right.
/// Heights are left out.
#[must_use]
pub fn in_steering_circle(from: Vec3, yaw: f32, goal: Vec3, radius: f32, forward: bool) -> bool {
    let r = radius * if forward { 1.15 } else { 1.5 };
    let side = right_of(yaw) * (1.0 + r);
    let way = Vec3::new(goal.x - from.x, 0.0, goal.z - from.z);
    radius > 0.0 && (way.distance(side) < r || way.distance(-side) < r)
}

/// An aircraft's own measure of its steering radius (`ma_bAdjustSteeringRadius`;
/// `docs/re/puppet-legged-movement.md` 7.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SteerRadius {
    /// What it has measured, metres; 0: nothing yet, the file's radius counts.
    measured: f32,
    /// Seconds it has turned at its limit without a break.
    at_limit: f32,
    /// Seconds since it last took a measure.
    since: f32,
}

impl SteerRadius {
    /// One step of `dt` seconds, and the radius to steer by, the file's first one being `first`.
    /// `turning` is what it flies (metres a second) and turns (radians a second) while the turn it
    /// wants is at its limit, `None` otherwise. After more than 0.2 s of that, at most every 0.1 s,
    /// the radius moves a hundredth of the way to speed over turn rate.
    pub fn step(&mut self, first: f32, turning: Option<(f32, f32)>, dt: f32) -> f32 {
        let radius = if self.measured > 0.0 {
            self.measured
        } else {
            first
        };
        let Some((speed, rate)) = turning else {
            self.at_limit = 0.0;
            return radius;
        };
        self.at_limit += dt;
        self.since += dt;
        if self.at_limit <= 0.2 || self.since <= 0.1 || rate.abs() < 1e-3 {
            return radius;
        }
        self.since = 0.0;
        self.measured = radius + (speed / rate.abs() - radius) * 0.01;
        self.measured
    }
}

/// What an aircraft wants of its motors in one step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    /// Where to; `None` brakes.
    pub to: Option<Aim>,
    /// Its heading (0 faces -Z, positive towards -X).
    pub yaw: f32,
    /// It can strafe (`MA_CANSTRAFEH`).
    pub strafes: bool,
    /// What the accelerations and the decelerations are multiplied by.
    pub thrust: (f32, f32),
    /// It only slows down on the level ([`in_steering_circle`]).
    pub slowing: bool,
}

impl Motors {
    #[cfg(test)]
    pub(crate) fn of_axes(front: Axis, up: Axis, right: Axis) -> Self {
        Self {
            front,
            up,
            right,
            turns_in_place: true,
        }
    }

    /// Whether the goal of `drive` is one an aircraft of steering radius `radius`, at `from` and
    /// flying at `velocity`, has to slow down for: it cannot strafe, is not braking for the point
    /// anyway, and the point is inside a steering circle.
    #[must_use]
    pub fn cannot_turn_to(&self, velocity: Vec3, from: Vec3, drive: &Drive, radius: f32) -> bool {
        let Some(aim) = drive.to.filter(|aim| aim.speed > 0.0 && !drive.strafes) else {
            return false;
        };
        let brake = (self.front.decel.abs() * drive.thrust.1).max(1e-3);
        let flat = Vec3::new(aim.point.x - from.x, 0.0, aim.point.z - from.z).length();
        let braking = !aim.pass && flat < crate::patrol::braking_distance(velocity.length(), brake);
        let forward = velocity.dot(front_of(drive.yaw)) > 0.0;
        !braking && in_steering_circle(from, drive.yaw, aim.point, radius, forward)
    }

    /// The velocity the motors give together on the unit `way`, at their top speeds.
    fn top_on(&self, way: Vec3, velocity: Vec3, yaw: f32, strafes: bool) -> Vec3 {
        let (front, right) = (front_of(yaw), right_of(yaw));
        let part = Vec3::new(way.dot(right), way.y, way.dot(front));
        let part = if part.z > 0.0 && velocity.dot(front) >= 0.0 {
            let share = |of: f32, top: f32| if top == 0.0 { of } else { of / top.abs() };
            let shares = if strafes {
                Vec3::new(
                    share(part.x, self.right.top),
                    0.0,
                    share(part.z, self.front.top),
                )
            } else {
                Vec3::new(part.x, 0.0, part.z) * share(part.x.hypot(part.z), self.front.top)
            };
            (shares + Vec3::Y * share(part.y, self.up.top)).normalize_or_zero()
        } else {
            part
        };
        // One that cannot strafe never flies backwards after a goal behind it, and one that may
        // not turn on the spot either puts everything into its front motor.
        let part = match (strafes, self.turns_in_place) {
            (true, _) => part,
            (false, true) => Vec3::new(part.x, part.y, part.z.abs()),
            (false, false) => Vec3::new(0.0, part.y, 1.0),
        };
        right * (part.x * self.right.top)
            + Vec3::Y * (part.y * self.up.top)
            + front * (part.z * self.front.top)
    }

    /// Fly `velocity` on by `dt` seconds from `from`: where the aircraft is then. It stops at a
    /// point it does not fly through.
    #[must_use]
    pub fn fly(&self, velocity: &mut Vec3, from: Vec3, drive: &Drive, dt: f32) -> Vec3 {
        let (accelerate, brake) = drive.thrust;
        let goal = drive.to.filter(|aim| aim.speed > 0.0);
        let way = goal.and_then(|aim| (aim.point - from).try_normalize().map(|way| (aim, way)));
        let mut wanted = way.map_or(Vec3::ZERO, |(aim, way)| {
            // Full speed, whatever its mover asks, for one that cannot turn on the spot.
            let share = if drive.strafes || self.turns_in_place {
                aim.speed / self.front.top.abs().max(1e-3)
            } else {
                1.0
            };
            let wanted = self.top_on(way, *velocity, drive.yaw, drive.strafes) * share;
            let braking = 2.0 * self.front.decel.abs() * brake * aim.point.distance(from);
            if aim.pass || braking <= 0.0 {
                wanted
            } else {
                wanted.clamp_length_max(braking.sqrt())
            }
        });
        if drive.slowing {
            wanted = Vec3::Y * wanted.y;
        }
        let motor = |axis: Vec3, of: Axis| {
            let of = Axis {
                accel: of.accel * accelerate,
                decel: of.decel * brake,
                ..of
            };
            axis * of.approach(velocity.dot(axis), wanted.dot(axis), dt)
        };
        *velocity = motor(front_of(drive.yaw), self.front)
            + motor(Vec3::Y, self.up)
            + motor(right_of(drive.yaw), self.right);
        let step = *velocity * dt;
        match way {
            Some((aim, _)) if !aim.pass && step.length() >= aim.point.distance(from) => {
                *velocity = Vec3::ZERO;
                aim.point
            }
            _ => from + step,
        }
    }
}

#[cfg(test)]
#[path = "air_flight_tests.rs"]
mod tests;
