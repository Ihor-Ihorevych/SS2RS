//! Puppets follow the ground (roadmap T09-125).
//!
//! Until this module a puppet moved in the horizontal plane at the height it was placed at for
//! its whole life: nothing put it on the floor, stepped it up a stair or down a slope, let it fall
//! off a ledge or stopped it at a wall. [`Ground`] is the per-puppet state of that, and
//! [`Ground::resolve`] the one step the movement step ([`crate::entities::GameplayWorld::think_ai`])
//! takes after its mover has said where the puppet wants to go: it answers where the puppet is
//! after standing on, climbing, descending or falling to that place.
//!
//! **What the original does.** A legged puppet is a rigid body of the engine's physics (a hull
//! driven by a motion joint, `docs/re/puppet-legged-classes.md`; its movement step reads the
//! level's gravity for the auto-jump over a small obstacle): the world's gravity pulls it, the
//! level's collision carries it, and what this module calls the step, the slope and the fall is
//! whatever that solver does with the hull. The record's heights are read by the brain and the
//! navigation (`ma_fStepUpHeight2`, `ma_fStepDownHeight`: the limits of a link of the mesh,
//! `behavior-navigation-mover.md`), by the auto-jump (rays against the level, compared with the
//! record's maximum slope for a jump) and by the fall bookkeeping (`ma_fAllowedFallHeight`: the
//! drop that costs nothing, `player-movement-constants.md`; no fall damage of a puppet was found
//! in the code, `puppet-damage.md` 6.3). There is no solver here, so this is a **kinematic
//! stand-in** for it, built from the same numbers; each rule says what it is.
//!
//! **The rules** (heights in metres; a puppet's position is its feet):
//!
//! - **Standing.** The floor under a puppet is the first surface of the level's static collision
//!   that a ray cast straight down from its step-up height finds ([`GroundEnv`]); the mesh's own
//!   plane ([`ss2_world::nav::NavGraph::floor_within`]) stands in where the collision has no
//!   surface in reach (a test world, a gap of the level's collision). A puppet that moved is put
//!   on the floor under its new place when that is no more than its step-up height above its
//!   feet (a stair, a ramp) and, going down, no more than [`SNAP_DROP`] plus the length of the step
//!   below them (a stair or a 45 degree ramp down is walked, not fallen).
//! - **What is not a floor.** A surface steeper than [`CLIMBABLE_COS`] (the walker's own 45
//!   degrees, a **stand-in**: the record's slope is only for jumping) that rises more than that
//!   allowance above the feet is a wall or a decoration (a trunk, a rock, the rim of a bank), and
//!   the probe sees through it: climbing it step after step would walk a puppet up a wall.
//! - **What the legs climb: the auto-jump** (T09-134, read in the decompiled game code,
//!   `CLeggedPuppetEntity::AutoJump` and the contact handler that feeds it; the constants it lost
//!   were read from the game module's data). The original has **no step-up**: the record's
//!   `ma_fStepUpHeight2` is only the path service's gate on a link. A legged puppet's rigid body
//!   rides over what its round bottom rides ([`hull::RIDE`]); a face of the static level or of a
//!   mover's part higher
//!   than that, met while it walks on the ground, is climbed only by a jump: three rays from its
//!   feet (up as high as its full jump, `jump^2 / 2g`, 1.67 m for the retail 10 m/s in a gravity
//!   of 30; towards the face 1.5 times as far as the face; down as far again) must find room,
//!   and a top no steeper than its jump slope, or nothing (a drop beyond: a full jump). Its speed
//!   reaches that top times 1.1, at most the full jump; a second auto-jump waits 1 s; a prop is
//!   never jumped onto. So a crate, a rock or a step up to the jump's height is climbed by a hop,
//!   a fence or a wall thinner than about half the puppet's radius (the ray down lands beyond it,
//!   on the puppet's own floor) and anything taller than the jump hold it. The shipped demos show
//!   the same: every rise onto something is a ballistic hop (`ss2-app`'s `demo_climbs` test).
//!   [`Limits::climb`] is that height; [`Ground::jumps`] counts the jumps.
//! - **A step above the limit.** What the puppet's hull ([`crate::hull`]) runs into stops it: the
//!   move is swept with the hull's capsule (the size comes from the puppet's model, at its
//!   stretch), its upper band above the climb height and its lower band from [`hull::RIDE`] up,
//!   stops short of the wall by the hull's radius and slides along it, unless the auto-jump takes
//!   the puppet up. A jump's way up is swept too (a ceiling stops it), and a step in the air that
//!   would leave the hull inside a wall goes straight up or down instead. A puppet that is not
//!   given a hull ([`Ground::resolve_with`] with `None`) walks through walls; the floor rules
//!   above still hold.
//! - **Never in a wall** (T09-149). The sweep covers the move at the height the puppet had; the
//!   floor then puts it on a step, a slope or a lip at another height, and a puppet may also be
//!   placed or put somewhere with its hull in the level. A puppet whose hull (the upper band, 2 cm
//!   shrunk, [`hull::overlaps`]) stands in the static level, a prop or a door is moved out to the
//!   nearest clear place round it before its move (a **stand-in** for the solver's push out: rings
//!   of 5 cm, 16 directions, at most a metre); a floor step that would leave the hull in a wall
//!   is not taken (the puppet stays where it was, a refused move; a step in the air that ends in one is pushed
//!   out of it the same way). One that stands where it was left is not looked at. One that walks out
//!   of closed scenery touches the wall behind it as soon as its middle is through
//!   ([`crate::hull`] docs, T09-870) and is pushed on out of it at 3 m/s, never back through. One that is held
//!   by what it came down into walks out of it as a thin body ([`crate::hull`] docs, T09-878) and is neither pushed
//!   nor held by this rule until it is twice its radius away or leaves the ground.
//! - **A ledge.** A drop deeper than the stairs' allowance is a fall: the puppet goes on with its
//!   move, gravity ([`crate::entities::GameplayWorld::set_gravity`], the level's own) pulls it and it
//!   lands on the floor it reaches ([`Ground::last_fall`] keeps the height it fell). A puppet
//!   walks off **any** ledge its way leads over (T09-870): the original's walk looks at no edge at
//!   all (its only rays are the feelers, along the way, and the auto-jump's). What keeps a puppet
//!   from an abyss is the navigation, which sends it down a link of the mesh of up to its step-down
//!   height; one that stands where the mesh has no node, a balcony, goes straight for its foe and
//!   comes down from any height. Where the collision has no floor at all under the edge it falls
//!   out of the level and dies there (T09-876; [`crate::entities::GameplayWorld::remove_lost_enemies`],
//!   [`crate::entities::GameplayWorld::kill_fallen_puppets`]): one blown onto a roof outside the level
//!   must not live on it for ever while a script waits for its death. A gap of half a metre is
//!   crossed at the height the puppet has (a **stand-in** for the round bottom that rides over it), and
//!   one that waded in under the open edge of a floor as high as it climbs (the giants of `1_8`, under
//!   the arena's) is put on that floor (a **stand-in** for the solver, which pushes it up on its way in).
//!   A huge boss, whom nothing stops, stays at the rim (a **stand-in**, [`Limits::huge`]).
//! - **A slope that rises under a fall** (T09-180). A puppet in the air (a jump, a leap, a fall)
//!   that moves along a ramp rises less than the ramp does and would end its step under the
//!   surface; on a single sheet of the level's collision (the `1_5` corridor is built of them)
//!   nothing is under it then and it fell through the sheet for good. The window of a fall
//!   therefore reaches as far above the feet as the step is long (a 45 degree slope climbs that
//!   much), besides the 5 cm it always had. **Stand-in** for the solver keeping the hull on the
//!   ramp; the original's puppets cannot get under a surface at all.
//! - **A landing on a face too steep to stand on** (T09-760). A living puppet's rigid body has no friction (the
//!   friction multiplier of its body is set to 0, and to 1 only while it is knocked out or dead) and its motion
//!   joint holds it with a brake force of `mass * pep_fDecceleration` along the heading only. A body on a face of
//!   slope `a` asks a horizontal force of `mass * gravity * tan(a)` of it: the usual 40 against a gravity of 30
//!   holds 53 degrees, so a puppet that lands on a steeper face is carried down it by the solver, where one that
//!   lands on a gentler face stands. Here it rests on the face for the tick and slides down along its lean at
//!   [`SLIDE_SPEED`], on the face, until the face is one it stands on, ends (it falls on), or the hull would be in a
//!   wall (it stands where it is); [`SLIDE_GIVE_UP`] bounds it. The slope comes from [`Limits::slide_cos`]; a
//!   corpse, whose friction is back, never slides. A **stand-in**: the balance of two forces for the solver, with
//!   the heading and the lateral drift of the motor left out. Read in the decompiled game code (the friction
//!   switch of the knock-out states and the motion joint's forces), the record's brake from `docs/re`.
//! - **A mover's part** (T07-061). A lift's platform, a gondola: what the data parents to a mover
//!   left the static collision (T07-059) and is a moving collider of its own. It is a floor like
//!   the static world's ([`Source::Platform`], the higher of the two under the puppet), and the
//!   puppet standing on it is carried by its motion (`crate::entities::GameplayWorld::think_ai`),
//!   walking or not, until it walks or falls off: a **stand-in** for what the original's solver
//!   does with a rigid body on a moving support (not read). The auto-jump takes a part's face, and
//!   a door's ([`GroundEnv::doors`]), as the static level's (T09-148, as the original does).
//! - **A door's top** (T09-132). A puppet stands on a door's own hull ([`Source::Door`]) and goes with its
//!   move, as the walker does (`crate::entities`, the door riding, the same stand-in). A walking puppet takes
//!   a door's top only as high as [`crate::hull::RIDE`]; a falling one takes any.
//! - **Not touched**: fliers and aircraft (the air medium), fixed mounts, and a puppet that
//!   nothing knows a floor for (it keeps the height it has, as before this module).
//!
//! **Stand-ins, labelled**: the climbable slope (45 degrees), the stairs' drop allowance, what the
//! hull rides over without a jump ([`hull::RIDE`]), the auto-jump's rays starting 2 cm over the
//! feet and the ray down reaching 2 cm under them (the original's start at the puppet's origin and
//! end at its height: whether the floor right there is met decides between holding a puppet at a
//! thin fence and a full jump over it; taken as met), the retry delay of a failed jump test
//! ([`CLIMB_RETRY`]), the solver's push out of a wall; a floor is
//! the static world, a part a mover carries or a door's top (a prop under a puppet is not one).
//! The walls are [`crate::hull`]'s, with its own stand-ins.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_physics::controller::{AIR_CONTROL_FACTOR, SWIM_FLAT_PITCH, buoyancy_lift};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, PhysMaterialId, QueryFilter, SpatialQuery};
use ss2_physics::spatial::Layers;
use ss2_world::nav::NavGraph;

