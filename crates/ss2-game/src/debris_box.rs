//! How a piece of debris with a known shape meets the level (T07-007): as a box that turns over its corners and comes
//! to lie on a side.
//!
//! The box is the one round the hulls of the piece's mechanism. Each step looks for the surface ahead and the one
//! below it (two rays from its middle), takes both as planes and gives the corners that are through a plane the
//! impulses of a rigid body: a bounce along the normal and friction along the surface. **Stand-ins** for the
//! original's solver: the box instead of the hulls, planes instead of the level's own edges (a piece half over an
//! edge lies as if the ground went on), the same weight all through, and pieces do not meet each other.

use ss2_core::math::{Quat, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};

use super::{BOUNCE, Piece};

/// The longest step a box is moved in one go, seconds.
pub(crate) const LONGEST_STEP: f32 = 1.0 / 60.0;
/// The most such steps in one frame; a slower frame takes longer ones.
pub(crate) const MOST_STEPS: u32 = 4;
/// The friction of a piece on the level.
pub(crate) const FRICTION: f32 = 0.6;
/// A corner that arrives slower than this does not bounce, metres a second.
const DEAD_SPEED: f32 = 1.0;
/// The fastest a piece turns, radians a second.
const MOST_SPIN: f32 = 40.0;
/// How many times a step goes over the corners.
const PASSES: usize = 4;
/// A piece on the ground slower than this (metres and radians a second) for [`STILL_SECONDS`] lies still.
const STILL_SPEED: f32 = 0.4;
/// See [`STILL_SPEED`].
const STILL_SECONDS: f32 = 0.2;
/// How deep a corner may be before it is pushed out, metres.
const SLOP: f32 = 0.005;

/// A surface near the piece.
struct Plane {
    point: Vec3,
    normal: Vec3,
}

/// A box that turns over its corners: a piece of debris, or a dead puppet's body (T09-066).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Tumbler {
    /// Its middle in the world.
    #[serde(skip)]
    pub middle: Vec3,
    /// How it is turned.
    #[serde(skip)]
    pub rotation: Quat,
    /// Metres a second.
    pub velocity: Vec3,
    /// Radians a second about each axis.
    pub spin: Vec3,
    /// How long it has been still on the ground, seconds.
    pub still: f32,
}

/// What a [`Tumbler`] is like.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Build<'a> {
    /// Half the box round it, metres: its inertia is that box's.
    pub half: Vec3,
    /// What it touches the level with: balls about its middle, each its place and its radius.
    pub balls: &'a [(Vec3, f32)],
    /// Its friction on the level.
    pub friction: f32,
    /// The share of its speed it bounces with.
    pub bounce: f32,
    /// How fast it is pushed out of what it is in, metres a second.
    pub rise: f32,
}

impl Piece {
    /// Whether it moves as a box: its shape is known.
    pub(super) fn is_box(&self) -> bool {
        self.body.half.min_element() > 0.0 && self.body.half.is_finite()
    }

    /// Its middle in the world.
    pub(super) fn middle(&self) -> Vec3 {
        self.position + self.rotation * self.body.centre
    }

    /// Move the box `h` seconds at its speed. Gives the speed at which it touched the level, if it did.
    pub(super) fn tumble(
        &mut self,
        world: &dyn SpatialQuery,
        statics: &QueryFilter,
        h: f32,
    ) -> Option<f32> {
        let mut body = Tumbler {
            middle: self.middle(),
            rotation: self.rotation,
            velocity: self.velocity,
            spin: self.spin,
            still: self.still,
        };
        let build = Build {
            half: self.body.half,
            balls: &corners(self.body.half.max(Vec3::splat(0.01))),
            friction: FRICTION,
            bounce: BOUNCE,
            rise: f32::INFINITY,
        };
        let touched = body.step(&build, world, statics, h);
        self.position = body.middle - body.rotation * self.body.centre;
        self.rotation = body.rotation;
        self.velocity = body.velocity;
        self.spin = body.spin;
        self.still = body.still;
        self.resting = body.rests();
        touched
    }
}

