//! The body of a flying boss and the healing of a puppet (T09-020b: ZumZum; the behaviour of
//! the original's `CPuppetEntity` healing and kicking read in the decompiled game code, the
//! healing members of `docs/re/bosses.md` and the movers of `docs/re/behavior-mover-steering.md`).
//!
//! * **Healing** (`php_slHealingStart`/`End`/`PerSec`): while recharging is allowed
//!   (`macAllowRecharging`), a puppet under the start health begins to heal
//!   (`HealingStarted`) and heals until it reaches the end health (`HealingStopped`),
//!   invulnerable or not. The two thresholds scale with the difficulty as the health does, and
//!   forbidding it ends the healing under way.
//! * **Flight**: a flying boss moves in three dimensions with the acceleration, deceleration and
//!   speed of its air record. To a marker (its tactic's, or a scripted patrol's) it flies
//!   straight; at its foe the movers keep it at the behaviour's altitude over him
//!   (`cb_pgrAltitudeMin`/`Max`) and a run at him (`CMCTowardsFoe`) flies on through.
//! * **Attacks on a tactic**: a shooting process forces its own mover (ZumZum's spit dives at
//!   the foe) only while the brain's mover is the band's; a boss its level script put on a tactic
//!   (`SetTacticEntity`) keeps flying the tactic's markers and shoots from there
//!   ([`crate::brain::ExecContext::mover_held`]).
//! * **Kicking**: what a flying boss touches takes its kick, the player's character or a static
//!   model, each at most once in its period; the player is thrown off.
//! * **The contact kick of a walking character** (T09-207; the rhino's charge has no blow of its
//!   own, it hurts by running into the player): a kicker (`ka_bIsKicker`) that touches a foe
//!   while moving towards it at no less than its minimum speed ratio (`ka_fMinKickVelocityRatio`,
//!   the share of its nominal speed that is along the way to him) deals damage between its
//!   minimum and maximum (the faster, the more: [`Kick::damage_at`]) and throws him off
//!   ([`Kick::push`]), at most once in its period (`ka_fMinKickPeriod`). Its own side is spared
//!   unless `ka_bKickAllPuppets`; the player's side is the good one.
//! * **Aircraft** (T09-514, the helicopter and the fighters, which are not bosses): the same
//!   contact kick, by the velocity their mover asked of the step (`entities` notes it before the
//!   players' bodies cut it): the helicopter kicks from a tenth of its speed, once a second; the
//!   mental fighter at any speed, at every step.
//!
//! * **An aircraft and the level** (T09-740): the level's static collision stops it and it slides
//!   on along what stopped it, as the original's body does. A kicker that explodes when it cannot
//!   kick (`ka_bExplodeWhenCantKick`: the mental fighters) dies when it runs into a static model
//!   whose record says "Disable destruction", by the rules of any other kick: fast enough towards
//!   it, and not within the period of the last one.
//! * **What is in a flier's way** (T09-870): the feelers and the de-blocking of [`crate::steer`] turn
//!   the level part of its flight as they turn a walk. The original's puppet has them in every
//!   medium; it asks only that something was touched.
//!
//! * **A goal held** (T09-877): a boss whose mover has a move period of its own (the Transformer: five
//!   seconds) flies to where its foe was when the mover was last asked, and on past it
//!   ([`crate::goal_point::HeldGoal`]); it flies on only the way it faces, brakes instead of standing at
//!   once when it stops to shoot, and the level holds it as it holds an aircraft (it would be out of the
//!   arena or in the ground before it is asked again).
//!
//! **Stand-ins**: an aircraft meets the level as a ball about its hull's middle, and one that is
//! in a wall already is held by its middle only; doors, lifts and props do not hold it. A
//! script's flight to a marker goes where it is sent. A flying boss meets no scenery but the
//! standing breakable things; its body rests no lower than on the floor its foe stands on; the
//! throw's speed comes from the impulse by the factor of the melee blows, not from the player's
//! mass; the flying boss keeps its own kick rule (no speed gate, a box test against the
//! breakables) beside the contact kick the other kickers have (what they run into besides the
//! player is `entities_ride_kicks`'s, T09-204).

use ss2_core::math::Vec3;
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};

use super::{GameplayWorld, PuppetRuntime, player_slot_of};
use crate::air_flight::Aim;
use crate::hull::Hull;
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::puppet_body::Kick;
use crate::solid_bodies::PLAYER_MASS;
use crate::steer::{Mode, Probe, Steering, Switches, Walk};
use crate::triggers::GameEvent;

/// The radius the player is kicked at, metres.
const PLAYER_RADIUS: f32 = 0.4;

/// A touch counts when the gap to the player's capsule is no more than this, metres (the puppets
/// are kept at most 0.2 m inside him, [`crate::hull::Crowd`]).
const KICK_REACH: f32 = 0.1;

/// How long a co-op guest watches a puppet before it says how fast it goes, seconds.
const SHOWN_WINDOW: f32 = 0.2;