use crate::hull::{self, Hull};

/// The cosine of the steepest surface a puppet climbs by its step-up height (the walker's own 45
/// degrees, `ss2_physics::controller::WalkConfig::PROVISIONAL`; the record's slope is the jump's, a
/// **stand-in**): a steeper surface that rises more than a step's allowance above a puppet's feet
/// is a wall or a decoration (a trunk, a rock), not a floor to climb.
pub const CLIMBABLE_COS: f32 = 0.707;
/// The drop, metres, a puppet takes without leaving the ground (a stair's riser); a slope down is
/// allowed on top of it by the length of the step (**stand-in**).
pub const SNAP_DROP: f32 = 0.35;
/// How far under a puppet whose floor is not known yet the search for one goes, metres (a
/// puppet in the sky falls to the level's floor from any height).
pub const SEARCH_DEPTH: f32 = 1_000.0;
/// A fall starts this far above the floor it was found over, metres.
const FALL_LIFT: f32 = 0.05;
/// A gap in the floor with floor again within this far ahead is no edge, metres (T09-876).
const CRACK: f32 = 0.5;
/// A step whose lower band goes less than this share of its length is held (T09-878).
const HELD: f32 = 0.1;
/// The ray that asks whether the feet are inside a part starts this far over them, metres (T09-681).
const INSIDE_LIFT: f32 = 0.01;
/// A fall longer than this is given up (the puppet keeps its height), metres.
pub const FALL_GIVE_UP: f32 = 1_000.0;
/// How many steep surfaces in a column a floor probe sees through.
const MAX_SEE_THROUGH: usize = 4;
/// The hull is inside a wall when its capsule, shrunk by this much, overlaps one, metres (T09-149).
const INSIDE_SHRINK: f32 = 0.02;
/// The push out of a wall tries places on rings this far apart, metres (T09-149).
const PUSH_STEP: f32 = 0.05;
/// ... as far as this from where the puppet is, at least its radius, metres.
const PUSH_REACH: f32 = 1.0;
/// Ticks a puppet that nothing could be done for waits before [`Ground::unwedge`] looks again
/// (T09-771: the search is hundreds of hull tests).
const UNWEDGE_RETRY: u8 = 30;
/// ... and this many directions on each ring.
const PUSH_DIRECTIONS: u32 = 16;
/// How fast a body that has come out through a face from behind is pushed clear of it, metres per
/// second (**stand-in** for the solver's push out, T09-870).
const COME_OUT_SPEED: f32 = 3.0;
/// A puppet that moves less than this, metres, stands.
const MOVE_EPSILON: f32 = 1e-5;
/// Ticks a puppet with no floor found waits before it looks again while it does not move.
const LOOK_AGAIN_TICKS: u8 = 20;

/// The walls a puppet's move is swept against ([`crate::hull`]).
#[derive(Clone, Copy, Debug)]
pub struct Walls<'a> {
    /// The puppet's hull.
    pub hull: &'a Hull,
    /// Whether the level's static collision stops it. Every puppet in the game is stopped by it
    /// (T09-135, `crate::hull` docs); `false` leaves it out (props and doors always stop a puppet).
    pub statics: bool,
}

impl<'a> Walls<'a> {
    /// Every wall stops `hull`.
    #[must_use]
    pub fn of(hull: &'a Hull) -> Self {
        Self {
            hull,
            statics: true,
        }
    }
}

/// What the puppet's record says about heights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// `ma_fStepUpHeight2`: the highest step of a link of the mesh the navigation sends the
    /// puppet up (the path service's gate, [`crate::navigation`]); the floor under a moved
    /// puppet is looked for from this high over its feet. What the puppet's legs climb is
    /// [`Self::climb`] (T09-134).
    pub step_up: f32,
    /// `ma_fStepDownHeight`: the deepest drop the navigation sends the puppet down.
    pub step_down: f32,
    /// `ma_fAllowedFallHeight`: the drop that costs nothing.
    pub fall: f32,
    /// `lpbp_fJumpUpVelocity` (times the jump multiplier, 1 here): the vertical speed of the
    /// auto-jump at its fullest, metres per second.
    pub jump: f32,
    /// The cosine of `lpbp_fMaxValidSlopeForJump`: the steepest surface the auto-jump lands on.
    pub jump_slope_cos: f32,
    /// `pep_fDecceleration` of the land record: what the motor's brake force holds a body with, per unit of mass,
    /// metres per second squared (T09-760); infinite for a body without a motor (a corpse), which never slides.
    pub brake: f32,
    /// `pep_fAcceleration` of the land record, metres per second squared: what it steers with in the air (T09-799).
    pub drive: f32,
    /// The body is a huge boss's that nothing stops on its way (T09-020a): it does not fall over the level's rim
    /// either, where the ray under its middle finds no floor (T09-876).
    pub huge: bool,
}

impl Limits {
    /// How far under a walking puppet the mesh's plane is still taken for its floor where the
    /// collision has none: the larger of its step-down and its allowed fall.
    #[must_use]
    pub fn walk_off(&self) -> f32 {
        self.step_down.max(self.fall).clamp(0.0, SEARCH_DEPTH)
    }

    /// The cosine of the steepest face a puppet stays on when it lands on it, under gravity `gravity` (T09-760,
    /// **stand-in** for the solver). A living body has no friction, and its motor holds it against the horizontal
    /// force `mass * gravity * tan(slope)` a face of that slope asks, with a brake force of `mass * brake`: it
    /// stands on a face up to the slope whose tangent is `brake / gravity` (53 degrees for the usual 40 in a gravity of
    /// 30) and goes down a steeper one. Not below the walker's own 45 degrees, so that a record with a weak brake does
    /// not slide off a ramp it walks.
    #[must_use]
    pub fn slide_cos(&self, gravity: f32) -> f32 {
        let g = gravity.max(1.0);
        if !self.brake.is_finite() {
            return -1.0;
        }
        let brake = self.brake.max(0.0);
        (g / g.hypot(brake)).min(CLIMBABLE_COS)
    }

    /// The highest the puppet climbs under gravity `gravity` (m/s2): the top of its full
    /// auto-jump, `jump^2 / (2 g)` (1.67 m for the retail 10 m/s and 30 m/s2).
    #[must_use]
    pub fn climb(&self, gravity: f32) -> f32 {
        let g = gravity.max(1.0);
        let jump = self.jump.max(0.0);
        (jump * jump / (2.0 * g)).min(SEARCH_DEPTH)
    }
}

impl Default for Limits {
    /// The labelled defaults of a puppet without a record: the navigation's own step limits and
    /// the player's allowed fall of 2.5 m.
    fn default() -> Self {
        Self {
            step_up: crate::navigation::DEFAULT_STEP_UP,
            step_down: crate::navigation::DEFAULT_STEP_DOWN,
            fall: DEFAULT_FALL_HEIGHT,
            jump: crate::motion::DEFAULT_JUMP_SPEED,
            jump_slope_cos: DEFAULT_JUMP_SLOPE_COS,
            brake: DEFAULT_BRAKE,
            drive: DEFAULT_DRIVE,
            huge: false,
        }
    }
}

/// `pep_fDecceleration` of most legged records (238 of 258), metres per second squared.
pub const DEFAULT_BRAKE: f32 = 40.0;
/// The acceleration of a puppet without a record, metres per second squared (ours).
pub const DEFAULT_DRIVE: f32 = 40.0;