/// The corners of a box of the half size `half`.
pub(crate) fn corners(half: Vec3) -> [(Vec3, f32); 8] {
    std::array::from_fn(|i| {
        let side = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
        (half * Vec3::new(side(1), side(2), side(4)), 0.0)
    })
}

/// How far a body that touches with `balls`, turned by `rotation`, reaches below its middle.
pub(crate) fn depth(balls: &[(Vec3, f32)], rotation: Quat) -> f32 {
    balls
        .iter()
        .map(|&(at, r)| r - (rotation * at).y)
        .fold(0.0, f32::max)
}

impl Tumbler {
    /// Whether it has come to lie still.
    pub(crate) fn rests(&self) -> bool {
        self.still >= STILL_SECONDS
    }

    /// Move the box `h` seconds at its speed. Gives the speed at which it touched the level, if it did.
    pub(crate) fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        build: &Build<'_>,
        world: &S,
        statics: &QueryFilter,
        h: f32,
    ) -> Option<f32> {
        let half = build.half.max(Vec3::splat(0.01));
        let reach = build
            .balls
            .iter()
            .map(|(at, r)| at.length() + r)
            .fold(0.0_f32, f32::max);
        let mut middle = self.middle;
        let find = |way: Vec3, far: f32| {
            let hit = world.raycast(&Ray::new(middle, way)?, far, statics)?;
            Some(Plane {
                point: hit.point,
                normal: hit.normal,
            })
        };
        let delta = self.velocity * h;
        let planes: Vec<Plane> = [
            find(delta, delta.length() + reach),
            find(Vec3::NEG_Y, delta.length() + reach),
        ]
        .into_iter()
        .flatten()
        .collect();

        middle += delta;
        self.spin = self.spin.clamp_length_max(MOST_SPIN);
        self.rotation = (Quat::from_scaled_axis(self.spin * h) * self.rotation).normalize();

        let axes = self.rotation;
        // A box of weight 1 the same all through.
        let squares = half * half;
        let inertia = Vec3::new(
            squares.y + squares.z,
            squares.x + squares.z,
            squares.x + squares.y,
        ) / 3.0;
        let turned_by = |push: Vec3| axes * ((axes.inverse() * push) / inertia);
        let speed = self.velocity.length();
        let (mut touched, mut grounded) = (false, false);
        for plane in &planes {
            let n = plane.normal;
            // The lowest point of each ball over the plane.
            let arms: Vec<Vec3> = build
                .balls
                .iter()
                .map(|&(at, r)| axes * at - n * r)
                .collect();
            let height = |arm: Vec3, middle: Vec3| (middle + arm - plane.point).dot(n);
            let deepest = arms
                .iter()
                .map(|&a| height(a, middle))
                .fold(f32::INFINITY, f32::min);
            if deepest > SLOP {
                continue;
            }
            touched = true;
            grounded |= n.y > 0.5;
            for pass in 0..PASSES {
                for &arm in arms.iter().filter(|&&a| height(a, middle) <= SLOP) {
                    let at = self.velocity + self.spin.cross(arm);
                    let into = at.dot(n);
                    if into >= 0.0 {
                        continue;
                    }
                    let bounce = if pass == 0 && into < -DEAD_SPEED {
                        build.bounce
                    } else {
                        0.0
                    };
                    let ease = |way: Vec3| 1.0 + turned_by(arm.cross(way)).cross(arm).dot(way);
                    let push = -(1.0 + bounce) * into / ease(n);
                    let mut impulse = n * push;
                    let along = at - n * into;
                    if let Some(way) = along.try_normalize() {
                        impulse -= way * (along.length() / ease(way)).min(build.friction * push);
                    }
                    self.velocity += impulse;
                    self.spin += turned_by(arm.cross(impulse));
                }
            }
            if deepest < 0.0 {
                middle -= n * deepest.max(-build.rise * h);
            }
        }
        self.middle = middle;

        let slow = self.velocity.length() < STILL_SPEED && self.spin.length() < STILL_SPEED;
        self.still = if grounded && slow {
            self.still + h
        } else {
            0.0
        };
        touched.then_some(speed)
    }
}
