//! The hanging platforms as a hinged body (T09-145, T09-146), parts of it **stand-ins**,
//! and for a prop hung from a fixed point that a boss walks into ([`Pendulum`], T09-267).
//!
//! **What the data and the original say.** `Platform_01.mdl` (the campaign's hanging platforms) is a
//! fixed bracket and a slab, a dynamic body on a hinge with limits of 0 to 90 degrees and no motor
//! or spring. The records have it not active at level start, so the original's body sleeps level
//! until something wakes it. A shot that meets a hull with a body gives the body an impulse at
//! the hit point, which wakes it and everything joined to it (read in the decompiled game and
//! engine code, **medium**: nothing was run). Awake, gravity turns the slab down about its hinge.
//! In the campaign each is also propped up from below its free end by a stick, a breakable prop
//! with a body of its own, tied to it by a ball joint of the level; one platform is instead tied
//! to the world by two such joints, and three are driven by motor entities of the level.
//!
//! **What this module does instead.** No solver and no contacts: the slab is the one body, with
//! the one degree of freedom the hinge leaves it.
//!
//! - A platform that the level neither ties to the world nor drives is **released** by any hit that
//!   damages its slab, by any hit on its stick and by the stick breaking.
//! - A released slab turns about the hinge under the level's gravity ([`Swing`]) between level
//!   and the hinge's limit, and stops at either without bouncing; no friction in the hinge. Both are
//!   the original's (T09-146): its limit only takes away the speed into the stop, and its joint friction
//!   (`phy_fJointFriction`) is 0.
//! - A hit on the slab passes it its impulse ([`Swing::kick`]): the moment about the hinge over
//!   the slab's inertia, the mass being the mechanism template's (T09-146). A hit on the stick
//!   only lets it go.
//! - A stick that is still whole swings with the slab's end to hang straight down from it
//!   ([`Brace`]). Whether the original's stick would in fact hold the slab up after a hit on the
//!   slab alone depends on how its foot rests against the level and **was not established**.
//! - The player is stopped by the slab, the stick and a hung prop and stands on them, as on any prop
//!   (T09-914). Their weight and their jumps do not set it swinging and it does not carry them along when it
//!   moves: **stand-ins** (T09-915).
//! - What lay on the slab keeps lying while the slope holds it: the free bodies of the items
//!   ([`crate::free_body`]) slide off once it is too steep for their friction, or fall when it
//!   turns away from under them.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::{Mat4, Quat, Vec3};

use crate::prop_hulls::{HullKind, PlacedHull};

/// The longest step of the swing, seconds.
const SUBSTEP: f32 = 1.0 / 120.0;
/// The most steps of one call (a longer call swings less far).
const MAX_SUBSTEPS: u32 = 60;
/// The fastest a hit sets a slab turning, radians per second (**stand-in**, against a blast on a
/// light slab).
const MAX_RATE: f32 = 8.0;

/// A slab on its hinge (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Swing {
    /// A point of the axis, world.
    pub pivot: Vec3,
    /// The axis, world, unit.
    pub axis: Vec3,
    /// From the axis to the slab's centre of mass at the level pose, square to the axis.
    arm: Vec3,
    /// The squared radius of gyration about the axis, square metres.
    gyration: f32,
    /// The hinge's upper limit, radians.
    pub limit: f32,
    angle: f32,
    rate: f32,
    released: bool,
}

impl Swing {
    /// The swing of the hinge at `pivot` about `axis`, up to `limit` radians, carrying the body
    /// whose hull is `slab` (taken as a uniform box about its centre). `None` for a hinge that
    /// gravity does not turn towards its limit.
    #[must_use]
    pub fn new(pivot: Vec3, axis: Vec3, limit: f32, slab: &PlacedHull) -> Option<Self> {
        let axis = axis.try_normalize()?;
        let reach = slab.position - pivot;
        let arm = reach - axis * reach.dot(axis);
        // The box's own moment about an axis through its centre, over its mass.
        let own = match slab.kind {
            HullKind::Box { half } => [Vec3::X, Vec3::Y, Vec3::Z]
                .iter()
                .zip(half.to_array())
                .map(|(unit, h)| {
                    let along = (slab.rotation * *unit).dot(axis);
                    h * h / 3.0 * (1.0 - along * along)
                })
                .sum(),
            HullKind::Sphere { radius }
            | HullKind::Capsule { radius, .. }
            | HullKind::Cylinder { radius, .. } => 0.4 * radius * radius,
        };
        let gyration = arm.length_squared() + own;
        let turns_down = arm.cross(Vec3::NEG_Y).dot(axis) > 0.0;
        (turns_down && gyration > 1e-4 && limit.is_finite() && limit > 0.0).then_some(Self {
            pivot,
            axis,
            arm,
            gyration,
            limit,
            angle: 0.0,
            rate: 0.0,
            released: false,
        })
    }

