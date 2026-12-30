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
//!   (T09-914). The slab's own weight and jumps do not set it swinging and it does not carry him: a
//!   **stand-in**. What hangs from a hinge of the level by its whole body is [`Swing::hung`] (T09-915):
//!   see there.
//! - What lay on the slab keeps lying while the slope holds it: the free bodies of the items
//!   ([`crate::free_body`]) slide off once it is too steep for their friction, or fall when it
//!   turns away from under them.
//!
//! **The swing of `1_6_inside_temple`** (T09-915, [`Swing::hung`]). In the original it is a body of 500
//! kilograms (625 at the prop's stretch) tied to the world by one joint of the level, and that joint is a
//! hinge of -30 to 30 degrees whose axis ([`crate::joint_hinges`]) lies across its two ropes. The whole
//! body is the swing: plank, ropes and rails. It is the same body as the hinged slab above, with a
//! lower limit as well as an upper one ([`Swing`] now also swings both ways), and:
//!
//! - **A landing** gives it the angular impulse of the weight that lands (the player's mass times his
//!   downward speed, moment about the axis at the point of contact, [`Swing::land`]); **standing** off the
//!   axis is a steady moment and the weight adds to what turns ([`Swing::set_load`]); gravity swings
//!   it back; the hinge's stops only take away the speed into them.
//! - **Damping is a stand-in** ([`HUNG_DAMPING`], and the small angle and speed under which it lies still): where the original's body loses its
//!   motion was not established (its template asks for neither damping nor quick sleeping, and its
//!   hinge has no friction of its own). Mass is taken as uniform over the hulls (a stand-in).
//! - **The player on it is carried** as on a door's hull ([`Swing::carried`], `DoorRiding` of
//!   `entities_doors`): he goes with the turn about the hinge in every step, and `play::carry_walker` leaves
//!   the swing itself out of his way, since a slope that has come up against his feet would stop the move.
//! - **In a co-op session it hangs still**, as it did in 0.1.4 (`GameplayWorld::set_hung_still`, set by
//!   the session while more than one seat is taken or the game is a server's or a guest's). A prop's
//!   whole pose does travel in the snapshots, so a guest of this build would see it swing; what cannot
//!   be told to anybody without a change of the wire is how to carry a guest's *predicted* walker along
//!   (a 0.1.4 guest has no way to), and a guest standing on a swing his host moves would be pulled back
//!   and forth. **Single player swings; a team's game does not.** A swing that is turned when a second
//!   seat is taken is put back to rest at once.
//! - **Not done:** a hit does not turn it, what lies on it (items) is not carried by it, and a character
//!   other than the player does not weigh on it.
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
/// The share of its turning speed a [`Swing::hung`] body loses per second (**stand-in**). The original's
/// template for the swing of `1_6_inside_temple` neither asks for damping nor for quick sleeping and
/// its hinge has no friction of its own (`phy_fJointFriction` is 0 at start), so where the
/// original's body loses its motion (the solver, the contact with what stands on it) was not
/// established; this is the value that settles a swing a jump has set off within about half a
/// minute.
pub const HUNG_DAMPING: f32 = 0.3;
/// A [`Swing::hung`] body turned less than this from straight down (radians) and slower than
/// [`HUNG_REST_RATE`], with nobody on it, lies still (the original's bodies fall asleep).
const HUNG_REST_ANGLE: f32 = 0.002;
/// See [`HUNG_REST_ANGLE`], radians per second.
const HUNG_REST_RATE: f32 = 0.01;
/// How far from under its joint a body's centre of mass may hang for [`Swing::hung`] to take it
/// for one that hangs, as a share of its depth.
const HUNG_MOST_ASIDE: f32 = 0.1;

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
    /// The hinge's lower limit, radians, zero or less (a slab's is level; [`Self::hung`] swings both ways).
    #[serde(default)]
    low: f32,
    /// The share of its speed it loses per second; 0 for a slab.
    #[serde(default)]
    damping: f32,
    /// The mass of the body, kilograms, for what stands on it ([`Self::hung`]); 0 for a slab.
    #[serde(default)]
    mass: f32,
    /// What stands on it ([`Self::set_load`]).
    #[serde(default)]
    load: Option<Load>,
}

