//! A free body (roadmap T09-115): what drops a pickup to the floor and carries a thrown item or
//! a thrown puppet.
//!
//! **What the original does.** A free item has a mechanism of its own from its model: one body
//! that moves but does not turn (three degrees of freedom), with the model's pickup hull on it (a
//! ball 2 m across whose centre is 1 m above the item's origin for every class item), a friction
//! and a bounce multiplier of 1, in the collision category `item`, or `item_no_gravity` with the
//! body's gravity switched off when the record's `en_bNoGravity` is set (`docs/re/item-classes.md`
//! section 3, read in full; the bodies of the placed items are in the level files). The placed
//! items' bodies are active when the level starts, so every one with gravity falls from where the
//! editor put it until the level's collision stops it; a spawner's launcher sets the body's
//! velocity (`docs/re/spawner-spawn-side.md` section 9). A spawned puppet gets the same call on
//! its own body: nothing else changes in it, so it is a live, shootable puppet with a thinking
//! brain while it flies (the shipped `Demo_0001` shows a thrown `Lizard` rise 1.9 m under the
//! level's 30 m/s² and begin to run before it is down). [`crate::entities`]'s flights carry it
//! with this body until it first touches a floor.
//!
//! **What this is.** There is no rigid-body solver here, so this is a kinematic stand-in for one
//! body: gravity (integrated exactly for a constant pull, so an arc does not depend on the tick
//! length), the hull swept against everything but the puppets (a character passes through an item
//! and only touches it), and at a contact the velocity into the surface removed together with a
//! friction impulse of the friction multiplier times it.
//!
//! **Stand-ins, labelled.**
//!
//! - The friction coefficient is [`FRICTION`] (the body's multiplier; the surfaces' own friction
//!   was not measured), so an item rests on a slope of up to 45 degrees and slides off a steeper
//!   one.
//! - Nothing bounces (the surfaces' restitution was not measured).
//! - An item with gravity that has nothing at all under it stays where it is: the original would
//!   let it fall out of the world, and here such a place is more likely a gap in the collision.
//!   One that is thrown and falls [`FALL_GIVE_UP`] below where it started is put back there.
//! - Items do not collide with each other.
//! - A mover's part collides as a box round its model (a prop collides as its mechanism's hulls,
//!   [`crate::prop_hulls`]). An item made well inside a moving collider stays there until that
//!   thing is gone, where the original's item would lie on the model's own hull in it.
//! - A body that cannot be moved out of what it is in rests where it was before the step.
//! - In water (T07-064, [`Wet`]) a body is lifted by the fluid and slowed by a drag of its own: the
//!   solver's fluid force was not read, so the lift is Archimedes' (the fluid's density over the body's, times the
//!   fraction under) and the drag a stand-in.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, QueryFilter, Shape, SpatialQuery};
use ss2_physics::spatial::Layers;

use crate::hull::{Hull, PUPPET_LAYER};

/// What water does to a body for one step (T07-064): the fluid's pull on it and its drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wet {
    /// The fluid's lift as a multiple of the pull of gravity: the fluid's density over the body's,
    /// times the fraction of the body under (0 out of water). Over 1 the body rises.
    pub lift: f32,
    /// The drag on the body's velocity, per second (0 out of water). **Stand-in**: the original's
    /// is the solver's.
    pub drag: f32,
    /// The drag that grows with the speed, per metre: the body's velocity loses `quadratic` times its speed
    /// per second (0 out of water). **Stand-in** as well.
    pub quadratic: f32,
}

impl Wet {
    /// Out of water.
    pub const DRY: Self = Self {
        lift: 0.0,
        drag: 0.0,
        quadratic: 0.0,
    };
}