    /// A hit's `impulse` (kilogram metres per second) at `point` of the slab, whose mass is
    /// `mass` kilograms: it changes the slab's turning about the hinge by the impulse's moment
    /// about the axis over the slab's moment of inertia. It only moves a slab that has been let go
    /// ([`Self::release`]); one that is held or driven loses it.
    pub fn kick(&mut self, point: Vec3, impulse: Vec3, mass: f32) {
        if !(mass > 0.0 && mass.is_finite()) {
            return;
        }
        let moment = (point - self.pivot).cross(impulse).dot(self.axis);
        let change = moment / (mass * self.gyration);
        if change.is_finite() {
            self.rate = (self.rate + change).clamp(-MAX_RATE, MAX_RATE);
        }
    }

    /// Let go. Returns whether it was still holding.
    pub fn release(&mut self) -> bool {
        !std::mem::replace(&mut self.released, true)
    }

    /// Whether something has let it go.
    #[must_use]
    pub fn released(&self) -> bool {
        self.released
    }

    /// How far it has turned, radians.
    #[must_use]
    pub fn angle(&self) -> f32 {
        self.angle
    }

    /// The share of the way to the limit it has turned, 0 to 1.
    #[must_use]
    pub fn progress(&self) -> f32 {
        (self.angle / self.limit).clamp(0.0, 1.0)
    }

    /// Swing for `dt` seconds under a pull of `gravity` metres per second squared. Returns
    /// whether it moved.
    pub fn tick(&mut self, dt: f32, gravity: f32) -> bool {
        if !self.released || !(dt > 0.0 && gravity > 0.0) {
            return false;
        }
        if self.angle >= self.limit && self.rate >= 0.0 {
            // What drives it into the stop is lost there.
            self.rate = 0.0;
            return false;
        }
        let before = self.angle;
        let steps = ((dt / SUBSTEP).ceil() as u32).clamp(1, MAX_SUBSTEPS);
        let h = (dt / steps as f32).min(SUBSTEP);
        for _ in 0..steps {
            let arm = self.turn() * self.arm;
            let pull = arm.cross(Vec3::NEG_Y * gravity).dot(self.axis) / self.gyration;
            self.rate += pull * h;
            self.angle += self.rate * h;
            // The hinge's two stops: no bounce.
            if self.angle <= 0.0 {
                self.angle = 0.0;
                self.rate = self.rate.max(0.0);
            }
            if self.angle >= self.limit {
                self.angle = self.limit;
                self.rate = 0.0;
                break;
            }
        }
        self.angle != before
    }

    /// Turn towards `target` radians (taken to lie between level and the limit) at no more than
    /// `speed` radians per second: a motor of the level holding the slab or bringing it back. The
    /// slab keeps no speed of its own, so it falls from rest when the motor lets go (a later
    /// [`Self::release`] and [`Self::tick`]). Returns whether it moved.
    pub fn tick_toward(&mut self, dt: f32, target: f32, speed: f32) -> bool {
        self.rate = 0.0;
        if dt.is_nan() || dt <= 0.0 {
            return false;
        }
        let target = target.clamp(0.0, self.limit);
        let step = speed.max(0.0) * dt;
        let to = if (target - self.angle).abs() <= step {
            target
        } else {
            self.angle + step.copysign(target - self.angle)
        };
        std::mem::replace(&mut self.angle, to) != to
    }

    /// The turn about [`Self::pivot`] so far.
    #[must_use]
    pub fn turn(&self) -> Quat {
        Quat::from_axis_angle(self.axis, self.angle)
    }

    /// `hull` of the slab, as it is now.
    #[must_use]
    pub fn carry(&self, hull: &PlacedHull) -> PlacedHull {
        hull.moved(self.turn(), self.pivot, Vec3::ZERO)
    }

    /// The motion of the slab so far, world to world.
    #[must_use]
    pub fn motion(&self) -> Mat4 {
        rigid(self.turn(), self.pivot, Vec3::ZERO)
    }
}

/// The turn by `turn` about `pivot`, then the move by `shift`.
fn rigid(turn: Quat, pivot: Vec3, shift: Vec3) -> Mat4 {
    Mat4::from_translation(pivot + shift) * Mat4::from_quat(turn) * Mat4::from_translation(-pivot)
}