/// How far a co-op guest saw a puppet go since it last worked out its speed (T06-090).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shown {
    last: Option<Vec3>,
    way: f32,
    time: f32,
    /// It is a rolling ball.
    rolls: bool,
}

/// What a puppet's healing and flight remember.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Vigour {
    healing: bool,
    /// Seconds not yet turned into health.
    heal_clock: f32,
    /// The velocity of its flight, or of a ball's rolling.
    velocity: Vec3,
    /// Seconds until the next kick of a character, and of anything else.
    kick_wait: f32,
    kick_wait_other: f32,
    /// The horizontal velocity a walking puppet asked for in its last step, before the bodies and
    /// the level cut it, and its nominal speed then: the speed it runs into things with.
    charge: Vec3,
    charge_nominal: f32,
    /// A rolling ball's push rule: the damage of a burst that moves it, and the seconds its motor
    /// then rests (T09-297). `None` for anything else.
    #[serde(default)]
    ball_rule: Option<(i32, f32)>,
    /// How fast a rolling ball's surface goes round ([`crate::ball_drive`], T09-795).
    #[serde(default)]
    spin: Vec3,
    /// Seconds its motor still rests after a push.
    #[serde(default)]
    motor_rest: f32,
    /// The speed its mover asked of it in its last step, metres a second (T06-037).
    #[serde(default)]
    wish: f32,
    /// How loud it moves, where something else than its mover says it (T06-090): the keys of who rides it, or on a co-op
    /// guest what is seen of it. Of the moment, so not saved.
    #[serde(skip)]
    heard: Option<f32>,
    /// What a co-op guest sees of its way (T06-090).
    #[serde(skip)]
    shown: Shown,
    /// A rolling ball's own top speed, before the difficulty's and the brain's shares.
    #[serde(default)]
    ball_top: f32,
    /// The horizontal velocity of a walking puppet's own walk in its last step (T09-099, `crate::inertia`).
    #[serde(default)]
    walk: Vec3,
    /// When that step was, seconds.
    #[serde(default)]
    walked_at: f32,
    /// Its velocity is still a launcher's, and it has had nothing to fly to since (T09-250).
    #[serde(default)]
    coasting: bool,
    /// An aircraft's pitch and bank as it flies (T09-513).
    #[serde(default)]
    lean: crate::air_lean::Lean,
    /// Seconds an aircraft still slows down for a goal it cannot turn to (T09-815).
    #[serde(default)]
    slow_left: f32,
    /// The steering radius an aircraft has measured (T09-849).
    #[serde(default)]
    steering: crate::air_flight::SteerRadius,
}

impl Vigour {
    /// The velocity of its flight, or of its rolling.
    pub(super) fn velocity(&self) -> Vec3 {
        self.velocity
    }

    /// The velocity of its walking step in the tick before `now` (T09-099); zero when it did not walk then (it was
    /// knocked out, thrown or carried).
    pub(super) fn walk(&self, now: f32, dt: f32) -> Vec3 {
        if (0.0..=1.5 * dt).contains(&(now - self.walked_at)) {
            self.walk
        } else {
            Vec3::ZERO
        }
    }

    /// Note the velocity of its walking step at `now`.
    pub(super) fn set_walk(&mut self, velocity: Vec3, now: f32) {
        self.walk = velocity;
        self.walked_at = now;
    }

    /// The lean of an aircraft in flight.
    pub(super) fn lean_mut(&mut self) -> &mut crate::air_lean::Lean {
        &mut self.lean
    }

    pub(super) fn set_velocity(&mut self, velocity: Vec3) {
        self.velocity = velocity;
    }

    /// How fast its surface goes round, a rolling ball's.
    pub(super) fn spin(&self) -> Vec3 {
        self.spin
    }

    pub(super) fn set_spin(&mut self, spin: Vec3) {
        self.spin = spin;
    }

    /// Bounce off something whose side `normal` faces the ball (`crate::ball_drive`).
    pub(super) fn rebound(&mut self, normal: Vec3, restitution: f32) {
        self.velocity = crate::ball_drive::bounce(self.velocity, normal, restitution);
    }

    /// It is a rolling ball with this push rule (T09-297).
    pub(super) fn note_ball(&mut self, damage: i32, rest: f32, top: f32) {
        self.ball_rule = Some((damage, rest));
        self.ball_top = top;
    }

    /// Note the speed its mover asked of the puppet in this step (T06-037).
    pub(super) fn note_wish(&mut self, speed: f32) {
        self.wish = speed;
    }

    /// Nothing is asked of it until its mover asks, and nobody rides it (T06-090): the start of its step.
    pub(super) fn ask_nothing(&mut self) {
        self.wish = 0.0;
        self.heard = None;
    }

    /// It moves at `share` of its own speed for the ear, 0 to 1 (T06-090).
    pub(super) fn hear(&mut self, share: f32) {
        self.heard = Some(share);
    }

