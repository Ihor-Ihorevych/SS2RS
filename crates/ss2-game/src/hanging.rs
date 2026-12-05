//! **A STAND-IN** for the hanging platforms (T09-145; the faithful hinged rigid body is T09-146).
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
//! **What this module does instead.** No solver, no contacts, no impulse:
//!
//! - A platform that the level neither ties to the world nor drives is **released** by any hit that
//!   damages its slab, by any hit on its stick and by the stick breaking.
//! - A released slab swings about the hinge as a free pendulum of one angle under the level's
//!   gravity ([`Swing`]), from level to the hinge's limit, and stops there: no bounce, no friction,
//!   the strength of the hit plays no part.
//! - A stick that is still whole swings with the slab's end to hang straight down from it
//!   ([`Brace`]). Whether the original's stick would in fact hold the slab up after a hit on the
//!   slab alone depends on how its foot rests against the level and **was not established**.
//! - What lay on the slab is carried by nothing any more: the free bodies of the items
//!   ([`crate::free_body`]) fall as their support turns away.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::{Mat4, Quat, Vec3};

use crate::prop_hulls::{HullKind, PlacedHull};

/// The longest step of the swing, seconds.
const SUBSTEP: f32 = 1.0 / 120.0;
/// The most steps of one call (a longer call swings less far).
const MAX_SUBSTEPS: u32 = 60;

/// A slab on its hinge (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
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
        if !self.released || self.angle >= self.limit || !(dt > 0.0 && gravity > 0.0) {
            return false;
        }
        let before = self.angle;
        let steps = ((dt / SUBSTEP).ceil() as u32).clamp(1, MAX_SUBSTEPS);
        let h = (dt / steps as f32).min(SUBSTEP);
        for _ in 0..steps {
            let arm = self.turn() * self.arm;
            let pull = arm.cross(Vec3::NEG_Y * gravity).dot(self.axis) / self.gyration;
            self.rate += pull * h;
            self.angle = (self.angle + self.rate * h).max(0.0);
            if self.angle >= self.limit {
                self.angle = self.limit;
                self.rate = 0.0;
                break;
            }
        }
        self.angle != before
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
#[derive(Clone, Copy, Debug, PartialEq)]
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

#[cfg(test)]
#[path = "hanging_tests.rs"]
mod tests;