/// The cosine of the jump slope of a puppet without a record (60 degrees).
pub const DEFAULT_JUMP_SLOPE_COS: f32 = 0.5;
/// The auto-jump's look ahead: the top it lands on is looked for this many times the distance of
/// the face it touched, beyond the puppet's feet (read: 1.5).
pub const JUMP_LOOK_AHEAD: f32 = 1.5;
/// The auto-jump's speed is the one that reaches the top found, times this (read: 1.1), at most
/// the full jump.
pub const JUMP_OVERSHOOT: f32 = 1.1;
/// A top less than this above the feet is not jumped onto, metres (read: 0.01).
pub const JUMP_LEAST: f32 = 0.01;
/// Seconds in the air before a walker that pushes has air control (`en_tmLastAirControlDesired`
/// minus the last floor touch, more than 0.2 s).
pub const AIR_CONTROL_FROM: f32 = 0.2;
/// Seconds in the air after which the control window (`en_fAirControlTime`, 0.5 s) is over.
pub const AIR_CONTROL_UNTIL: f32 = 0.5;
/// Seconds without a floor before a puppet that walked off an edge is in the fall pose (read: 0.5); one that jumps is in
/// it at once.
pub const FALL_POSE_FROM: f32 = 0.5;
/// Seconds after a jump before the next auto-jump (read: the wall touched is forgotten for 1 s).
pub const JUMP_COOLDOWN: f32 = 1.0;
/// Seconds a puppet whose auto-jump test failed waits before it tests again (**stand-in**, a
/// cost bound: the original tests every step it touches the wall).
pub const CLIMB_RETRY: f32 = 0.25;
/// The auto-jump's rays start this far over the feet and the ray down goes this much further than
/// the jump's height, metres (**stand-in**: the original's rays start at the puppet's origin, its
/// feet, and the ray down ends at their height, so the ground the puppet stands on is found when
/// it lies beyond a thin fence; a ray from exactly the floor may or may not meet it).
const JUMP_RAY_LIFT: f32 = 0.02;
/// How far a resting body sinks into the floor before the original's contacts push it back,
/// metres (T09-148).
const CONTACT_DEPTH: f32 = 0.015;

/// The horizontal speed, metres per second, of a puppet that lands on a face steeper than its motor holds and
/// slides down it (T09-760, **stand-in**: the original's body has no friction and a motor that holds it only along
/// its heading, so the solver carries it down; the speed is the one a body gains in a few tenths of a second).
pub const SLIDE_SPEED: f32 = 4.0;
/// How steep, as a drop per metre of the slide's step, the floor under the step is looked for (T09-760): the faces
/// that are too steep to stand on lean at 60 degrees or more, which drop 1.7 m or more per metre.
const SLIDE_FOLLOW: f32 = 12.0;
/// A puppet that has slid for this long, seconds, without coming to a floor it can stand on stands where it is
/// (T09-760, **stand-in**: a guard against a face that never ends or a pocket the slide cannot leave).
pub const SLIDE_GIVE_UP: f32 = 3.0;

/// The gravity of the retail levels, metres per second squared (`(0, -30, 0)`, `wld-root.md`).
pub const DEFAULT_GRAVITY: f32 = 30.0;
/// `ma_fAllowedFallHeight` of a puppet without a record (the value of most legged records).
pub const DEFAULT_FALL_HEIGHT: f32 = 2.5;

/// What a floor was found from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    /// The level's static collision.
    Collision,
    /// The navigation mesh's plane.
    Mesh,
    /// A part a mover carries (a lift's platform, T07-061): detached placement `part` of
    /// `GameplayWorld::mover_part_matrix`. A puppet standing on it rides with it.
    Platform {
        /// The index of the detached placement.
        part: usize,
    },
    /// The top of a door's own hull (T09-132). A puppet standing on it goes with the door.
    Door {
        /// The door's collider id.
        door: u64,
    },
}

/// How a puppet stands in the world.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Footing {
    /// Nothing is known of the floor under it yet (just placed, moved from outside, or nothing
    /// under it): it keeps its height until a floor is found.
    Unknown,
    /// On a floor.
    Standing(Source),
    /// In the air.
    Falling {
        /// The vertical speed, metres per second (negative: down).
        speed: f32,
        /// The height the fall started from.
        peak: f32,
    },
    /// Held by the water off the floor (T09-411): see [`Immersion`].
    Floating {
        /// The vertical speed, metres per second.
        speed: f32,
    },
}

/// The water that holds a puppet in a swim or dive pose (T09-411), measured by
/// `GameplayWorld::step_fluid_contacts`.
///
/// The fluid's lift by the pose ([`buoyancy_lift`]) moves it up and down instead of the floor
/// probe: a swimmer comes to float half under, the floor is only the lowest it goes, so it walks
/// ashore where the bed rises.
///
/// A puppet that is going somewhere drives up or down too ([`water_drive`], [`Ground::drive_in_water`]).
///
/// The fluid also takes its share of the body's vertical speed each step, a swimmer's and a
/// diver's alike ([`crate::fluids::damping_over`], T07-095). The way over the ground is a motor's
/// and keeps its speed.
///
/// **Stand-ins:** a diver with
/// nowhere to go swims **straight up** at `rise` until it is in the swim pose (the original's
/// hangs where it is); the original also re-weighs the 3D direction by the puppet's front.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Immersion {
    /// The fraction of the body under the fluid.
    pub ratio: f32,
    /// The fluid's density.
    pub density: f32,
    /// How fast the fluid takes the body's speed, per second ([`crate::fluids::Fluid::damping`]).
    pub damping: f32,
    /// The dive pose; else the swim pose.
    pub diving: bool,
    /// The speed a diver with nowhere to go swims up at, metres per second.
    pub rise: f32,
    /// The vertical speed its way asks for, metres per second (up positive); none: nowhere to go.
    pub drive: Option<f32>,
    /// How fast it gets to that speed, metres per second squared.
    pub acceleration: f32,
    /// The height of the floor under it, while it floats over one.
    pub bed: Option<f32>,
}

/// The way of a swimming puppet to `goal` in three dimensions (T09-411): the share of its speed
/// that goes over the ground, and the vertical speed it wants.
///
/// A diver goes straight at the goal. A swimmer goes over the ground at the flat part of its
/// speed, and goes down only where the goal is more than 30 degrees below ([`SWIM_FLAT_PITCH`]);
/// from there on it goes straight at it, as a diver does.
#[must_use]
pub fn water_drive(diving: bool, from: Vec3, goal: Vec3, speed: f32) -> (f32, f32) {
    let way = (goal - from).normalize_or_zero();
    if way == Vec3::ZERO || !way.is_finite() {
        return (1.0, 0.0);
    }
    let flat = way.x.hypot(way.z);
    let down = way.y < SWIM_FLAT_PITCH.sin();
    (flat, if diving || down { speed * way.y } else { 0.0 })
}

/// Why the last move was refused (diagnostics).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Refusal {
    /// A wall higher than the step-up height (the move was slid along it or stopped).
    Wall,
    /// A ledge deeper than the puppet walks off: only in saves from before T09-870.
    Ledge,
    /// No floor in reach where the collision has one under the puppet's feet: a huge boss's only
    /// ([`Limits::huge`]), and in saves from before T09-876.
    Hole,
}

/// Why the auto-jump did not take a puppet over the face it walked into (diagnostics, T09-134).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NoClimb {
    /// The face is a prop's or a body's.
    NotStatic,
    /// Something over the puppet is lower than the jump.
    Ceiling,
    /// The face is taller than the jump.
    TooTall,
    /// No top beyond the face higher than the feet (a fence or a wall thinner than the look
    /// ahead, with the ground the puppet stands on beyond it).
    NoTop,
    /// The top is steeper than the jump slope.
    Steep,
}

/// What the world offers one resolve: the level's collision, the mesh and the gravity.
pub struct GroundEnv<'a, S: SpatialQuery + ?Sized> {
    /// The collision of the level: its static part, and of the moving colliders the parts movers
    /// carry ([`Self::platforms`]).
    pub physics: &'a S,
    /// The navigation mesh, the fallback floor.
    pub nav: Option<&'a NavGraph>,
    /// The magnitude of the level's gravity, metres per second squared.
    pub gravity: f32,
    /// Whether the level has parts a mover carries (T07-061, a lift's platform): they are floors too,
    /// looked for with one more ray. `false` costs nothing where there are none.
    pub platforms: bool,
    /// The collider ids of the level's doors, ascending: their tops are floors too (T09-132). Looked for only
    /// with [`Self::platforms`].
    pub doors: &'a [u64],
    /// The colliders that are a part's boxes under another id, with the part, ascending by id: a
    /// part that breaks or tells of hits carries its entity's collider (T09-855). Looked for only
    /// with [`Self::platforms`].
    pub owned: &'a [(u64, usize)],
}

/// A floor under a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloorProbe {
    /// The height of the surface.
    pub y: f32,
    /// The vertical part of its unit normal (1: flat).
    pub normal_y: f32,
    /// The horizontal part of its unit normal (x, z): the way down the face (T09-760).
    pub lean: [f32; 2],
    /// Where it was found.
    pub source: Source,
    /// What the surface is made of; the default for the mesh's plane.
    pub material: PhysMaterialId,
}

fn statics_only() -> QueryFilter {
    QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    }
}

/// The moving colliders a walking body stands on (a mover's parts, closed doors, fixed props).
pub(crate) fn platforms_only() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        statics: false,
        dynamics: true,
        exclude: None,
        front_only: false,
        middle: None,
        leaves: false,
    }
}

/// Where a floor probe looks, and what it takes for a floor.
struct Window {
    /// The probe starts here, above the puppet's feet by its step-up height.
    top: f32,
    /// How far down the window goes.
    depth: f32,
    /// The puppet's feet.
    feet: f32,
    /// How far above its feet a steep surface is still taken for a floor.
    rise: f32,
    /// A walking puppet goes by the mesh's floor where the collision has none in reach; a falling
    /// one only where the collision has no surface at all.
    trust_mesh: bool,
    /// A falling puppet lands on the top of any box of the moving colliders, whatever the box
    /// belongs to (T09-681); a walking one stands only on a mover's part.
    solid_tops: bool,
}