    /// A co-op guest draws it at `at` now (T06-090).
    pub(super) fn show(&mut self, at: Vec3) {
        if let Some(last) = self.shown.last.replace(at) {
            self.shown.way += at.distance(last);
        }
    }

    /// A co-op guest found that it is a rolling ball.
    pub(super) fn show_rolling(&mut self) {
        self.shown.rolls = true;
    }

    /// The speed a co-op guest saw it go at, once in each [`SHOWN_WINDOW`].
    fn shown_speed(&mut self, dt: f32) -> Option<f32> {
        self.shown.time += dt;
        if self.shown.time < SHOWN_WINDOW {
            return None;
        }
        let speed = self.shown.way / self.shown.time;
        (self.shown.way, self.shown.time) = (0.0, 0.0);
        // Put somewhere else by its host, not gone there.
        Some(if speed > super::MAX_TRACKED_SPEED {
            0.0
        } else {
            speed
        })
    }

    /// The speed its mover asked of it, a flier's own velocity, or a ball's rolling: what the
    /// moving sound is measured by ([`PuppetRuntime::moving_sound_ratio`]).
    pub(super) fn sound_speed(&self, flies: bool) -> f32 {
        if flies || self.is_ball() {
            self.velocity.length()
        } else {
            self.wish
        }
    }

    /// A rolling ball's own top speed (zero for anything else).
    pub(super) fn ball_top(&self) -> f32 {
        self.ball_top
    }

    /// Whether it is a rolling ball.
    pub(super) fn is_ball(&self) -> bool {
        self.ball_rule.is_some()
    }

    /// A hit's `impulse` reaches the ball when the burst it belongs to has added up to the rule's
    /// damage (`accumulated`): the ball, of `mass` kilograms, is set going and its motor rests.
    /// Whether it moved.
    pub(super) fn push(&mut self, impulse: Vec3, accumulated: i32, mass: f32) -> bool {
        let Some((damage, rest)) = self.ball_rule else {
            return false;
        };
        if accumulated < damage {
            return false;
        }
        self.velocity = crate::ball_drive::pushed(self.velocity, impulse, mass);
        self.motor_rest = rest;
        true
    }

    /// Whether the motor rests, `dt` seconds on (T09-297).
    pub(super) fn motor_resting(&mut self, dt: f32) -> bool {
        let resting = self.motor_rest > 0.0;
        self.motor_rest = (self.motor_rest - dt).max(0.0);
        resting
    }

    /// Stand still in the air.
    pub(super) fn stop_flying(&mut self) {
        self.velocity = Vec3::ZERO;
        self.coasting = false;
    }

    /// A spawner's launcher threw the flier at `velocity` (T09-250).
    pub(super) fn launch_flight(&mut self, velocity: Vec3) {
        self.velocity = velocity;
        self.coasting = true;
    }

    /// Where a flier that is not flying anywhere goes to from `at` in `dt` seconds: one thrown by
    /// a launcher goes on and brakes at `deceleration`, any other stops.
    pub(super) fn coast(&mut self, at: Vec3, deceleration: f32, dt: f32) -> Vec3 {
        if !self.coasting || deceleration <= 0.0 {
            self.stop_flying();
            return at;
        }
        self.velocity -= self.velocity.clamp_length_max(deceleration * dt);
        self.coasting = self.velocity != Vec3::ZERO;
        at + self.velocity * dt
    }