/// The friction coefficient of a contact (module docs).
pub const FRICTION: f32 = 1.0;
/// A surface whose normal is at least this upright holds an item at rest (the cosine of the
/// steepest slope a friction of [`FRICTION`] holds).
pub const SUPPORT_COS: f32 = 0.707;
/// An item on a supporting surface that is slower than this rests, metres per second.
pub const REST_SPEED: f32 = 0.05;
/// A body stops this far from what it met, metres.
pub const SKIN: f32 = 0.005;
/// A body that falls this far below where it started is put back there, metres.
pub const FALL_GIVE_UP: f32 = 1_000.0;
/// The ground search of `en_bAutoFallDown` starts this far above the spawn, metres
/// (`spawner-spawn-side.md` section 9 rule 8).
pub const AUTO_FALL_LIFT: f32 = 0.1;
/// The longest step the body is moved by at once, seconds.
const SUBSTEP: f32 = 1.0 / 60.0;
/// A body in water takes this many substeps where one on land takes one.
const WET_SUBSTEPS: f32 = 4.0;
/// The most substeps one call makes (a longer call moves the body less far).
const MAX_SUBSTEPS: u32 = 30;
/// Contacts one substep slides along.
const MAX_CONTACTS: u32 = 4;
/// A body that starts inside something is moved out in steps of this, metres.
const PUSH_OUT: f32 = 0.1;
/// How many such steps one substep takes before the body is given up as stuck.
const MAX_PUSHES: u32 = 60;
/// A body is inside a moving collider when this much less than its hull still overlaps it,
/// metres.
const INSIDE: f32 = 0.1;
/// A body that has stayed within [`WEDGED_ROOM`] of one spot for this long without finding a
/// support (wedged between steep faces) rests where it is, seconds.
const WEDGED_SECONDS: f32 = 1.0;
/// See [`WEDGED_SECONDS`], metres.
const WEDGED_ROOM: f32 = 0.3;

/// What the queries of an item's body see: everything but the puppets.
#[must_use]
pub fn solid_filter() -> QueryFilter {
    QueryFilter {
        mask: Layers(!PUPPET_LAYER.0),
        ..QueryFilter::default()
    }
}

/// The ground under a spawn of `en_bAutoFallDown`: the first solid thing a ray from
/// [`AUTO_FALL_LIFT`] above `at` straight down meets; `None` leaves the spawn where it is.
#[must_use]
pub fn auto_fall_position<S: SpatialQuery + ?Sized>(physics: &S, at: Vec3) -> Option<Vec3> {
    let ray = Ray::new(at + Vec3::Y * AUTO_FALL_LIFT, Vec3::NEG_Y)?;
    physics
        .raycast(&ray, FALL_GIVE_UP, &solid_filter())
        .map(|hit| hit.point)
}

/// What the body is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// It stays where it is for good: no gravity and nothing threw it.
    Still,
    /// It has not been looked at yet: it falls, if there is anything to fall to.
    Loose,
    /// It is moving.
    Moving,
    /// It was made inside the box of a moving collider and stays while that is there.
    Held(ColliderId),
    /// It lies on something; `on_moving`: on a door, a mover or a prop, which may leave it.
    Resting {
        /// The support is not part of the level's static collision.
        on_moving: bool,
    },
}

/// One free body (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeBody {
    motion: Motion,
    velocity: Vec3,
    /// The origin it started from.
    home: Vec3,
    /// The spawn asked for the ground search of `en_bAutoFallDown` before anything else.
    auto_fall: bool,
    /// It has met a surface that holds it since it started.
    touched_floor: bool,
    /// The collider that is the body's own (a prop's), which its sweeps pass through.
    own: Option<ColliderId>,
    /// The spot it has stayed near ([`WEDGED_ROOM`]) and for how long.
    near: Vec3,
    wedged: f32,
}

impl FreeBody {
    /// The body of an item or a puppet placed or made at `at`.
    #[must_use]
    pub fn new(at: Vec3, no_gravity: bool) -> Self {
        Self {
            motion: if no_gravity {
                Motion::Still
            } else {
                Motion::Loose
            },
            velocity: Vec3::ZERO,
            home: at,
            auto_fall: false,
            touched_floor: false,
            own: None,
            near: at,
            wedged: 0.0,
        }
    }

    /// The body of something that has a collider of its own among the moving ones.
    #[must_use]
    pub fn with_own_collider(mut self, own: ColliderId) -> Self {
        self.own = Some(own);
        self
    }

    fn filter(&self) -> QueryFilter {
        QueryFilter {
            exclude: self.own,
            ..solid_filter()
        }
    }

    /// What a spawner does to a new item: the ground search when `auto_fall` is set, then the
    /// launcher's `velocity` (zero without one).
    pub fn launch(&mut self, velocity: Vec3, auto_fall: bool) {
        self.auto_fall = auto_fall;
        if velocity.is_finite() && velocity != Vec3::ZERO {
            self.velocity = velocity;
            self.motion = Motion::Moving;
        }
    }

    /// A push of `by` metres per second on top of how it moves (T07-068: a hit's impulse over its
    /// mass, or the walking player): it wakes and moves, whatever it was doing.
    pub fn kick(&mut self, by: Vec3) {
        if by.is_finite() && by != Vec3::ZERO {
            self.velocity += by;
            self.motion = Motion::Moving;
        }
    }