impl<S: SpatialQuery + ?Sized> GroundEnv<'_, S> {
    /// The mover's part whose box `collider` is.
    fn part_of(&self, collider: ColliderId) -> Option<usize> {
        crate::entities::mover_part_of_collider(collider).or_else(|| {
            let at = self.owned.binary_search_by_key(&collider.0, |&(id, _)| id);
            at.ok().map(|i| self.owned[i].1)
        })
    }

    /// The floor under `(x, z)` in `window`: the first surface of the collision under its top that
    /// is a floor (a steep surface well above the feet is seen through: it is a wall or a
    /// decoration, and the floor is what lies under it); when the collision has none in reach, the
    /// mesh's highest plane in the range, if the window trusts it (a collision surface deeper than
    /// the range, the bottom of a level, is not the floor of the place).
    fn floor(&self, x: f32, z: f32, window: &Window) -> Option<FloorProbe> {
        let fixed = self.fixed_floor(x, z, window);
        if !self.platforms {
            return fixed;
        }
        // T07-061: a mover's part is a floor too (it left the static collision, T07-059): the higher
        // of the two is the one a ray down meets first, and it is preferred to the mesh's plane.
        match (fixed, self.platform_floor(x, z, window)) {
            (Some(f), Some(p)) if f.source != Source::Mesh && f.y >= p.y => Some(f),
            (_, Some(p)) => Some(p),
            (f, None) => f,
        }
    }

    /// The top of a mover's part under `(x, z)` in `window` (T07-061). The ray sees through the other
    /// moving colliders of the layer (a door, a fixed prop): they are not floors here, as before.
    fn platform_floor(&self, x: f32, z: f32, window: &Window) -> Option<FloorProbe> {
        let bottom = window.top - window.depth;
        let mut filter = platforms_only();
        let mut start = window.top;
        for _ in 0..MAX_SEE_THROUGH {
            let ray = Ray::new(Vec3::new(x, start, z), Vec3::NEG_Y)?;
            let hit = self.physics.raycast(&ray, start - bottom, &filter)?;
            let part = hit.collider.and_then(|c| self.part_of(c));
            let up =
                !hit.started_overlapping && hit.point.y >= bottom && hit.normal.y >= CLIMBABLE_COS;
            let door = hit
                .collider
                .map(|c| c.0)
                .filter(|c| self.doors.binary_search(c).is_ok());
            match part {
                Some(part) if up => {
                    return Some(FloorProbe {
                        y: hit.point.y,
                        normal_y: hit.normal.y,
                        lean: [hit.normal.x, hit.normal.z],
                        source: Source::Platform { part },
                        material: hit.material,
                    });
                }
                // T09-132: a door's top holds whoever stands on it. A walking puppet takes one no higher
                // than its round bottom rides over: a taller door is a wall, not a step.
                None if up
                    && door.is_some()
                    && (window.solid_tops || hit.point.y <= window.feet + crate::hull::RIDE) =>
                {
                    return door.map(|door| FloorProbe {
                        y: hit.point.y,
                        normal_y: hit.normal.y,
                        lean: [hit.normal.x, hit.normal.z],
                        source: Source::Door { door },
                        material: hit.material,
                    });
                }
                // T09-681: a box of the scenery that breaks (its collision is not the static
                // level's, T09-163), of a prop or of a door is no floor to walk on but a falling
                // body lands on it.
                None if up && window.solid_tops => {
                    return Some(FloorProbe {
                        y: hit.point.y,
                        normal_y: hit.normal.y,
                        lean: [hit.normal.x, hit.normal.z],
                        source: Source::Collision,
                        material: hit.material,
                    });
                }
                _ => {
                    // Something else, or the side or inside of a part: look under it.
                    filter.exclude = hit.collider;
                    start = hit.point.y.min(start) - 0.02;
                    if start <= bottom {
                        return None;
                    }
                }
            }
        }
        None
    }

    /// T09-681: the top face of the part the feet at `(x, feet, z)` stand inside of, when it is no
    /// more than `rise` over them. A falling puppet can end a step inside a box of detached
    /// scenery (a thin box that stands for a breakable model: a ledge, a floor slab), and a floor
    /// probe that starts inside the box sees only its inside and looks under it: the puppet then
    /// falls through the box and on. The original's rigid body is pushed out of what it overlaps
    /// by the solver; here the feet are put on the top face (**stand-in**: the nearest way out is
    /// not looked for, only the way up that a step takes, and a box taller than `rise` is a wall).
    fn part_top_over(&self, x: f32, z: f32, feet: f32, rise: f32) -> Option<FloorProbe> {
        if !self.platforms || !rise.is_finite() || rise <= 0.0 {
            return None;
        }
        // Inside: a ray down from just over the feet starts inside a part.
        let inside = Ray::new(Vec3::new(x, feet + INSIDE_LIFT, z), Vec3::NEG_Y)?;
        let hit = self
            .physics
            .raycast(&inside, 2.0 * INSIDE_LIFT, &platforms_only())?;
        if !hit.started_overlapping {
            return None;
        }
        let part = hit.collider?;
        // The same part's top: the first face a ray down from the top of the reach meets.
        let mut filter = platforms_only();
        let mut start = feet + rise;
        for _ in 0..MAX_SEE_THROUGH {
            let ray = Ray::new(Vec3::new(x, start, z), Vec3::NEG_Y)?;
            let down = self.physics.raycast(&ray, start - feet, &filter)?;
            if down.started_overlapping || down.point.y < feet {
                return None;
            }
            if down.collider == Some(part) {
                if down.normal.y < CLIMBABLE_COS {
                    return None;
                }
                return Some(FloorProbe {
                    y: down.point.y,
                    normal_y: down.normal.y,
                    lean: [down.normal.x, down.normal.z],
                    source: self
                        .part_of(part)
                        .map_or(Source::Collision, |part| Source::Platform { part }),
                    material: down.material,
                });
            }
            // Another part's top over the feet: look under it.
            filter.exclude = down.collider;
            start = down.point.y - 0.02;
        }
        None
    }

    /// The floor of the level's static collision (or the mesh's plane) under `(x, z)` in `window`.
    fn fixed_floor(&self, x: f32, z: f32, window: &Window) -> Option<FloorProbe> {
        let bottom = window.top - window.depth;
        let mut start = window.top;
        let mut collision_below = false;
        for _ in 0..MAX_SEE_THROUGH {
            let Some(ray) = Ray::new(Vec3::new(x, start, z), Vec3::NEG_Y) else {
                break;
            };
            let Some(hit) =
                self.physics
                    .raycast(&ray, (start - bottom).max(SEARCH_DEPTH), &statics_only())
            else {
                break;
            };
            if hit.point.y < bottom {
                collision_below = true;
                break;
            }
            if hit.normal.y < CLIMBABLE_COS && hit.point.y > window.feet + window.rise {
                start = hit.point.y - 0.02;
                continue;
            }
            return Some(FloorProbe {
                y: hit.point.y,
                normal_y: hit.normal.y,
                lean: [hit.normal.x, hit.normal.z],
                source: Source::Collision,
                material: hit.material,
            });
        }
        if collision_below && !window.trust_mesh {
            return None;
        }
        self.nav
            .and_then(|graph| graph.floor_within(x, z, bottom, window.top))
            .map(|y| FloorProbe {
                y,
                normal_y: 1.0,
                lean: [0.0, 0.0],
                source: Source::Mesh,
                material: PhysMaterialId::default(),
            })
    }
}

/// A puppet's footing and what it remembers of it (T09-125, module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Ground {
    footing: Footing,
    /// Where the last resolve left the puppet: a puppet found anywhere else was put there by
    /// somebody else (placed, teleported, scripted) and its floor is looked for again.
    at: Option<Vec3>,
    /// The height of the last fall that ended, metres.
    last_fall: Option<f32>,
    /// Ticks to wait before looking for a floor again while the puppet does not move.
    wait: u8,
    /// How many moves a wall or an edge refused (diagnostics).
    refused: u32,
    /// Why the last move was refused (diagnostics).
    cause: Option<Refusal>,
    /// The horizontal normal of the wall the last move met, when it met one.
    block: Option<Vec3>,
    /// Where the last move touched that wall.
    #[serde(default)]
    touch: Option<Vec3>,
    /// Seconds since the last auto-jump.
    since_jump: f32,
    /// Seconds before a failed auto-jump test is tried again.
    climb_wait: f32,
    /// How many auto-jumps the puppet made (diagnostics).
    jumps: u32,
    /// Why the last auto-jump test failed (diagnostics).
    no_climb: Option<NoClimb>,
    /// The way down the face a fall landed on that is too steep to stand on, until this tick's step has moved the
    /// puppet along it (T09-760).
    sliding: Option<[f32; 2]>,
    /// Seconds the puppet has slid down faces since it last stood (T09-760).
    slid: f32,
    /// What a puppet that walked off a ledge carries through the air: its horizontal speed at the
    /// edge (x, z, metres per second) and the seconds it has been in the air (T09-131).
    carry: Option<[f32; 3]>,
    /// The water that holds the puppet in a swim or dive pose (T09-411).
    water: Option<Immersion>,
    /// The material and the vertical part of the normal of the floor it last stood on (T09-800).
    grip: Option<(u16, f32)>,
    /// It has come through a face from behind and still touches it, now from the front (T09-870).
    through: bool,
    /// Where what it came down into held it; it walks out of it as a thin body (T09-878, [`hull::is_shut_in`]).
    shut_in: Option<Vec3>,
}