    /// The flight from `from` to `to` as far as the level lets it ([`meet_level`]), and the velocity along
    /// what stopped it.
    pub(super) fn meet_level<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        from: Vec3,
        to: Vec3,
        hull: &Hull,
    ) -> Vec3 {
        let (at, wall, _) = meet_level(physics, from, to, hull);
        if let Some(wall) = wall {
            self.slide_flight(wall.normal);
        }
        at
    }

    /// Brake a flier that has stopped flying anywhere from `at`, at `deceleration`: where it is
    /// `dt` seconds later.
    pub(super) fn brake_flight(&mut self, at: Vec3, deceleration: f32, dt: f32) -> Vec3 {
        self.coasting = true;
        self.coast(at, deceleration, dt)
    }

    /// Whether its velocity is still a launcher's (T09-250).
    pub(super) fn is_coasting(&self) -> bool {
        self.coasting
    }

    /// The flier has somewhere to fly to: its movers steer it on from the velocity it has.
    pub(super) fn end_coast(&mut self) {
        self.coasting = false;
    }

    /// Fly on by an aircraft's motors: where it is `dt` seconds later.
    pub(super) fn fly_motors(
        &mut self,
        motors: &crate::air_flight::Motors,
        from: Vec3,
        drive: &crate::air_flight::Drive,
        steer_radius: f32,
        // `ma_fHorAngleForMaxSteering` of one that measures its radius, radians, and how far it
        // turned in this step.
        adjust: Option<(f32, f32)>,
        dt: f32,
    ) -> Vec3 {
        let steer_radius = match adjust.filter(|_| !drive.strafes && dt > 0.0) {
            Some((limit, turned)) => {
                let off = drive.to.map_or(0.0, |aim| {
                    let way = aim.point - from;
                    let wanted = (-way.x).atan2(-way.z) - drive.yaw;
                    wanted.sin().atan2(wanted.cos()).abs()
                });
                let turning = (off >= limit).then(|| (self.velocity.length(), turned / dt));
                self.steering.step(steer_radius, turning, dt)
            }
            None => steer_radius,
        };
        if motors.cannot_turn_to(self.velocity, from, drive, steer_radius) {
            self.slow_left = crate::air_flight::SLOW_FOR;
        } else {
            self.slow_left = (self.slow_left - dt).max(0.0);
        }
        let drive = crate::air_flight::Drive {
            slowing: self.slow_left > 0.0,
            ..*drive
        };
        motors.fly(&mut self.velocity, from, &drive, dt)
    }

    /// Lose the speed along the axes something held the flight on: it asked for `wanted` and got
    /// to `kept`. The rest it keeps, so it slides past what it touched.
    pub(super) fn hold_flight(&mut self, wanted: Vec3, kept: Vec3) {
        let free = wanted.cmpeq(kept);
        self.velocity = Vec3::select(free, self.velocity, Vec3::ZERO);
    }

    /// Lose the speed into a surface of `normal`; what goes along it stays.
    pub(super) fn slide_flight(&mut self, normal: Vec3) {
        self.velocity -= normal * self.velocity.dot(normal).min(0.0);
    }

    /// Note what a step of `dt` seconds by `wanted` asked of a walking puppet, whose nominal
    /// speed is `nominal` ([`Self::charge`]).
    pub(super) fn note_charge(&mut self, wanted: Vec3, dt: f32, nominal: f32) {
        self.charge = Vec3::new(wanted.x, 0.0, wanted.z) / dt;
        self.charge_nominal = nominal;
    }

    /// Whether its period since the last kick of a character is over (T09-238).
    pub(super) fn kick_ready(&self) -> bool {
        self.kick_wait <= 0.0
    }

    /// Whether its period since the last kick of anything else is over.
    pub(super) fn kick_ready_other(&self) -> bool {
        self.kick_wait_other <= 0.0
    }

    /// It kicked a character: the next waits `period` seconds.
    pub(super) fn kicked(&mut self, period: f32) {
        self.kick_wait = period;
    }

    /// It kicked something else: the next of those waits `period` seconds.
    pub(super) fn kicked_other(&mut self, period: f32) {
        self.kick_wait_other = period;
    }

    /// Whether it is healing.
    #[must_use]
    pub fn healing(&self) -> bool {
        self.healing
    }
}

/// The move period, seconds: a mover's goal is this much travel away.
pub(super) const MOVE_PERIOD: f32 = 0.1;

/// The height over its foe a behaviour wants at `distance`: the minimum graph, or half way to the
/// maximum graph when there is one. `None` without a minimum graph.
pub(super) fn wanted_height(
    min: Option<&ss2_format_cb::Graph>,
    max: Option<&ss2_format_cb::Graph>,
    distance: f32,
) -> Option<f32> {
    let low = min?.value(distance)?;
    Some(
        max.and_then(|g| g.value(distance))
            .map_or(low, |high| (high + low) * 0.5),
    )
}

/// The altitude rule of the movers (`behavior-mover-steering.md` section 1.3): the goal is one
/// `step` along the way to `point`, `height` over the foe's feet. Straight over or under `point`
/// it is left as it is.
pub(super) fn adjust_altitude(
    from: Vec3,
    point: Vec3,
    foe_height: f32,
    height: f32,
    step: f32,
) -> Vec3 {
    match (point - from).try_normalize() {
        Some(u) if u.x.hypot(u.z) > 0.1 => Vec3::new(
            from.x + u.x * step,
            foe_height + height,
            from.z + u.z * step,
        ),
        _ => point,
    }
}

/// Keep a flier's body out of the breakable things that stand (`solid`: the corners of their
/// boxes): the move, else what is left of it along the side that stops it, as a body in contact
/// slides on: of the moves without one or more of the axes, the free one that loses least. A box
/// the body is already in does not hold it.
pub(super) fn keep_out(from: Vec3, to: Vec3, hull: &Hull, solid: &[(Vec3, Vec3)]) -> Vec3 {
    let inside = |at: Vec3, (min, max): &(Vec3, Vec3)| {
        at.x + hull.radius > min.x
            && at.x - hull.radius < max.x
            && at.z + hull.radius > min.z
            && at.z - hull.radius < max.z
            && at.y + hull.top > min.y
            && at.y + hull.bottom < max.y
    };
    let free = |at: Vec3| !solid.iter().any(|b| inside(at, b) && !inside(from, b));
    if free(to) {
        return to;
    }
    let mut slides = [
        Vec3::new(to.x, from.y, to.z),
        Vec3::new(from.x, to.y, to.z),
        Vec3::new(to.x, to.y, from.z),
        Vec3::new(from.x, to.y, from.z),
        Vec3::new(to.x, from.y, from.z),
        Vec3::new(from.x, from.y, to.z),
    ];
    slides.sort_by(|a, b| a.distance_squared(to).total_cmp(&b.distance_squared(to)));
    slides.into_iter().find(|&at| free(at)).unwrap_or(from)
}