/// The stick that props a slab up, tied to it at one end (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Brace {
    /// The joint's place at the level pose, world.
    pub anchor: Vec3,
    /// From the joint towards the stick's middle at the level pose, unit.
    towards: Vec3,
}

impl Brace {
    /// The stick tied at `anchor` whose middle is at `middle`; `None` when they coincide.
    #[must_use]
    pub fn new(anchor: Vec3, middle: Vec3) -> Option<Self> {
        Some(Self {
            anchor,
            towards: (middle - anchor).try_normalize()?,
        })
    }

    /// Where the stick is while the slab's swing is `swing`: the turn about [`Self::anchor`] and
    /// the move of the anchor. It comes to hang straight down as the slab comes to its limit.
    #[must_use]
    pub fn follow(&self, swing: &Swing) -> (Quat, Vec3) {
        let hanging = Quat::from_rotation_arc(self.towards, Vec3::NEG_Y);
        let turn = Quat::IDENTITY.slerp(hanging, swing.progress());
        let anchor = swing.pivot + swing.turn() * (self.anchor - swing.pivot);
        (turn, anchor - self.anchor)
    }

    /// `hull` of the stick, as it is now.
    #[must_use]
    pub fn carry(&self, swing: &Swing, hull: &PlacedHull) -> PlacedHull {
        let (turn, shift) = self.follow(swing);
        hull.moved(turn, self.anchor, shift)
    }

    /// The motion of the stick so far, world to world.
    #[must_use]
    pub fn motion(&self, swing: &Swing) -> Mat4 {
        let (turn, shift) = self.follow(swing);
        rigid(turn, self.anchor, shift)
    }
}

/// How far from straight down a shoved [`Pendulum`] goes at most, radians (**stand-in**).
pub const PENDULUM_MAX_SWING: f32 = 1.3;
/// The share of its speed a swinging [`Pendulum`] loses per second (**stand-in**: the air and
/// the joint's friction).
const PENDULUM_DAMPING: f32 = 0.5;
/// The most a shove sets a [`Pendulum`] moving at, metres per second (**stand-in**: the walking
/// speed of the boss that does the shoving, so that one found deep inside a weight does not fling
/// it).
const PENDULUM_SHOVE_SPEED: f32 = 9.0;
/// A [`Pendulum`] slower than this, metres per second, near the bottom of its swing comes to rest.
const PENDULUM_REST_SPEED: f32 = 0.05;

/// A prop that hangs from a fixed point by a joint of the level (T09-267, **a stand-in**: the
/// 16-ton weights on the cranes of `6_5_bossarena`'s hangar). In the original it is a body on a
/// ball joint, and the body of a boss walking into it pushes it aside on its joint. Here it is a
/// point on a sphere about the joint ([`Self::anchor`]): a boss's body that overlaps the prop
/// shoves it out of the way ([`Self::shove`], the boss always wins, whatever the masses), and
/// it then swings back under the level's gravity and slowly comes to rest. It does not turn
/// about itself, a hit does not move it, and it swings no further than
/// [`PENDULUM_MAX_SWING`] from straight down.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pendulum {
    /// The joint, world.
    pub anchor: Vec3,
    /// From the joint to the prop's centre where the level hangs it.
    rest: Vec3,
    /// From the joint to the prop's centre now (as long as [`Self::rest`]).
    arm: Vec3,
    /// The centre's velocity, metres per second.
    velocity: Vec3,
    awake: bool,
}

impl Pendulum {
    /// The prop whose centre is at `centre`, hung from `anchor`; `None` unless the centre is
    /// below the joint, further down than twice its way to the side (a thing hinged at its side,
    /// a door, does not hang).
    #[must_use]
    pub fn new(anchor: Vec3, centre: Vec3) -> Option<Self> {
        let rest = centre - anchor;
        let aside = rest.x.hypot(rest.z);
        (rest.y < -0.1 && aside <= -0.5 * rest.y).then_some(Self {
            anchor,
            rest,
            arm: rest,
            velocity: Vec3::ZERO,
            awake: false,
        })
    }

    /// Where the prop's centre is now.
    #[must_use]
    pub fn centre(&self) -> Vec3 {
        self.anchor + self.arm
    }

    /// Whether it is swinging.
    #[must_use]
    pub fn awake(&self) -> bool {
        self.awake
    }

    /// The turn about [`Self::anchor`] from where the level hangs it.
    #[must_use]
    pub fn turn(&self) -> Quat {
        match (self.rest.try_normalize(), self.arm.try_normalize()) {
            (Some(a), Some(b)) => Quat::from_rotation_arc(a, b),
            _ => Quat::IDENTITY,
        }
    }