impl Default for Ground {
    fn default() -> Self {
        Self {
            footing: Footing::Unknown,
            at: None,
            last_fall: None,
            wait: 0,
            refused: 0,
            cause: None,
            block: None,
            touch: None,
            since_jump: JUMP_COOLDOWN,
            climb_wait: 0.0,
            jumps: 0,
            no_climb: None,
            sliding: None,
            slid: 0.0,
            carry: None,
            water: None,
            grip: None,
            through: false,
            shut_in: None,
        }
    }
}

impl Ground {
    /// The horizontal unit normal of the wall the last [`Self::resolve_with`] met, `None` when it
    /// met none.
    #[must_use]
    pub fn last_block(&self) -> Option<Vec3> {
        self.block
    }

    /// Where the last [`Self::resolve_with`] touched that wall (the feelers read it:
    /// [`crate::steer`]).
    #[must_use]
    pub fn last_touch(&self) -> Option<Vec3> {
        self.touch
    }

    /// Note where a flier touched a wall in its step ([`Self::last_touch`]).
    pub(crate) fn note_touch(&mut self, touch: Option<Vec3>) {
        self.touch = touch;
    }

    /// The material and the vertical part of the unit normal of the floor under a standing puppet (T09-800);
    /// `None` when it does not stand or no floor was probed since.
    #[must_use]
    pub fn floor_contact(&self) -> Option<(PhysMaterialId, f32)> {
        match self.footing {
            Footing::Standing(_) => self.grip.map(|(m, n)| (PhysMaterialId(m), n)),
            _ => None,
        }
    }

    /// Stand on the probed `floor`.
    fn stand_on(&mut self, floor: &FloorProbe) {
        self.footing = Footing::Standing(floor.source);
        self.grip = Some((floor.material.0, floor.normal_y));
    }

    /// How the puppet stands.
    #[must_use]
    pub fn footing(&self) -> Footing {
        self.footing
    }

    /// How far the puppet has fallen when its feet are at `y`, metres; nothing for one that does not fall.
    #[must_use]
    pub fn fallen(&self, y: f32) -> f32 {
        match self.footing {
            Footing::Falling { peak, .. } => peak - y,
            _ => 0.0,
        }
    }

    /// Whether the puppet is in the air.
    #[must_use]
    pub fn is_falling(&self) -> bool {
        matches!(self.footing, Footing::Falling { .. })
    }

    /// Whether the puppet is in the fall pose (`PP_FALL`): a jump or a leap puts it there at once, an edge it walked
    /// off only after [`FALL_POSE_FROM`], so a step down or a small drop does not break its run (T09-799).
    #[must_use]
    pub fn in_fall_pose(&self) -> bool {
        self.is_falling()
            && self
                .carry
                .is_none_or(|[_, _, seconds]| seconds >= FALL_POSE_FROM)
    }

    /// Keep the share `kept` of the speed up or down: what a fluid leaves a body (T07-095).
    pub(crate) fn soak(&mut self, kept: f32) {
        if let Footing::Falling { speed, .. } | Footing::Floating { speed } = &mut self.footing {
            *speed *= kept;
        }
    }

    /// Put the puppet in the water (`Some`) or take it out, before its step (T09-411).
    pub fn set_water(&mut self, water: Option<Immersion>) {
        match (water, &mut self.footing) {
            (Some(new), Footing::Floating { speed }) => {
                // Coming up from a dive into the swimming pose stops the body, as the original's
                // mechanism swap does.
                if !new.diving && self.water.is_some_and(|w| w.diving) {
                    *speed = 0.0;
                }
            }
            (None, Footing::Floating { .. }) => {
                self.footing = Footing::Unknown;
                self.wait = 0;
            }
            _ => {}
        }
        let bed = self.water.and_then(|w| w.bed);
        self.water = water.map(|w| Immersion { bed, ..w });
    }

    /// Where a puppet in the water wants to go up or down to, after [`Self::set_water`] and before
    /// its step (T09-411, [`Immersion::drive`]).
    pub fn drive_in_water(&mut self, vertical: Option<f32>) {
        if let Some(water) = &mut self.water {
            water.drive = vertical;
        }
    }

    /// The height of the floor under a floating puppet (T09-411): where its routes are.
    #[must_use]
    pub fn bed(&self) -> Option<f32> {
        match self.footing {
            Footing::Floating { .. } => self.water.and_then(|w| w.bed),
            _ => None,
        }
    }

    /// The height of the last fall that ended in a landing, metres (a hook for the fall's
    /// consequences: the original has no fall damage of a puppet that was found).
    #[must_use]
    pub fn last_fall(&self) -> Option<f32> {
        self.last_fall
    }

    /// Why the last refused move was refused (diagnostics).
    #[must_use]
    pub fn last_refusal(&self) -> Option<Refusal> {
        self.cause
    }

    /// How many auto-jumps the puppet made so far (diagnostics, T09-134).
    #[must_use]
    pub fn jumps(&self) -> u32 {
        self.jumps
    }

    /// Why the last auto-jump test failed, if one did (diagnostics, T09-134).
    #[must_use]
    pub fn last_no_climb(&self) -> Option<NoClimb> {
        self.no_climb
    }

    /// How many moves a wall or an edge refused so far.
    #[must_use]
    pub fn refused(&self) -> u32 {
        self.refused
    }

    /// The mover's part the puppet stands on, if it stands on one (T07-061).
    #[must_use]
    pub fn platform(&self) -> Option<usize> {
        match self.footing {
            Footing::Standing(Source::Platform { part }) => Some(part),
            _ => None,
        }
    }

    /// The collider id of the door the puppet stands on, if it stands on one (T09-132).
    #[must_use]
    pub fn door(&self) -> Option<u64> {
        match self.footing {
            Footing::Standing(Source::Door { door }) => Some(door),
            _ => None,
        }
    }

    /// The platform under the puppet carried it to `to` (T07-061): it keeps its footing there, as
    /// if it had walked it (a move by anybody else makes it look for its floor again).
    pub fn carried_to(&mut self, to: Vec3) {
        if self.at.is_some() {
            self.at = Some(to);
        }
    }

    /// What the puppet stood on is gone (T09-855): a standing one looks for its floor at its next
    /// step, although it does not move.
    pub(crate) fn unsettle(&mut self) {
        if matches!(self.footing, Footing::Standing(_)) {
            self.footing = Footing::Unknown;
            self.wait = 0;
        }
    }