/// How far off a surface a flier is stopped, metres.
const WALL_SKIN: f32 = 0.02;
/// What is left of a flier's ball when it is in a surface already, metres in radius.
const CORE: f32 = 0.1;

/// What stopped a flier in the static world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Wall {
    /// Its surface's normal, towards the flier.
    pub normal: Vec3,
    /// The triangle.
    pub triangle: Option<u32>,
}

/// No wall but a floor or a ceiling, for the feelers: the vertical part of its normal is more than this.
const LEVEL_NORMAL: f32 = 0.7;
/// A touch no farther ahead than this is beside the flier or behind it, metres.
const AHEAD: f32 = 1e-3;

/// `aim`, the flight that the flier's mover asks for, turned round what is in its way: the level part
/// of it by the feelers and the de-blocking (`steer`), the climb as it is.
pub(super) fn steer_round(
    steer: &mut Steering,
    switches: Switches,
    aim: Aim,
    walk: Walk,
    probe: &mut dyn FnMut(Probe) -> Option<f32>,
) -> Aim {
    let from = walk.at;
    let way = (aim.point - from).normalize_or_zero() * aim.speed;
    let walk = Walk {
        wanted: Vec3::new(way.x, 0.0, way.z) * walk.dt,
        ..walk
    };
    let turned = steer.adjust(switches, &walk, probe);
    if steer.mode() == Mode::Straight {
        return aim;
    }
    // A second ahead: it flies on through that point.
    Aim {
        point: from + turned / walk.dt + Vec3::Y * way.y,
        pass: true,
        speed: aim.speed,
    }
}

/// Move a flier's body (a ball about the middle of `hull`) from `from` to `to` through the static
/// world: where it gets to, sliding along what it meets, the first thing that stopped it, and where it
/// touched the upright one that lies farthest ahead (for its feelers). As in the original, a touch that
/// is not ahead on its way is none. A body that is in something already is held by its middle only
/// (it could never leave otherwise).
///
/// (**Stand-in**, T09-814: the ball, not the craft's hull. Only a sphere sweep passes a back face,
/// and a longer body would be held where the ball passes.)
pub(super) fn meet_level<S: SpatialQuery + ?Sized>(
    physics: &S,
    from: Vec3,
    to: Vec3,
    hull: &Hull,
) -> (Vec3, Option<Wall>, Option<Vec3>) {
    let centre = Vec3::Y * ((hull.bottom + hull.top) * 0.5);
    let radius = hull.radius.min((hull.top - hull.bottom) * 0.5);
    if radius <= 0.0 || !radius.is_finite() {
        return (to, None, None);
    }
    let mut ball = Shape::Sphere { radius };
    let filter = QueryFilter {
        dynamics: false,
        front_only: true,
        ..QueryFilter::default()
    };
    let (mut at, mut rest, mut wall, mut touch) = (from, to - from, None, None);
    let ahead = Vec3::new(rest.x, 0.0, rest.z).normalize_or_zero();
    let mut farthest = AHEAD;
    let mut whole = true;
    // The floor, a wall and a corner, and once more for a body that is in one.
    for _ in 0..4 {
        let length = rest.length();
        if length < 1e-5 {
            break;
        }
        let hit = match physics.shapecast(&ball, at + centre, rest, &filter) {
            Ok(Some(hit)) if !hit.started_overlapping => hit,
            Ok(Some(_)) if whole => {
                whole = false;
                ball = Shape::Sphere {
                    radius: CORE.min(radius),
                };
                continue;
            }
            _ => {
                at += rest;
                break;
            }
        };
        let gone = ((hit.distance - WALL_SKIN) / length).clamp(0.0, 1.0);
        at += rest * gone;
        rest *= 1.0 - gone;
        rest -= hit.normal * rest.dot(hit.normal).min(0.0);
        wall.get_or_insert(Wall {
            normal: hit.normal,
            triangle: hit.triangle,
        });
        let reach = (hit.point - at).dot(ahead);
        if hit.normal.y.abs() < LEVEL_NORMAL && reach > farthest {
            (touch, farthest) = (Some(hit.point), reach);
        }
    }
    (at, wall, touch)
}