    /// What the body is doing.
    #[must_use]
    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// Whether it has met a surface that holds it since it started.
    #[must_use]
    pub fn has_touched_floor(&self) -> bool {
        self.touched_floor
    }

    /// Its velocity, metres per second.
    #[must_use]
    pub fn velocity(&self) -> Vec3 {
        self.velocity
    }

    /// Whether [`Self::step`] has anything to do.
    #[must_use]
    pub fn is_awake(&self) -> bool {
        self.auto_fall
            || matches!(
                self.motion,
                Motion::Loose
                    | Motion::Moving
                    | Motion::Held(_)
                    | Motion::Resting { on_moving: true }
            )
    }

    /// Where the item whose origin is at `origin`, with the pickup hull `hull` whose middle is
    /// `middle` away from the origin, is after `dt` seconds under a pull of `gravity` metres per
    /// second squared (`no_gravity`: none).
    #[allow(clippy::too_many_arguments)]
    pub fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        hull: &Hull,
        middle: Vec3,
        origin: Vec3,
        gravity: f32,
        no_gravity: bool,
        dt: f32,
    ) -> Vec3 {
        self.step_wet(
            physics,
            hull,
            middle,
            origin,
            gravity,
            no_gravity,
            dt,
            &|_| Wet::DRY,
        )
    }

    /// [`Self::step`] with water: `wet` says what the water is at the body's origin at the start of
    /// each substep (T07-064).
    #[allow(clippy::too_many_arguments)]
    pub fn step_wet<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        hull: &Hull,
        middle: Vec3,
        origin: Vec3,
        gravity: f32,
        no_gravity: bool,
        dt: f32,
        wet: &dyn Fn(Vec3) -> Wet,
    ) -> Vec3 {
        if !(origin.is_finite() && middle.is_finite() && dt.is_finite() && dt > 0.0) {
            return origin;
        }
        let mut origin = origin;
        if self.auto_fall {
            self.auto_fall = false;
            if let Some(ground) = auto_fall_position(physics, origin) {
                origin = ground;
                self.home = ground;
            }
        }
        let shape = shape_of(hull);
        let pull = if no_gravity { 0.0 } else { gravity.max(0.0) };
        match self.motion {
            Motion::Still => return origin,
            Motion::Held(by) => {
                if inside(physics, &shape, origin + middle, &self.filter()).contains(&by) {
                    return origin;
                }
                self.motion = Motion::Moving;
            }
            Motion::Loose => {
                if let Some(&by) = inside(physics, &shape, origin + middle, &self.filter()).first()
                {
                    self.motion = Motion::Held(by);
                    return origin;
                }
                let below = physics.shapecast(
                    &shape,
                    origin + middle,
                    Vec3::NEG_Y * FALL_GIVE_UP,
                    &self.filter(),
                );
                if !matches!(below, Ok(Some(_))) {
                    self.motion = Motion::Still;
                    return origin;
                }
                self.motion = Motion::Moving;
            }
            Motion::Resting { on_moving: false } => return origin,
            Motion::Resting { on_moving: true } => {
                let under = physics.shapecast(
                    &shape,
                    origin + middle,
                    Vec3::NEG_Y * (SKIN * 8.0),
                    &self.filter(),
                );
                if matches!(under, Ok(Some(hit)) if !hit.started_overlapping
                    && hit.normal.y >= SUPPORT_COS && hit.distance <= SKIN * 4.0)
                {
                    return origin;
                }
                self.motion = Motion::Moving;
            }
            Motion::Moving => {}
        }
        let mut left = dt;
        for _ in 0..MAX_SUBSTEPS {
            if left <= 0.0 || self.motion != Motion::Moving {
                break;
            }
            let water = wet(origin);
            // A body in water moves in finer steps: its lift is a stiff spring at the surface.
            let finest = if water.lift > 0.0 || water.drag > 0.0 {
                SUBSTEP / WET_SUBSTEPS
            } else {
                SUBSTEP
            };
            let h = left.min(finest);
            left -= h;
            // A body lifted by the water falls less, or rises.
            let lift = if water.lift.is_finite() {
                water.lift.max(0.0)
            } else {
                0.0
            };
            origin = self.substep(physics, &shape, middle, origin, pull * (1.0 - lift), h);
            if lift > 0.0 {
                // Bobbing on the water is not being wedged.
                self.wedged = 0.0;
            }
            let slow = water.drag.max(0.0) + water.quadratic.max(0.0) * self.velocity.length();
            if slow > 0.0 && slow.is_finite() {
                // (Implicit, so that a hard drag stops a body instead of throwing it back.)
                self.velocity /= 1.0 + slow * h;
            }
        }
        origin
    }

    fn substep<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        shape: &Shape,
        middle: Vec3,
        origin: Vec3,
        pull: f32,
        h: f32,
    ) -> Vec3 {
        // A negative pull is a rise (a body lighter than the water it is in).
        let acceleration = Vec3::NEG_Y * pull;
        let mut remaining = self.velocity * h + acceleration * (0.5 * h * h);
        let whole = remaining.length();
        self.velocity += acceleration * h;
        let mut centre = origin + middle;
        let mut support = None;
        let (mut contacts, mut pushes) = (0, 0);
        while remaining.length_squared() > 0.0 {
            let Ok(Some(hit)) = physics.shapecast(shape, centre, remaining, &self.filter()) else {
                centre += remaining;
                break;
            };
            let normal = hit.normal;
            self.contact(normal);
            if normal.y >= SUPPORT_COS {
                support = Some(hit.collider.is_some());
                self.touched_floor = true;
            }
            if hit.started_overlapping {
                // Move out of what it is in, then go on with the same move.
                pushes += 1;
                if pushes > MAX_PUSHES {
                    self.velocity = Vec3::ZERO;
                    self.motion = Motion::Resting { on_moving: false };
                    return origin;
                }
                centre += normal * PUSH_OUT;
                continue;
            }
            let length = remaining.length();
            let travel = hit.distance.clamp(0.0, length);
            // Stopped the skin's width out along the surface's normal, however flat the
            // approach.
            centre += remaining / length * travel + normal * SKIN;
            contacts += 1;
            if contacts >= MAX_CONTACTS || whole <= 0.0 {
                break;
            }
            // What is left of the substep, at the speed the contact left.
            remaining = self.velocity * (h * (length - travel) / whole);
        }
        let result = centre - middle;
        if (result - self.near).length() > WEDGED_ROOM {
            self.near = result;
            self.wedged = 0.0;
        } else {
            self.wedged += h;
        }
        // (A body the water lifts does not lie on the floor.)
        if let Some(on_moving) = support
            && pull >= 0.0
            && self.velocity.length() < REST_SPEED
        {
            self.velocity = Vec3::ZERO;
            self.motion = Motion::Resting { on_moving };
        } else if self.wedged >= WEDGED_SECONDS {
            self.velocity = Vec3::ZERO;
            self.motion = Motion::Resting { on_moving: false };
        }
        if self.home.y - result.y > FALL_GIVE_UP {
            self.velocity = Vec3::ZERO;
            self.motion = Motion::Still;
            return self.home;
        }
        result
    }

    /// A contact with a surface of unit `normal`: the velocity into it is removed, and friction
    /// takes up to [`FRICTION`] times as much from what runs along it.
    fn contact(&mut self, normal: Vec3) {
        let into = -self.velocity.dot(normal);
        if into <= 0.0 {
            return;
        }
        self.velocity += normal * into;
        let speed = self.velocity.length();
        if speed > 0.0 {
            self.velocity *= (speed - FRICTION * into).max(0.0) / speed;
        }
    }
}