/// A weight that stands on a hung body: where, from the axis, at the body's own pose, and how heavy.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Load {
    /// From the pivot, square to the axis, with the body at angle 0.
    arm: Vec3,
    mass: f32,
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
            low: 0.0,
            damping: 0.0,
            mass: 0.0,
            load: None,
        })
    }

    /// A whole body of `mass` kilograms and the primitive `hulls` that hang from the hinge at `pivot`
    /// about `axis`, free to swing from `low` to `high` radians (`low` not above 0, `high` not below
    /// it), at rest straight down at angle 0 (T09-915: the swing over the pit of `1_6_inside_temple`,
    /// a body on a hinge of 30 degrees to each side). `None` when it does not hang: an axis that is not
    /// level, a body whose centre of mass is not under the pivot (further aside than
    /// a tenth of its depth), or limits that leave no room.
    ///
    /// The body's centre of mass and moment of inertia about the axis are those of its hulls as
    /// bodies of one density (**stand-in**: the original's template gives each shape a multiplier of
    /// 1 and the body a mass, which this takes to be uniform; a capsule is taken as a cylinder with its
    /// caps). Gravity swings it ([`Self::tick`]), it loses speed by [`HUNG_DAMPING`] (a stand-in) and
    /// lies still when it is slow and nobody is on it; a hit's impulse ([`Self::kick`]), a
    /// landing ([`Self::land`]) and a weight on it ([`Self::set_load`]) turn it.
    #[must_use]
    pub fn hung(
        pivot: Vec3,
        axis: Vec3,
        low: f32,
        high: f32,
        hulls: &[PlacedHull],
        mass: f32,
    ) -> Option<Self> {
        let axis = Vec3::new(axis.x, 0.0, axis.z).try_normalize().filter(|_| {
            axis.try_normalize()
                .is_some_and(|a| a.y.abs() <= HUNG_MOST_ASIDE)
        })?;
        let sound = low.is_finite() && high.is_finite() && low <= 0.0 && high > 0.0;
        if !sound || !(mass > 0.0 && mass.is_finite()) {
            return None;
        }
        // One density: the weight of a hull is its volume.
        let weights: Vec<f32> = hulls.iter().map(hull_volume).collect();
        let total: f32 = weights.iter().sum();
        if !total.is_finite() || total <= 1e-6 {
            return None;
        }
        let middle: Vec3 = hulls
            .iter()
            .zip(&weights)
            .map(|(h, w)| h.position * (w / total))
            .sum();
        let reach = middle - pivot;
        let arm = reach - axis * reach.dot(axis);
        let depth = -arm.y;
        if depth < 0.1 || arm.x.hypot(arm.z) > HUNG_MOST_ASIDE * depth {
            return None;
        }
        // About the axis through the pivot: each hull's own moment and its share of the distance
        // squared (the parallel axes theorem), over the whole.
        let gyration: f32 = hulls
            .iter()
            .zip(&weights)
            .map(|(h, w)| {
                let away = h.position - pivot;
                let across = away - axis * away.dot(axis);
                (hull_gyration(h, axis) + across.length_squared()) * (w / total)
            })
            .sum();
        // Hung straight down, so that rest is exactly where gravity leaves no moment.
        let arm = Vec3::NEG_Y * depth;
        (gyration.is_finite() && gyration > 1e-4).then_some(Self {
            pivot,
            axis,
            arm,
            gyration,
            limit: high,
            angle: 0.0,
            rate: 0.0,
            released: true,
            low,
            damping: HUNG_DAMPING,
            mass,
            load: None,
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
        if self.angle >= self.limit && self.rate >= 0.0 && self.low >= 0.0 {
            // What drives it into the stop is lost there.
            self.rate = 0.0;
            return false;
        }
        let before = self.angle;
        let steps = ((dt / SUBSTEP).ceil() as u32).clamp(1, MAX_SUBSTEPS);
        let h = (dt / steps as f32).min(SUBSTEP);
        for _ in 0..steps {
            let arm = self.turn() * self.arm;
            let pull = match self.load {
                None => arm.cross(Vec3::NEG_Y * gravity).dot(self.axis) / self.gyration,
                Some(load) => {
                    // The weight stands on it and turns with it: its moment, and its share of the
                    // inertia (a plastic touch, it does not slip).
                    let on = self.turn() * load.arm;
                    let moment = self.mass * arm.cross(Vec3::NEG_Y * gravity).dot(self.axis)
                        + load.mass * on.cross(Vec3::NEG_Y * gravity).dot(self.axis);
                    moment / (self.mass * self.gyration + load.mass * load.arm.length_squared())
                }
            };
            self.rate += pull * h;
            if self.damping > 0.0 {
                self.rate *= (1.0 - self.damping * h).max(0.0);
            }
            self.angle += self.rate * h;
            // The hinge's two stops: no bounce.
            if self.angle <= self.low {
                self.angle = self.low;
                self.rate = self.rate.max(0.0);
            }
            if self.angle >= self.limit {
                self.angle = self.limit;
                self.rate = self.rate.min(0.0);
                if self.low >= 0.0 {
                    self.rate = 0.0;
                    break;
                }
            }
        }
        self.angle != before
    }

    /// A body of `mass` kilograms that was falling at `speed` metres per second lands at `point` on
    /// the body and stays on it: its momentum's moment about the axis is shared with the body (a
    /// plastic touch), which turns by it. Only a [`Self::hung`] body takes it.
    pub fn land(&mut self, point: Vec3, mass: f32, speed: f32) {
        if !(self.mass > 0.0 && mass > 0.0 && speed > 0.0 && mass.is_finite() && speed.is_finite())
        {
            return;
        }
        let reach = point - self.pivot;
        let moment = reach.cross(Vec3::NEG_Y * (mass * speed)).dot(self.axis);
        let across = reach - self.axis * reach.dot(self.axis);
        let change = moment / (self.mass * self.gyration + mass * across.length_squared());
        if change.is_finite() {
            self.rate = (self.rate + change).clamp(-MAX_RATE, MAX_RATE);
        }
    }

    /// What stands on the body now: `(point, mass)`, its place in the world and its weight in
    /// kilograms, or nothing. The weight's moment turns the body and its mass is part of what turns.
    /// Only a [`Self::hung`] body feels it.
    pub fn set_load(&mut self, on: Option<(Vec3, f32)>) {
        self.load = match on {
            Some((point, mass)) if self.mass > 0.0 && mass > 0.0 && point.is_finite() => {
                let reach = point - self.pivot;
                let across = reach - self.axis * reach.dot(self.axis);
                Some(Load {
                    arm: self.turn().inverse() * across,
                    mass,
                })
            }
            _ => None,
        };
    }

    /// Whether something stands on it ([`Self::set_load`]).
    #[must_use]
    pub fn loaded(&self) -> bool {
        self.load.is_some()
    }

    /// A [`Self::hung`] body that is slow and near straight down, with nobody on it, is put at rest
    /// (the original's bodies fall asleep). Returns whether it moved.
    pub fn settle(&mut self) -> bool {
        if self.load.is_none()
            && self.mass > 0.0
            && self.angle.abs() < HUNG_REST_ANGLE
            && self.rate.abs() < HUNG_REST_RATE
            && (self.angle != 0.0 || self.rate != 0.0)
        {
            self.angle = 0.0;
            self.rate = 0.0;
            return true;
        }
        false
    }

    /// Put it straight down at once, still, with nobody on it. Returns whether it moved.
    pub fn rest(&mut self) -> bool {
        self.load = None;
        self.rate = 0.0;
        std::mem::replace(&mut self.angle, 0.0) != 0.0
    }

    /// Whether it is at rest straight down and still.
    #[must_use]
    pub fn at_rest(&self) -> bool {
        self.angle == 0.0 && self.rate == 0.0
    }

    /// The hinge's lower limit, radians.
    #[must_use]
    pub fn low(&self) -> f32 {
        self.low
    }

    /// How fast it is turning, radians per second.
    #[must_use]
    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Where a point that was at `feet` when the body stood at angle `then` is now: the turn since,
    /// about the axis through the pivot. What a body that stands on it goes with.
    #[must_use]
    pub fn carried(&self, feet: Vec3, then: f32) -> Vec3 {
        self.pivot + Quat::from_axis_angle(self.axis, self.angle - then) * (feet - self.pivot)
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

/// The volume of a hull, cubic metres (its weight when every hull is of one density).
fn hull_volume(hull: &PlacedHull) -> f32 {
    use std::f32::consts::PI;
    match hull.kind {
        HullKind::Box { half } => 8.0 * half.x * half.y * half.z,
        HullKind::Sphere { radius } => 4.0 / 3.0 * PI * radius.powi(3),
        HullKind::Capsule {
            half_length,
            radius,
        } => {
            let straight = (half_length - radius).max(0.0);
            2.0 * straight * PI * radius * radius + 4.0 / 3.0 * PI * radius.powi(3)
        }
        HullKind::Cylinder {
            half_length,
            radius,
        } => 2.0 * half_length * PI * radius * radius,
    }
}

/// The squared radius of gyration of a hull about the axis through its middle along `axis`, square
/// metres. A capsule is taken as a cylinder of its whole length.
fn hull_gyration(hull: &PlacedHull, axis: Vec3) -> f32 {
    match hull.kind {
        HullKind::Box { half } => [Vec3::X, Vec3::Y, Vec3::Z]
            .iter()
            .zip(half.to_array())
            .map(|(unit, h)| {
                let along = (hull.rotation * *unit).dot(axis);
                h * h / 3.0 * (1.0 - along * along)
            })
            .sum(),
        HullKind::Sphere { radius } => 0.4 * radius * radius,
        HullKind::Capsule {
            half_length,
            radius,
        }
        | HullKind::Cylinder {
            half_length,
            radius,
        } => {
            // Along its own Y: a rod about an axis across it, a cylinder about its own.
            let along = (hull.rotation * Vec3::Y).dot(axis);
            let across = 1.0 - along * along;
            across * (half_length * half_length / 3.0 + radius * radius / 4.0)
                + along * along * radius * radius / 2.0
        }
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