/// Where a flier at `from` is after `dt` seconds. Its velocity turns towards the way to `goal`
/// no faster than its `acceleration`, or its `deceleration` while that slows it. With `pass` it
/// wants `speed` all the way and does not stop; without, it slows to arrive at the goal.
pub(super) fn fly(
    vigour: &mut Vigour,
    from: Vec3,
    goal: Vec3,
    pass: bool,
    speed: f32,
    (acceleration, deceleration): (f32, f32),
    dt: f32,
) -> Vec3 {
    let to = goal - from;
    let distance = to.length();
    let speed = speed.max(0.0);
    let arriving = if pass || deceleration <= 0.0 {
        speed
    } else {
        speed.min((2.0 * deceleration * distance).sqrt())
    };
    let wanted = to.try_normalize().map_or(vigour.velocity, |u| u * arriving);
    let change = wanted - vigour.velocity;
    let limit = if change.dot(vigour.velocity) < 0.0 {
        deceleration
    } else {
        acceleration
    };
    vigour.velocity += if limit > 0.0 {
        change.clamp_length_max(limit * dt)
    } else {
        change
    };
    let step = vigour.velocity * dt;
    if !pass && step.length() >= distance {
        vigour.velocity = Vec3::ZERO;
        return goal;
    }
    from + step
}

/// How near a flier's body counts as touching a thing, metres.
const TOUCH_SLACK: f32 = 0.25;

/// The speed a kick throws the player off with: the kick's impulse over his mass, away from the
/// kicker and raised by its launch angle.
pub(super) fn launch(kicker: Vec3, feet: Vec3, kick: &Kick) -> Vec3 {
    let away = Vec3::new(feet.x - kicker.x, 0.0, feet.z - kicker.z)
        .try_normalize()
        .unwrap_or(Vec3::X);
    let (up, along) = kick.launch_pitch.to_radians().sin_cos();
    (away * along + Vec3::Y * up) * kick.impulse / PLAYER_MASS
}

/// A rolling ball sounds at full volume from this fraction of its top speed up.
const BALL_SOUND_FULL: f32 = 0.5;
/// How long its rolling takes to fade out in the air, seconds.
const BALL_SOUND_FADE: f32 = 0.2;
/// The nominal speed of a copy whose files name none, for its moving sound, metres a second.
const SHOWN_SPEED: f32 = 5.0;

/// What fraction of its `nominal` speed a puppet going `speed` moves at, for the volume of its
/// moving sound: nothing at rest, all of it from the nominal speed up (T06-037).
#[must_use]
pub fn moving_ratio(speed: f32, nominal: f32) -> f32 {
    if speed.is_nan() || speed <= 0.0 {
        0.0
    } else if nominal <= speed {
        1.0
    } else {
        speed / nominal
    }
}

/// The same for a rolling ball, which has its own rule: it is as loud as it can be at half its
/// top speed. For one that nobody rides it is taken to be on the ground the whole time (**stand-in**; a ridden one that
/// jumps goes by [`ball_in_the_air`]).
#[must_use]
pub fn ball_moving_ratio(speed: f32, top: f32) -> f32 {
    moving_ratio(speed, top * BALL_SOUND_FULL)
}

/// How loud a ball rolls on `seconds` after it left the ground: it fades out over 0.2 s, whatever its speed (T06-090).
#[must_use]
pub fn ball_in_the_air(seconds: f32) -> f32 {
    (1.0 - seconds / BALL_SOUND_FADE).clamp(0.0, 1.0)
}

impl PuppetRuntime {
    /// The fraction of its own speed the puppet moves at, 0 to 1: what its moving sound goes by
    /// (T06-037, `GetPuppetMovingSoundRatio`). The speed is the one its **mover** asks, not the
    /// ground it gained: a puppet held up by a wall or a crowd still sounds as if it ran. A flying
    /// boss and a rolling ball have a velocity of their own. A ride goes by what its rider asks of it
    /// ([`GameplayWorld::set_ride_sound`], T06-090), a co-op guest's copy by what it is seen to do. `fallback` is the nominal
    /// speed of a puppet whose files name none.
    #[must_use]
    pub fn moving_sound_ratio(&self, fallback: f32) -> f32 {
        if let Some(share) = self.vigour.heard {
            return share;
        }
        let speed = self.vigour.sound_speed(self.flies_free());
        if self.vigour.is_ball() {
            return ball_moving_ratio(speed, self.vigour.ball_top());
        }
        let rnd = crate::enemy_attacks::deterministic_unit(self.entity);
        moving_ratio(speed, self.nominal_speed(rnd, fallback))
    }

    /// How loud a co-op guest hears this copy move, `dt` seconds on (T06-090): its mover is the host's and what it asked is
    /// not told, so it goes by the speed of its movement animation, which is that same speed, and for a model without one
    /// (the craft, most fliers) by the way it is seen to go (a **stand-in**: a host's craft goes by its rider's keys).
    pub(super) fn hear_copy(&mut self, dt: f32) {
        let seen = self.vigour.shown_speed(dt);
        let Some(speed) = self.locomotion.speed().or(seen) else {
            return;
        };
        let rnd = crate::enemy_attacks::deterministic_unit(self.entity);
        let nominal = self.nominal_speed(rnd, SHOWN_SPEED);
        self.vigour.hear(if self.vigour.shown.rolls {
            ball_moving_ratio(speed, nominal)
        } else {
            moving_ratio(speed, nominal)
        });
    }