/// The moving colliders (not puppets) well inside which a hull of `shape` at `centre` is.
fn inside<S: SpatialQuery + ?Sized>(
    physics: &S,
    shape: &Shape,
    centre: Vec3,
    filter: &QueryFilter,
) -> Vec<ColliderId> {
    let smaller = match *shape {
        Shape::Sphere { radius } => Shape::Sphere {
            radius: (radius - INSIDE).max(0.0),
        },
        Shape::Capsule {
            half_height,
            radius,
        } => Shape::Capsule {
            half_height,
            radius: (radius - INSIDE).max(0.0),
        },
        other => other,
    };
    let dynamics = QueryFilter {
        statics: false,
        ..*filter
    };
    let mut found = Vec::new();
    if physics
        .overlap(&smaller, centre, &dynamics, &mut found)
        .is_err()
    {
        return Vec::new();
    }
    found.into_iter().filter_map(|o| o.collider).collect()
}

/// The shape a body's hull is swept as.
fn shape_of(hull: &Hull) -> Shape {
    let half_height = ((hull.top - hull.bottom) * 0.5 - hull.radius).max(0.0);
    if half_height > 0.0 {
        Shape::Capsule {
            half_height,
            radius: hull.radius,
        }
    } else {
        Shape::Sphere {
            radius: hull.radius,
        }
    }
}

#[cfg(test)]
#[path = "free_body_tests.rs"]
mod tests;