    /// `hull` of the prop, as it is now.
    #[must_use]
    pub fn carry(&self, hull: &PlacedHull) -> PlacedHull {
        hull.moved(self.turn(), self.anchor, Vec3::ZERO)
    }

    /// The motion of the prop so far, world to world.
    #[must_use]
    pub fn motion(&self) -> Mat4 {
        rigid(self.turn(), self.anchor, Vec3::ZERO)
    }

    /// Put the centre on the sphere about the joint, no further than [`PENDULUM_MAX_SWING`] from
    /// straight down.
    fn keep_on_sphere(&self, arm: Vec3) -> Vec3 {
        let length = self.rest.length();
        let Some(way) = arm.try_normalize() else {
            return self.arm;
        };
        let lowest = PENDULUM_MAX_SWING.cos();
        let way = if way.dot(Vec3::NEG_Y) >= lowest {
            way
        } else {
            let side = Vec3::new(way.x, 0.0, way.z)
                .try_normalize()
                .unwrap_or(Vec3::X);
            side * PENDULUM_MAX_SWING.sin() + Vec3::NEG_Y * lowest
        };
        way * length
    }

    /// A body shoves the prop's centre by `by` in the step of `dt` seconds: it moves so, as far
    /// as the joint lets it, and swings on with the speed of that move.
    pub fn shove(&mut self, by: Vec3, dt: f32) {
        if by.length_squared() < 1e-8 || dt <= 0.0 {
            return;
        }
        let before = self.arm;
        self.arm = self.keep_on_sphere(self.arm + by);
        self.velocity = ((self.arm - before) / dt).clamp_length_max(PENDULUM_SHOVE_SPEED);
        self.awake = true;
    }

    /// Swing for `dt` seconds under a pull of `gravity` metres per second squared. Returns
    /// whether it moved.
    pub fn tick(&mut self, dt: f32, gravity: f32) -> bool {
        if !self.awake || dt <= 0.0 {
            return false;
        }
        let steps = ((dt / SUBSTEP).ceil() as u32).clamp(1, MAX_SUBSTEPS);
        let h = (dt / steps as f32).min(SUBSTEP);
        let before = self.arm;
        for _ in 0..steps {
            let way = self.arm.try_normalize().unwrap_or(Vec3::NEG_Y);
            self.velocity += Vec3::NEG_Y * gravity.max(0.0) * h;
            // The joint holds the centre on its sphere: no speed along the arm.
            self.velocity -= way * self.velocity.dot(way);
            self.velocity *= (1.0 - PENDULUM_DAMPING * h).max(0.0);
            let next = self.keep_on_sphere(self.arm + self.velocity * h);
            if (next - (self.arm + self.velocity * h)).length() > 1e-4 {
                // It met its limit: what is left of the speed goes along the sphere.
                let way = next.try_normalize().unwrap_or(Vec3::NEG_Y);
                self.velocity = (next - self.arm) / h;
                self.velocity -= way * self.velocity.dot(way);
            }
            self.arm = next;
        }
        let low = self
            .arm
            .try_normalize()
            .unwrap_or(Vec3::NEG_Y)
            .dot(Vec3::NEG_Y)
            > 0.9999;
        if low && self.velocity.length() < PENDULUM_REST_SPEED {
            self.arm = Vec3::NEG_Y * self.rest.length();
            self.velocity = Vec3::ZERO;
            self.awake = false;
        }
        self.arm != before
    }
}

/// How far a body standing at `feet` with `hull` (a boss's upright capsule) has to push a thing
/// whose box is `bounds` sideways to be clear of it: zero when they do not overlap.
#[must_use]
pub fn shove_out(
    feet: Vec3,
    hull: &crate::hull::Hull,
    bounds: &ss2_physics::geometry::Aabb,
) -> Vec3 {
    if feet.y + hull.top < bounds.min.y || feet.y + hull.bottom > bounds.max.y {
        return Vec3::ZERO;
    }
    let near = Vec3::new(
        feet.x.clamp(bounds.min.x, bounds.max.x),
        0.0,
        feet.z.clamp(bounds.min.z, bounds.max.z),
    );
    let flat = Vec3::new(feet.x, 0.0, feet.z);
    let gap = near.distance(flat);
    if gap >= hull.radius {
        return Vec3::ZERO;
    }
    let centre = bounds.center();
    let away = Vec3::new(centre.x - feet.x, 0.0, centre.z - feet.z)
        .try_normalize()
        .unwrap_or(Vec3::X);
    away * (hull.radius - gap)
}

#[cfg(test)]
#[path = "hanging_tests.rs"]
mod tests;