    /// Whether running into something that never breaks kills it (module docs): `normal` is the
    /// surface's, `velocity` what its flight asked for and `nominal` its nominal speed.
    pub(super) fn dies_on(&self, normal: Vec3, velocity: Vec3, nominal: f32) -> bool {
        self.body.and_then(|b| b.kick).is_some_and(|kick| {
            kick.explodes
                && nominal > 0.0
                && self.vigour.kick_ready_other()
                && kick.kicks_at(-normal.dot(velocity) / nominal)
        })
    }

    /// A flier the app moves in three dimensions (module docs).
    pub(super) fn flies_free(&self) -> bool {
        self.script.boss && !self.fixed_mount && self.flies()
    }

    /// It is in the air medium and not a fixed mount: a flier of any kind, boss or not.
    pub(super) fn flies(&self) -> bool {
        !self.fixed_mount && self.medium() == ss2_format_cb::Medium::Air
    }
}

impl GameplayWorld {
    /// Kill the aircraft of `crashed`, which flew into something that never breaks (T09-740).
    pub(super) fn crash_aircraft(&mut self, crashed: &[ss2_sim::EntityId]) {
        for id in crashed {
            if let Some(puppet) = self.puppets.get_mut(id) {
                let hit = DamageHit {
                    impulse: None,
                    amount: super::KILL_SENTINEL,
                    damage_type: DamageType::Kicking,
                    dealer: puppet.target_id(),
                    direction: Vec3::ZERO,
                    point: puppet.position,
                };
                puppet.receive_damage(hit);
            }
        }
    }

    /// The corners of the boxes of the standing breakable things, which stop a flier; empty
    /// while nothing flies.
    pub(super) fn flier_obstacles(&self) -> Vec<(Vec3, Vec3)> {
        if !self.puppets.values().any(|p| p.present() && p.flies()) {
            return Vec::new();
        }
        self.static_breakables()
            .filter(|s| !s.gone() && !self.flow.hidden.contains(&s.entity))
            .map(|s| {
                let b = s.bounds();
                (b.min, b.max)
            })
            .collect()
    }

