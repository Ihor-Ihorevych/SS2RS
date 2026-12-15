//! How an enemy's rolling ball moves (T09-287). In the original it is a free sphere of the
//! physics with a motor on it: the motor turns it towards the way its brain wants to go at
//! `rbpp_fMaxLinearVelocity`, with the force `rbpp_fLinearAccel` needs. So it picks up speed,
//! cannot turn or stop at once, and comes again after a bounce.
//!
//! **Slope and bounce (T09-308).** The slope under it pulls it down hill (the level part of
//! gravity along the floor, `g * n.y * n.xz` for a floor normal `n`), so it picks up speed down a
//! slope and loses it going up. What it bounces off decides how much it gets back: the product of
//! its own surface's bounce number and the touched surface's (`CMaterialAttributes.3` of the two
//! physical materials, the contact rule of [`crate::free_body`]); the level's triangles carry their
//! material, a player's body counts as the default surface.
//!
//! **Stand-ins.** The level velocity alone is kept (no spin, no slip, so the slope's pull is a
//! sliding body's, not a rolling sphere's), its own surface is the engine's default one (its
//! model's material is not read), its mass is the same 100 kg as every puppet's here, and it
//! passes through other puppets.
//!
//! A shot or a blast pushes it (T09-297, `ReceiveForceImpulse`): only when the hits of one burst
//! add up to `rbpp_slAccumulatedImpulseNonBraking` (70 for an enemy's), and then its motor rests
//! for `rbpp_fNonBrakingPeriodAfterImpulse` (0.25 s) so that it is not braked or turned back at
//! once.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{PhysMaterialId, QueryFilter, SpatialQuery};

use crate::free_body::{Surface, SurfaceTable};

/// A ball's own surface (**stand-in**: its model's material is not read).
const OWN_SURFACE: Surface = Surface::DEFAULT;

/// How much of its speed into a player a ball gets back: its surface's bounce times the default
/// surface's (**stand-in**: the player's body has no material of its own here).
pub(crate) fn player_restitution() -> f32 {
    OWN_SURFACE.bounce * Surface::DEFAULT.bounce
}

/// How much of its speed into a level surface of material `material` a ball gets back.
fn wall_restitution(surfaces: &SurfaceTable, material: PhysMaterialId) -> f32 {
    OWN_SURFACE.bounce * surfaces.get(material).bounce
}

/// How far under its middle (beyond its radius) a floor still pulls it along.
const FLOOR_REACH: f32 = 0.25;

/// A floor this flat is level: no pull.
const LEVEL_FLOOR: f32 = 0.9995;

/// A ball's mass, kilograms (**stand-in**: the body's mass is not read).
const BALL_MASS: f32 = 100.0;

/// A surface whose normal rises more than this is a floor to roll over, not a wall.
const FLOOR_NORMAL: f32 = 0.7;

/// The level velocity `dt` seconds on from `velocity`, the motor driving towards `way` (a unit
/// vector along the ground, or zero to stop) at `top` metres a second with `accel`.
pub(crate) fn steer(velocity: Vec3, way: Vec3, top: f32, accel: f32, dt: f32) -> Vec3 {
    let level = Vec3::new(velocity.x, 0.0, velocity.z);
    level + (way * top - level).clamp_length_max(accel * dt)
}

/// `velocity` after an `impulse` (in newton seconds) hit the ball; the level part only.
pub(crate) fn pushed(velocity: Vec3, impulse: Vec3) -> Vec3 {
    velocity + Vec3::new(impulse.x, 0.0, impulse.z) / BALL_MASS
}

/// `velocity` after meeting something whose side `normal` (a unit vector) faces the ball.
pub(crate) fn bounce(velocity: Vec3, normal: Vec3, restitution: f32) -> Vec3 {
    velocity - normal * velocity.dot(normal).min(0.0) * (1.0 + restitution)
}

/// `velocity` `dt` seconds on down a floor whose unit `normal` points up and away, under
/// `gravity` (metres per second squared): the level part of gravity along the floor.
pub(crate) fn pulled(velocity: Vec3, normal: Vec3, gravity: f32, dt: f32) -> Vec3 {
    if normal.y <= FLOOR_NORMAL || normal.y >= LEVEL_FLOOR {
        return velocity;
    }
    velocity + Vec3::new(normal.x, 0.0, normal.z) * (normal.y * gravity * dt)
}

/// Where a ball of `radius` with its middle at `from` is after rolling `dt` seconds at
/// `velocity` (first pulled down the floor under it by `gravity`), and its velocity then: it
/// bounces off the level's walls by the material it meets.
pub(crate) fn roll<S: SpatialQuery>(
    physics: &S,
    surfaces: &SurfaceTable,
    gravity: f32,
    from: Vec3,
    velocity: Vec3,
    radius: f32,
    dt: f32,
) -> (Vec3, Vec3) {
    let level = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let velocity = Ray::new(from, -Vec3::Y)
        .and_then(|ray| physics.raycast(&ray, radius + FLOOR_REACH, &level))
        .map_or(velocity, |floor| {
            pulled(velocity, floor.normal, gravity, dt)
        });
    let step = velocity * dt;
    let length = step.length();
    let way = step / length.max(f32::MIN_POSITIVE);
    let wall = (length > 1e-6)
        .then(|| Ray::new(from, way))
        .flatten()
        .and_then(|ray| physics.raycast(&ray, radius + length, &level))
        .filter(|hit| hit.normal.y.abs() < FLOOR_NORMAL);
    let Some(hit) = wall else {
        return (from + step, velocity);
    };
    let mut normal = Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize_or_zero();
    if normal.dot(way) > 0.0 {
        normal = -normal;
    }
    let reached = hit.distance - radius;
    (
        from + way * reached.clamp(0.0, length),
        bounce(velocity, normal, wall_restitution(surfaces, hit.material)),
    )
}

#[cfg(test)]
#[path = "ball_drive_tests.rs"]
mod tests;