    /// A puppet that stands at rest where a door or a mover's part has closed on it (T09-132): the
    /// resolve leaves a standing puppet alone, so the moving collider that came into its hull was
    /// never looked at. The original's solver pushes the body out of a kinematic part and has no
    /// crush rule; here (a **stand-in**, the same one [`Self::resolve_with`] uses for a puppet
    /// that was put into a wall) the puppet is moved to the nearest place round it where the hull
    /// is free, and looks for its floor again there. `None` when it does not stand, stands free,
    /// or nothing within `PUSH_REACH` is free (it stays where it is).
    pub fn unwedge<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        hull: &Hull,
        at: Vec3,
    ) -> Option<Vec3> {
        if self.at != Some(at) || !matches!(self.footing, Footing::Standing(_)) {
            return None;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        if !Self::inside(env, limits, hull, at) {
            return None;
        }
        let free = Self::pushed_out(env, limits, hull, at);
        if free == at {
            self.wait = UNWEDGE_RETRY;
            return None;
        }
        self.footing = Footing::Unknown;
        self.wait = 0;
        self.at = Some(free);
        Some(free)
    }

    /// Whether [`Self::resolve`] has anything to do for a puppet at `at` that wants to stay
    /// there: nothing, for one that stands on a known floor where it was left.
    #[must_use]
    pub fn is_settled_at(&self, at: Vec3) -> bool {
        self.at == Some(at)
            && self.water.is_none()
            && !self.through
            && matches!(self.footing, Footing::Standing(_))
    }

    /// Where the puppet at `from` that wants to go to `to` (a move in the horizontal plane; the
    /// height of `to` is ignored) is after the step of `dt` seconds.
    /// Take off from `from` with the vertical speed `speed` (a leap): the puppet is in the air
    /// until it comes down on a floor again.
    pub fn leap(&mut self, from: Vec3, speed: f32) {
        self.footing = Footing::Falling {
            speed,
            peak: from.y,
        };
        self.carry = None;
        self.at = Some(from);
    }

    pub fn resolve<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        from: Vec3,
        to: Vec3,
        dt: f32,
    ) -> Vec3 {
        self.resolve_with(env, limits, Some(Walls::of(&Hull::STAND_IN)), from, to, dt)
    }

    /// [`Self::resolve`] with the walls stopping a puppet that is given a hull: the move is swept
    /// with `walls`' capsule ([`crate::hull::slide`]) and slides along what it meets. `None`
    /// leaves the walls out.
    pub fn resolve_with<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        walls: Option<Walls<'_>>,
        from: Vec3,
        to: Vec3,
        dt: f32,
    ) -> Vec3 {
        if self.at != Some(from) {
            // Placed, teleported or moved by a script: the floor is not the one remembered.
            self.footing = Footing::Unknown;
            self.wait = 0;
            self.sliding = None;
            self.slid = 0.0;
            self.shut_in = None;
        }
        // T09-878: one that walks out of what it came down into is thin, and in it, until it is away. In the air
        // it is as wide as ever: a thin one would jump into places narrower still.
        self.shut_in = self.shut_in.filter(|at| {
            matches!(self.footing, Footing::Standing(_))
                && walls.is_some_and(|w| (at.x - from.x).hypot(at.z - from.z) < 2.0 * w.hull.radius)
        });
        // T09-149: a hull that stands inside the level's walls (placed there, teleported, or put
        // there by a step) is pushed out first, as the original's solver does; the move then goes
        // on from there. A puppet that stands where it was left is not looked at.
        let watched = match walls {
            Some(w) if w.statics && self.shut_in.is_none() => {
                let at_rest = !self.through
                    && matches!(self.footing, Footing::Standing(_))
                    && (to.x - from.x).hypot(to.z - from.z) <= MOVE_EPSILON;
                (!at_rest).then_some(w.hull)
            }
            _ => None,
        };
        let mut from = from;
        let mut to = to;
        let mut inside_before = false;
        let inside = watched.filter(|hull| Self::inside(env, limits, hull, from));
        self.through &= inside.is_some();
        if let Some(hull) = inside.filter(|_| self.through) {
            // T09-870: half out of a wall it was behind, which now pushes it on.
            let out = Self::pushed_out(env, limits, hull, from) - from;
            to += out.clamp_length_max(COME_OUT_SPEED * dt.max(0.0));
            inside_before = true;
        } else if let Some(hull) = inside {
            let free = Self::pushed_out(env, limits, hull, from);
            inside_before = free == from;
            to += free - from;
            if free != from
                && !matches!(
                    self.footing,
                    Footing::Falling { .. } | Footing::Floating { .. }
                )
            {
                // The floor is not the one remembered where it was put.
                self.footing = Footing::Unknown;
                self.wait = 0;
            }
            from = free;
        }
        let before = *self;
        let mut result = self.step(env, limits, walls, from, to, dt);
        if let Some(hull) = watched
            && !inside_before
            && self.shut_in.is_none()
            && result != from
            && Self::inside(env, limits, hull, result)
        {
            if !Self::inside_from(env, limits, hull, from, result) {
                self.through = true;
            } else if matches!(before.footing, Footing::Falling { .. }) || self.water.is_some() {
                // A fall along a face that leans out, or onto a lip, brings the hull into it: the
                // body is slid off it at its new height (the solver's push out).
                result = Self::pushed_out(env, limits, hull, result);
            } else {
                // The walk's own floor (a step up, a slope, a lip) put the hull into a wall that
                // the swept move did not meet at the old height: the puppet stays where it was.
                *self = before;
                self.block = None;
                self.touch = None;
                self.refused += 1;
                self.cause = Some(Refusal::Wall);
                result = from;
            }
        }
        self.at = Some(result);
        result
    }

    /// A sloped barrier field holds the puppet at `at`, above the place the last resolve left it at (T09-898): it stands there as
    /// on any floor, unless it is jumping off.
    pub(crate) fn held_by_field(&mut self, at: Vec3) {
        self.at = Some(at);
        if !matches!(self.footing, Footing::Falling { speed, .. } if speed > 0.0) {
            self.footing = Footing::Standing(Source::Collision);
            self.carry = None;
            self.sliding = None;
        }
    }

    /// Whether the hull's upper part at `at` stands in the level's static collision or in a prop
    /// or a door more than 2 cm ([`hull::overlaps`]).
    fn inside<S: SpatialQuery + ?Sized>(
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        hull: &Hull,
        at: Vec3,
    ) -> bool {
        Self::inside_from(env, limits, hull, at, at)
    }

    /// [`Self::inside`] for a hull that a step from `from` has brought to `at`, without the faces
    /// it came out through from behind ([`hull::overlaps_from`]).
    fn inside_from<S: SpatialQuery + ?Sized>(
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        hull: &Hull,
        from: Vec3,
        at: Vec3,
    ) -> bool {
        hull::overlaps_from(
            env.physics,
            hull,
            limits.climb(env.gravity),
            hull::MIN_BAND,
            from,
            at,
            INSIDE_SHRINK,
        ) == Some(true)
    }

    /// The nearest place round `at`, where the hull stands inside the walls, where it does not
    /// (**stand-in** for the solver's push out of a wall: the original's body is moved out
    /// along the contact normals; here rings of growing radius, 16 directions each, are tried, and
    /// the puppet is left where it is when nothing within [`PUSH_REACH`] is clear). A place it
    /// would be pushed to through the front of a face is taken only when there is no other (T09-870).
    fn pushed_out<S: SpatialQuery + ?Sized>(
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        hull: &Hull,
        at: Vec3,
    ) -> Vec3 {
        let rings = (PUSH_REACH.max(hull.radius) / PUSH_STEP).ceil() as u32;
        let middle = Vec3::Y * (0.5 * (hull.bottom + hull.top));
        let filter = QueryFilter {
            front_only: true,
            ..hull::filter_of(hull, at, true)
        };
        let mut past_a_face = None;
        for ring in 1..=rings {
            let distance = ring as f32 * PUSH_STEP;
            for direction in 0..PUSH_DIRECTIONS {
                let angle = direction as f32 * std::f32::consts::TAU / PUSH_DIRECTIONS as f32;
                let candidate = at + Vec3::new(angle.cos(), 0.0, angle.sin()) * distance;
                if Self::inside(env, limits, hull, candidate) {
                    continue;
                }
                let way = candidate - at;
                let open = Ray::new(at + middle, way)
                    .is_none_or(|ray| env.physics.raycast(&ray, distance, &filter).is_none());
                if open {
                    return candidate;
                }
                past_a_face = past_a_face.or(Some(candidate));
            }
        }
        past_a_face.unwrap_or(at)
    }

    fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        walls: Option<Walls<'_>>,
        from: Vec3,
        to: Vec3,
        dt: f32,
    ) -> Vec3 {
        self.block = None;
        self.touch = None;
        if dt.is_finite() && dt > 0.0 {
            self.since_jump = (self.since_jump + dt).min(JUMP_COOLDOWN);
            self.climb_wait = (self.climb_wait - dt).max(0.0);
        }
        let mut flat = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
        if !flat.is_finite() {
            return from;
        }
        if let Some(water) = self.water {
            return self.float(env, limits, walls, from, flat, water, dt);
        }
        flat = self.in_the_air(flat, limits, dt);
        let moved = flat.length() > MOVE_EPSILON;
        let standing = matches!(self.footing, Footing::Standing(_));
        if !moved && standing {
            return from;
        }
        if !moved && matches!(self.footing, Footing::Unknown) && self.wait > 0 {
            self.wait -= 1;
            return from;
        }
        if moved && let Some(Walls { hull, statics }) = walls {
            flat = self.clip(env, hull, statics, limits, from, flat);
            if matches!(self.footing, Footing::Standing(_)) && flat.length() <= MOVE_EPSILON {
                // Stopped dead by a wall: it stands where it is.
                return from;
            }
        }
        let target = Vec3::new(from.x + flat.x, from.y, from.z + flat.z);
        match self.footing {
            Footing::Falling { speed, peak } => {
                let before = *self;
                let landed = self.fall(env, limits, from, target, (speed, peak), dt);
                // A step in the air that would put the hull inside a wall (a jump over the low part
                // of a face into a niche under a higher one, a fall past a ledge's lip) goes
                // straight up or down instead (**stand-in** for the solver pushing the body out).
                let overlaps = |at: Vec3| {
                    walls.is_some_and(|w| Self::inside_from(env, limits, w.hull, from, at))
                };
                let inside = moved
                    && (landed.x != from.x || landed.z != from.z)
                    && overlaps(landed)
                    && !overlaps(from);
                let landed = if inside {
                    *self = before;
                    let below = Vec3::new(from.x, target.y, from.z);
                    self.fall(env, limits, from, below, (speed, peak), dt)
                } else if let (Some(w), Footing::Falling { peak, .. }) = (walls, self.footing)
                    && landed.y > from.y
                {
                    // Going up (a jump): the hull stops under what is over it.
                    self.rise_under(env, w.hull, limits, from, landed, peak)
                } else {
                    landed
                };
                match self.sliding.take() {
                    // T09-760: the face it landed on is too steep to stand on.
                    Some(lean) => self.slide(env, limits, landed, lean, dt, overlaps),
                    None => landed,
                }
            }
            Footing::Standing(_) | Footing::Unknown | Footing::Floating { .. } => {
                self.walk(env, limits, from, target, dt)
            }
        }
    }

    /// One tick in the water (T09-411, [`Immersion`]): the move `flat` over the ground, the
    /// lift's move up or down, and the floor under the new place as the lowest it goes.
    #[allow(clippy::too_many_arguments)]
    fn float<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        walls: Option<Walls<'_>>,
        from: Vec3,
        mut flat: Vec3,
        water: Immersion,
        dt: f32,
    ) -> Vec3 {
        if flat.length() > MOVE_EPSILON
            && let Some(Walls { hull, statics }) = walls
        {
            flat = self.clip(env, hull, statics, limits, from, flat);
        }
        let mut speed = match self.footing {
            Footing::Floating { speed } | Footing::Falling { speed, .. } => speed,
            Footing::Standing(_) | Footing::Unknown => 0.0,
        };
        self.carry = None;
        self.sliding = None;
        self.slid = 0.0;
        if dt.is_finite() && dt > 0.0 {
            // The fluid slows first and the drive makes up for it, as the original's contact comes
            // before its solver.
            if water.ratio > 0.0 {
                speed *= crate::fluids::damping_over(water.damping, dt);
            }
            // A diver is driven up or down; a swimmer only when it goes down, and then its drive
            // is in the lift's place, as the player's is.
            let driven = if water.diving {
                Some(water.drive.unwrap_or(water.rise))
            } else {
                water.drive.filter(|&v| v < 0.0)
            };
            if let Some(wanted) = driven {
                let change = water.acceleration * dt;
                speed += (wanted - speed).clamp(-change, change);
            }
            if water.diving {
                speed += buoyancy_lift(env.gravity, water.ratio, water.density, true) * dt;
            } else if driven.is_none() {
                speed += buoyancy_lift(env.gravity, water.ratio, water.density, false) * dt;
            }
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let mut at = Vec3::new(from.x + flat.x, from.y + speed * dt, from.z + flat.z);
        if at.y > from.y
            && let Some(walls) = walls
            && let Some(under) = Self::ceiling(env, walls.hull, limits, from, at)
        {
            at.y = under;
            speed = 0.0;
        }
        let allowance = SNAP_DROP + flat.length();
        let up = limits.step_up.min(allowance + hull::RIDE);
        let window = Window {
            top: from.y + up,
            depth: up + SEARCH_DEPTH,
            feet: from.y,
            rise: allowance,
            trust_mesh: true,
            solid_tops: false,
        };
        let floor = env.floor(at.x, at.z, &window);
        if let Some(water) = &mut self.water {
            water.bed = floor.as_ref().map(|f| f.y);
        }
        match floor {
            Some(floor) if floor.y >= at.y => {
                at.y = floor.y;
                self.stand_on(&floor);
            }
            _ => self.footing = Footing::Floating { speed },
        }
        at
    }

    /// A puppet that landed on a face too steep to stand on (T09-760) goes down it: a small move along the face's
    /// lean, put on the face again where that leads (it rests on the face while it slides, it does not fall from
    /// step to step). It stands where the face is one it can stand on, falls where the face ends, and when the hull
    /// would not be free where it leads (`blocked`: a wall, a pocket at the foot of the face) it cannot go on: it
    /// stands where it is.
    fn slide<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        at: Vec3,
        lean: [f32; 2],
        dt: f32,
        blocked: impl Fn(Vec3) -> bool,
    ) -> Vec3 {
        let step = SLIDE_SPEED * dt;
        let to = Vec3::new(at.x + lean[0] * step, at.y, at.z + lean[1] * step);
        if blocked(to) {
            self.footing = Footing::Standing(Source::Collision);
            self.slid = 0.0;
            return at;
        }
        // The face where the puppet goes: at most as far under the old height as the face drops over the step.
        let drop = (step * SLIDE_FOLLOW).min(1.0) + FALL_LIFT;
        let window = Window {
            top: at.y + FALL_LIFT,
            depth: drop + FALL_LIFT,
            feet: at.y,
            rise: FALL_LIFT,
            trust_mesh: false,
            solid_tops: true,
        };
        match env.floor(to.x, to.z, &window) {
            Some(floor) if floor.source == Source::Collision => {
                if floor.normal_y >= limits.slide_cos(env.gravity) {
                    // Down at a face it can stand on: it has landed.
                    self.stand_on(&floor);
                    self.slid = 0.0;
                }
                Vec3::new(to.x, floor.y, to.z)
            }
            // The face ends: the puppet is in the air again, from where it is.
            _ => to,
        }
    }

    /// `flat`, the move the mover asked for, after the level's walls: the hull's upper band, then
    /// its lower band along what is left; a face of the static level that a standing puppet
    /// touches is climbed by the auto-jump when the original's would ([`Self::auto_jump`]),
    /// else it is a wall.
    fn clip<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        hull: &Hull,
        statics: bool,
        limits: &Limits,
        from: Vec3,
        flat: Vec3,
    ) -> Vec3 {
        let climb = limits.climb(env.gravity);
        let squeezed = || hull::slide_squeezed(env.physics, hull, climb, from, flat, statics);
        // T09-878: out of what it came down into it goes as a thin body ([`hull::slide_squeezed`]).
        let (mut upper, mut lower) = match self.shut_in {
            Some(_) => squeezed(),
            None => {
                let upper = hull::slide(env.physics, hull, climb, from, flat, statics);
                let lower = hull::slide_low(env.physics, hull, climb, from, upper.delta, statics);
                (upper, lower)
            }
        };
        if self.shut_in.is_none()
            && matches!(self.footing, Footing::Standing(_))
            && (upper.blocked || lower.blocked)
            && lower.delta.length() < HELD * flat.length()
            && hull::is_shut_in(env.physics, hull, climb, from, flat, statics)
        {
            self.shut_in = Some(from);
            (upper, lower) = squeezed();
        }
        if !upper.blocked && !lower.blocked {
            return lower.delta;
        }
        if matches!(self.footing, Footing::Standing(_))
            && self.since_jump >= JUMP_COOLDOWN
            && self.climb_wait <= 0.0
        {
            // The face touched: the lower band's, else the upper one's; the static level, a
            // mover's part, a door, or scenery that can break (T09-898: the rocks of `2_5`'s hollow log): the
            // original's auto-jump leaves props alone, and nothing else.
            let touched = [lower, upper].into_iter().find(|s| s.blocked);
            let solid = |s: &hull::Slide| {
                s.contact_solid
                    || s.collider.is_some_and(|c| {
                        env.doors.binary_search(&c).is_ok() || env.part_of(ColliderId(c)).is_some()
                    })
            };
            if touched.is_some_and(|s| !solid(&s)) {
                self.no_climb = Some(NoClimb::NotStatic);
            }
            if let Some(contact) = touched.filter(solid).and_then(|s| s.contact) {
                match self.auto_jump(env, limits, hull.bottom, from, flat, contact) {
                    Ok(speed) => {
                        self.footing = Footing::Falling {
                            speed,
                            peak: from.y,
                        };
                        self.since_jump = 0.0;
                        self.jumps += 1;
                        return lower.delta;
                    }
                    Err(why) => {
                        self.no_climb = why;
                        self.climb_wait = CLIMB_RETRY;
                    }
                }
            }
        }
        self.refused += 1;
        self.cause = Some(Refusal::Wall);
        let met = if upper.blocked { upper } else { lower };
        self.block = met.normal;
        self.touch = met.contact;
        lower.delta
    }

    /// The original's auto-jump (T09-134, read in the decompiled game code): a standing puppet
    /// that walks into a face of the level it touched at `contact` jumps when a ray straight up
    /// from its feet as long as its full jump's height, a ray from there towards the face
    /// [`JUMP_LOOK_AHEAD`] times as far as the face, and a ray down from there as long as the
    /// jump's height find: nothing, nothing, and either nothing (a full jump: the ground beyond is
    /// lower) or a top no steeper than its jump slope at least [`JUMP_LEAST`] over its feet (a
    /// jump that reaches that top, times [`JUMP_OVERSHOOT`]). A wall taller than the jump, a
    /// ceiling over the puppet, a fence thinner than about half the puppet's radius (the ray down
    /// lands beyond it, on the ground the puppet stands on) give no jump. Returns the speed of the
    /// jump.
    fn auto_jump<S: SpatialQuery + ?Sized>(
        &self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        bottom: f32,
        from: Vec3,
        flat: Vec3,
        contact: Vec3,
    ) -> Result<f32, Option<NoClimb>> {
        let towards = Vec3::new(contact.x - from.x, 0.0, contact.z - from.z);
        let distance = towards.length();
        let direction = towards.try_normalize().ok_or(None)?;
        // The face is ahead of the move.
        if flat.try_normalize().ok_or(None)?.dot(direction) < JUMP_LEAST || limits.jump <= 0.0 {
            return Err(None);
        }
        let height = limits.climb(env.gravity);
        let gravity = env.gravity.max(1.0);
        let filter = QueryFilter {
            mask: ss2_physics::spatial::Layers(!hull::PUPPET_LAYER.0),
            // As the original's rays: through a face from behind (T09-870).
            front_only: true,
            ..QueryFilter::default()
        };
        let feet = from + Vec3::Y * JUMP_RAY_LIFT;
        let clear = |origin: Vec3, direction: Vec3, length: f32| {
            Ray::new(origin, direction)
                .is_none_or(|ray| env.physics.raycast(&ray, length, &filter).is_none())
        };
        if !clear(feet, Vec3::Y, height) {
            return Err(Some(NoClimb::Ceiling));
        }
        let up = feet + Vec3::Y * height;
        let reach = distance * JUMP_LOOK_AHEAD;
        if !clear(up, direction, reach) {
            return Err(Some(NoClimb::TooTall));
        }
        let over = up + direction * reach;
        // T09-148: the original's ray down ends at the puppet's origin. A hull that reaches
        // below the origin (`bottom` under 0) holds it that far over the floor, less the depth
        // the contact lets it sink, so there the ray stops short of the floor.
        let over_floor = -bottom - CONTACT_DEPTH;
        let down = if over_floor > 0.0 {
            height + JUMP_RAY_LIFT - over_floor
        } else {
            height + 2.0 * JUMP_RAY_LIFT
        };
        let Some(hit) =
            Ray::new(over, Vec3::NEG_Y).and_then(|ray| env.physics.raycast(&ray, down, &filter))
        else {
            return Ok(limits.jump);
        };
        if hit.normal.y < limits.jump_slope_cos {
            return Err(Some(NoClimb::Steep));
        }
        let top = (height + JUMP_RAY_LIFT - hit.distance).clamp(0.0, height);
        if top < JUMP_LEAST {
            return Err(Some(NoClimb::NoTop));
        }
        let share = ((2.0 * gravity * top).sqrt() / limits.jump * JUMP_OVERSHOOT).clamp(0.0, 1.0);
        Ok(limits.jump * share)
    }

    /// A move of a puppet on the ground or of one that has no floor yet.
    fn walk<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        from: Vec3,
        target: Vec3,
        dt: f32,
    ) -> Vec3 {
        let step = Vec3::new(target.x - from.x, 0.0, target.z - from.z).length();
        let standing = matches!(self.footing, Footing::Standing(_));
        let allowance = SNAP_DROP + step;
        let reach_down = if standing {
            limits.walk_off() + allowance
        } else {
            SEARCH_DEPTH
        };
        // T09-622: a puppet that stands on a floor looks for the next one only as high over its
        // feet as a walk can climb: what its round bottom rides over ([`hull::RIDE`]) plus the
        // slope of the move (a ramp or a stair of the allowance's slope), not from its whole
        // step-up height. The original has no step-up (module docs): a face higher than the ride
        // is climbed by the auto-jump or not at all. A probe from 10 m up (the neanderthals'
        // number) found the upper side of a walkway, a lintel, a door frame or a roof slab over
        // the puppet's head and stood it there, one probe at a time: the neanderthals of
        // `1_6_inside_temple` climbed the temple's door frames and its roof, and the fight that
        // waits for all of them never ended. A puppet with no floor yet (just placed) keeps the
        // whole step-up.
        let up = if standing {
            limits.step_up.min(allowance + hull::RIDE)
        } else {
            limits.step_up
        };
        let window = Window {
            top: from.y + up,
            depth: up + reach_down,
            feet: from.y,
            rise: allowance,
            trust_mesh: true,
            solid_tops: false,
        };
        let on_collision = matches!(
            self.footing,
            Footing::Standing(Source::Collision | Source::Platform { .. } | Source::Door { .. })
        ) && step > MOVE_EPSILON;
        // T09-870: past an edge deeper than that there is only the collision, however far down.
        let floor = env.floor(target.x, target.z, &window).or_else(|| {
            let below = Window {
                depth: up + SEARCH_DEPTH,
                trust_mesh: false,
                ..window
            };
            on_collision.then(|| env.floor(target.x, target.z, &below))?
        });
        match floor {
            Some(floor) if from.y - floor.y <= allowance => {
                self.stand_on(&floor);
                return Vec3::new(target.x, floor.y, target.z);
            }
            // A drop deeper than the stairs': it falls, from however high (T09-870).
            Some(_) => {}
            None if on_collision && limits.huge => {
                self.refused += 1;
                self.cause = Some(Refusal::Hole);
                return from;
            }
            // No floor at all, and a puppet that stood on collision: over a crack it goes on, over the
            // rim of the level it falls (T09-876).
            None if on_collision => {
                let on = Vec3::new(target.x - from.x, 0.0, target.z - from.z) * (CRACK / step);
                let ahead = Window {
                    trust_mesh: false,
                    ..window
                };
                if env
                    .floor(target.x + on.x, target.z + on.z, &ahead)
                    .is_some()
                {
                    return Vec3::new(target.x, from.y, target.z);
                }
                let legs = Window {
                    top: from.y + limits.climb(env.gravity),
                    depth: limits.climb(env.gravity),
                    ..ahead
                };
                if let Some(floor) = env.floor(target.x, target.z, &legs) {
                    self.stand_on(&floor);
                    return Vec3::new(target.x, floor.y, target.z);
                }
            }
            // One with no known floor goes on at its height.
            None => {
                self.footing = Footing::Unknown;
                self.wait = LOOK_AGAIN_TICKS;
                return target;
            }
        }
        self.footing = Footing::Falling {
            speed: 0.0,
            peak: from.y,
        };
        if standing && dt.is_finite() && dt > 0.0 {
            // T09-131: it leaves the edge at the pace it walked.
            self.carry = Some([(target.x - from.x) / dt, (target.z - from.z) / dt, 0.0]);
        }
        self.fall(env, limits, from, target, (0.0, from.y), dt)
    }

    /// The horizontal move of a step in the air (T09-131): a puppet that walked off a ledge has
    /// no force to steer or brake with (its motion joint's limits are 0 in the air), so it goes on
    /// at the pace it left the edge, except in the window the original's air control opens (it
    /// has been pushing for 0.2 s and the window of 0.5 s since it left the floor is not over),
    /// when it steers and brakes with the control factor's share of its forces (T09-799). A jump or a leap has its own
    /// horizontal move.
    fn in_the_air(&mut self, wish: Vec3, limits: &Limits, dt: f32) -> Vec3 {
        let Footing::Falling { .. } = self.footing else {
            self.carry = None;
            return wish;
        };
        let Some(carry) = &mut self.carry else {
            return wish;
        };
        if !(dt.is_finite() && dt > 0.0) {
            return Vec3::ZERO;
        }
        let age = carry[2];
        carry[2] += dt;
        if (AIR_CONTROL_FROM..=AIR_CONTROL_UNTIL).contains(&age) {
            let force = if wish.length() > MOVE_EPSILON {
                limits.drive
            } else {
                limits.brake
            };
            let was = Vec3::new(carry[0], 0.0, carry[1]);
            let most = (AIR_CONTROL_FACTOR * force * dt).max(0.0);
            let now = was + (wish / dt - was).clamp_length_max(most);
            [carry[0], carry[1]] = [now.x, now.z];
        }
        Vec3::new(carry[0] * dt, 0.0, carry[1] * dt)
    }

    /// A puppet rising from `from` to `to` (a jump) with `hull`: the move up is swept with the
    /// hull's upper capsule and stops under a ceiling, where the jump's speed is lost.
    fn rise_under<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        hull: &Hull,
        limits: &Limits,
        from: Vec3,
        to: Vec3,
        peak: f32,
    ) -> Vec3 {
        match Self::ceiling(env, hull, limits, from, to) {
            Some(under) => {
                self.footing = Footing::Falling { speed: 0.0, peak };
                Vec3::new(to.x, under, to.z)
            }
            None => to,
        }
    }

    /// The height a puppet rising from `from` to `to` gets to when a ceiling is in the way.
    fn ceiling<S: SpatialQuery + ?Sized>(
        env: &GroundEnv<'_, S>,
        hull: &Hull,
        limits: &Limits,
        from: Vec3,
        to: Vec3,
    ) -> Option<f32> {
        let (centre, half_height, radius) = hull.probe(
            Vec3::new(to.x, from.y, to.z),
            limits.climb(env.gravity),
            f32::MAX,
        );
        let up = to.y - from.y;
        let filter = hull::filter_of(hull, Vec3::new(to.x, from.y, to.z), true);
        let cast = env.physics.shapecast(
            &ss2_physics::query::Shape::Capsule {
                half_height,
                radius,
            },
            centre,
            Vec3::Y * up,
            &filter,
        );
        match cast {
            Ok(Some(hit)) if !hit.started_overlapping && hit.normal.y < -0.5 => {
                Some(from.y + (hit.distance - hull::SKIN).max(0.0))
            }
            _ => None,
        }
    }

    /// One tick of a fall: gravity, then the floor the puppet reaches, if any.
    fn fall<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        from: Vec3,
        target: Vec3,
        (speed, peak): (f32, f32),
        dt: f32,
    ) -> Vec3 {
        let speed = speed - env.gravity * dt;
        let y = from.y + speed * dt;
        // T09-681: feet that are inside a mover's part (a box of detached scenery) stand on its top.
        if speed <= 0.0
            && let Some(floor) =
                env.part_top_over(target.x, target.z, from.y, limits.climb(env.gravity))
        {
            self.last_fall = Some((peak - floor.y).max(0.0));
            self.stand_on(&floor);
            self.slid = 0.0;
            return Vec3::new(target.x, floor.y, target.z);
        }
        // The floor between the puppet's old height and its new one: a puppet in the air lands,
        // it does not climb (a balcony above it is not a step). A slope that rises under the
        // move meets the feet that far higher (T09-180): a puppet that leaps or falls along a
        // ramp, rising less than the ramp does, would end its step under a single sheet of the
        // collision and, with nothing in its window, go through it for good. What the move's own
        // length climbs a surface of the walkable slope is therefore a landing too.
        let along = Vec3::new(target.x - from.x, 0.0, target.z - from.z).length();
        let lift = FALL_LIFT + along;
        let window = Window {
            top: from.y + lift,
            depth: lift + from.y - y,
            feet: from.y,
            rise: lift,
            trust_mesh: false,
            solid_tops: true,
        };
        if let Some(floor) = env.floor(target.x, target.z, &window)
            && floor.y >= y - f32::EPSILON
        {
            // T09-760: a face steeper than the motor's brake holds is no place to stand: a living puppet's body has
            // no friction, so it rests on the face for this tick and `step` carries it down along it.
            let lean = f32::hypot(floor.lean[0], floor.lean[1]);
            if floor.source == Source::Collision
                && floor.normal_y < limits.slide_cos(env.gravity)
                && lean > f32::EPSILON
                && self.slid < SLIDE_GIVE_UP
            {
                self.slid += dt;
                self.sliding = Some([floor.lean[0] / lean, floor.lean[1] / lean]);
                self.footing = Footing::Falling { speed: 0.0, peak };
                return Vec3::new(target.x, floor.y, target.z);
            }
            self.last_fall = Some((peak - floor.y).max(0.0));
            self.stand_on(&floor);
            self.slid = 0.0;
            return Vec3::new(target.x, floor.y, target.z);
        }
        if peak - y > FALL_GIVE_UP {
            self.footing = Footing::Unknown;
            self.wait = LOOK_AGAIN_TICKS;
            return Vec3::new(target.x, from.y, target.z);
        }
        self.footing = Footing::Falling { speed, peak };
        Vec3::new(target.x, y, target.z)
    }
}

#[cfg(test)]
#[path = "ground_tests.rs"]
mod tests;