    /// Healing and kicking of this tick (part of [`Self::think_ai`]).
    pub(super) fn step_vigour(&mut self, dt: f32) {
        let mut events = Vec::new();
        let enemy_health = self.enemy_health_multiplier();
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let vigour = &mut puppet.vigour;
            vigour.kick_wait = (vigour.kick_wait - dt).max(0.0);
            vigour.kick_wait_other = (vigour.kick_wait_other - dt).max(0.0);
            let Some(healing) = puppet.body.and_then(|b| b.healing) else {
                continue;
            };
            if puppet.script.no_recharge {
                // Forbidding it ends the healing under way: allowed again, it starts anew.
                vigour.healing = false;
                continue;
            }
            // The two thresholds scale with the difficulty as the health does, cut to whole
            // points; the rate does not.
            let scale = match puppet.body.and_then(|b| b.max_health) {
                Some(file) if file > 0.0 && puppet.alignment == super::Alignment::Evil => {
                    super::enemy_nominal_health(file, enemy_health) / file
                }
                _ => 1.0,
            };
            let (start, end) = (
                (healing.start * scale).trunc(),
                (healing.end * scale).trunc(),
            );
            if !vigour.healing {
                if puppet.health < start {
                    vigour.healing = true;
                    vigour.heal_clock = 0.0;
                    events.push((puppet.entity, "HealingStarted"));
                }
                continue;
            }
            vigour.heal_clock += dt;
            let points = (vigour.heal_clock * healing.per_second).floor();
            if points < 1.0 {
                continue;
            }
            vigour.heal_clock -= points / healing.per_second;
            puppet.health = (puppet.health + points).min(puppet.max_health);
            if puppet.health >= end.min(puppet.max_health) {
                vigour.healing = false;
                events.push((puppet.entity, "HealingStopped"));
            }
        }
        for (object, name) in events {
            self.triggers.send_after(
                GameEvent::Named {
                    name: name.to_string(),
                    object: Some(object),
                },
                0.0,
                super::TRIGGER_TICK_HZ,
            );
        }
        self.step_kicks();
        self.step_contact_kicks();
    }

    /// What a walking kicker runs into takes its kick: the player's character, when the kicker
    /// is on the other side or kicks everybody (module docs).
    fn step_contact_kicks(&mut self) {
        let victims: Vec<(u32, Vec3, f32)> = self
            .players
            .iter()
            .filter(|(_, p)| p.alive)
            .filter_map(|(&id, _)| Some((player_slot_of(id)?, self.player_hull(id)?)))
            .map(|(slot, h)| (slot, h.feet, h.height))
            .collect();
        let mut hits = Vec::new();
        // The kickers that moved this step, for what else they run into (T09-204).
        let mut moved = Vec::new();
        let ridden = self.player_ridden();
        for puppet in self.puppets.values_mut() {
            // What it asked of its last step is for one look only.
            let (velocity, nominal) = (
                std::mem::take(&mut puppet.vigour.charge),
                puppet.vigour.charge_nominal,
            );
            // A rolling ball notes the speed it rolled at too (T09-238).
            if !puppet.present() || !(puppet.walks_on_ground() || nominal > 0.0) {
                continue;
            }
            let Some(kick) = puppet.body.and_then(|b| b.kick) else {
                continue;
            };
            if nominal <= 0.0 {
                continue;
            }
            // The ride the player drives kicks by its own rule (`kick_from_ride`).
            if !ridden.contains(&puppet.entity) {
                moved.push((puppet.entity, puppet.target_id(), velocity, nominal));
            }
            if victims.is_empty()
                || puppet.vigour.kick_wait > 0.0
                || !(kick.kick_all || puppet.alignment == super::Alignment::Evil)
            {
                continue;
            }
            let Some(solid) = super::solid_glue::solid_of(puppet) else {
                continue;
            };
            for &(slot, feet, height) in &victims {
                let Some(touch) = solid.contact(feet, height) else {
                    continue;
                };
                if touch.above || touch.gap > KICK_REACH {
                    continue;
                }
                // `out` points from the kicker to him; the contact normal's way.
                let ratio = touch.out.dot(velocity) / nominal;
                if !kick.kicks_at(ratio) {
                    continue;
                }
                let amount = kick.damage_at(ratio);
                if amount > 0.0 {
                    puppet.vigour.kick_wait = kick.period;
                    hits.push((
                        slot,
                        amount,
                        kick.push(touch.out, super::puppet_forward(puppet), PLAYER_MASS),
                    ));
                    break;
                }
            }
        }
        for (slot, amount, push) in hits {
            self.boss_kicks_player(slot, amount, push);
        }
        // What it runs into besides the player: characters of the other side and the things
        // that break.
        let mut scan = super::ride_kicks::KickScan::default();
        for (id, dealer, velocity, nominal) in moved {
            self.kick_around_in(
                &mut scan,
                id,
                [velocity, velocity],
                nominal,
                dealer,
                super::ride_kicks::Kicker::Puppet,
            );
        }
    }

    /// What the flying boss touches takes its kick.
    fn step_kicks(&mut self) {
        let kickers: Vec<_> = self
            .puppets
            .values()
            .filter(|p| p.present() && p.flies_free())
            .filter_map(|p| {
                let kick = p.body.and_then(|b| b.kick)?;
                let low = p.position + Vec3::new(-p.hull.radius, p.hull.bottom, -p.hull.radius);
                let high = p.position + Vec3::new(p.hull.radius, p.hull.top, p.hull.radius);

                Some((p.entity, p.target_id(), p.position, low, high, kick))
            })
            .collect();
        for (id, target, at, low, high, kick) in kickers {
            let radius = (high.x - low.x) * 0.5;
            let touches_player = self.players.keys().find_map(|&player| {
                let slot = player_slot_of(player)?;
                let h = self.player_hull(player)?;
                let flat = Vec3::new(h.feet.x - at.x, 0.0, h.feet.z - at.z);
                (self.players[&player].alive
                    && flat.length() < radius + PLAYER_RADIUS
                    && h.feet.y < high.y
                    && h.feet.y + h.height > low.y)
                    .then_some((slot, h.feet))
            });
            // What the flight was kept out of is touched too.
            let (near_low, near_high) = (
                low - Vec3::splat(TOUCH_SLACK),
                high + Vec3::splat(TOUCH_SLACK),
            );
            let touched = self
                .static_breakables()
                .filter(|s| !s.gone() && !self.flow.hidden.contains(&s.entity))
                .find(|s| {
                    let b = s.bounds();
                    b.min.cmple(near_high).all() && b.max.cmpge(near_low).all()
                })
                .map(|s| s.entity);
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            if let Some((slot, feet)) = touches_player
                && puppet.vigour.kick_wait <= 0.0
            {
                puppet.vigour.kick_wait = kick.period;
                self.boss_kicks_player(slot, kick.damage, launch(at, feet, &kick));
            }
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            if let Some(model) = touched.and_then(|m| self.scenery.roster.get_mut(&m))
                && puppet.vigour.kick_wait_other <= 0.0
            {
                puppet.vigour.kick_wait_other = kick.period_non_puppets;
                model.receive_damage(DamageHit {
                    impulse: None,
                    amount: kick.damage * kick.env_multiplier,
                    damage_type: DamageType::Kicking,
                    dealer: target,
                    direction: (model.position() - at)
                        .try_normalize()
                        .unwrap_or(Vec3::ZERO),
                    point: at,
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_air_tests.rs"]
mod tests;
