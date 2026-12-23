//! How an enemy's rolling ball moves (T09-287, T09-795). In the original it is a free sphere of the
//! physics with a motor on it: the motor turns it so that it would roll the way its brain wants to
//! go at `rbpp_fMaxLinearVelocity`, with the torque that gives a ball that does not slip
//! `rbpp_fLinearAccel`. Only the floor's friction makes a way of that turning. So it picks up speed,
//! cannot turn or stop at once, comes again after a bounce, spins on the spot on ice, and is not
//! steered while it is in the air.
//!
//! **What is kept.** The level velocity of its middle, and its *spin*: how fast its surface goes
//! round, as the level velocity the ball has when it rolls without slipping. The two differ
//! after a push, a bounce or a landing; friction (the product of the two surfaces' friction numbers
//! times the weight on the floor) then brings them together. A push that sets it going at some
//! speed leaves 5/7 of it once the ball rolls, and a slope speeds it up by 5/7 of what a sliding body gets, as any
//! solid sphere.
//!
//! **Slope and bounce (T09-308).** The slope under it pulls it down hill (the level part of
//! gravity along the floor, `g * n.y * n.xz` for a floor normal `n`), so it picks up speed down a
//! slope and loses it going up. What it bounces off decides how much it gets back: the product of
//! its own surface's bounce number and the touched surface's (`CMaterialAttributes.3` of the two
//! physical materials, the contact rule of [`crate::free_body`]); the level's triangles carry their
//! material, a puppet and the player have their model's. A bounce does not change the spin.
//!
//! **Other puppets (T09-795).** It does not go through them: the two share the blow by their masses. A walker
//! is thrown out of its way, a turret, a boss and whatever else does not walk holds like a wall.
//!
//! **Stand-ins.** Only the floor rubs on it, not the wall or the body it touches; a push acts on its middle. Its surface and
//! its mass are its model's (T09-428); one without them has the engine's default surface and the
//! player's mass.
//!
//! A shot or a blast pushes it (T09-297, `ReceiveForceImpulse`): only when the hits of one burst
//! add up to `rbpp_slAccumulatedImpulseNonBraking` (70 for an enemy's), and then its motor rests
//! for `rbpp_fNonBrakingPeriodAfterImpulse` (0.25 s) so that it is not braked or turned back at
//! once.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{PhysMaterialId, QueryFilter, SpatialQuery};

use crate::free_body::{Surface, SurfaceTable};

/// How much of its speed into a body of surface `other` a ball of surface `own` gets back.
pub(crate) fn restitution(own: Surface, other: Surface) -> f32 {
    own.bounce * other.bounce
}

/// How much of its speed into a level surface of material `material` a ball of surface `own`
/// gets back.
fn wall_restitution(own: Surface, surfaces: &SurfaceTable, material: PhysMaterialId) -> f32 {
    own.bounce * surfaces.get(material).bounce
}

/// How far under its middle (beyond its radius) a floor still pulls it along.
const FLOOR_REACH: f32 = 0.25;

/// A floor this flat is level: no pull.
const LEVEL_FLOOR: f32 = 0.9995;

/// A surface whose normal rises more than this is a floor to roll over, not a wall.
const FLOOR_NORMAL: f32 = 0.7;

/// The moment of inertia of a solid sphere over its mass and the square of its radius.
const INERTIA: f32 = 0.4;

/// The spin `dt` seconds on from `spin`, the motor turning the ball towards `way` (a unit vector
/// along the ground, or zero to stop) at `top` metres a second. Its torque is what a ball that rolls
/// without slipping needs for `accel`, so a ball nothing holds spins up faster than that; the
/// original limits it for each axis of the world by itself.
pub(crate) fn turned(spin: Vec3, way: Vec3, top: f32, accel: f32, dt: f32) -> Vec3 {
    let most = Vec3::splat(accel.max(0.0) * (1.0 + 1.0 / INERTIA) * dt);
    let short = way * top - spin;
    let level = spin + short.clamp(-most, most);
    Vec3::new(level.x, 0.0, level.z)
}

/// `velocity` and `spin` after the floor rubbed on the ball: friction changes the velocity by `grip` metres
/// a second at most, and no more than it takes to roll without slipping.
pub(crate) fn gripped(velocity: Vec3, spin: Vec3, grip: f32) -> (Vec3, Vec3) {
    let slip = Vec3::new(spin.x - velocity.x, 0.0, spin.z - velocity.z);
    let change = (slip * (INERTIA / (1.0 + INERTIA))).clamp_length_max(grip.max(0.0));
    (velocity + change, spin - change / INERTIA)
}

/// The velocity changes of a ball of `mass` kilograms and of what it runs into, `other` kilograms (infinite: it
/// holds), when they close at `closing` metres a second along `out` (a unit vector from the ball to
/// it).
pub(crate) fn shared(closing: f32, out: Vec3, mass: f32, other: f32, back: f32) -> (Vec3, Vec3) {
    let blow = (1.0 + back) * closing.max(0.0);
    let (mass, other) = (mass.max(1.0), other.max(1.0));
    // The share of the ball's own part: all of it against what holds.
    let own = 1.0 / (1.0 + mass / other);
    (-out * (blow * own), out * (blow * (1.0 - own)))
}

/// `velocity` after an `impulse` (in newton seconds) hit the ball of `mass` kilograms; the level
/// part only.
pub(crate) fn pushed(velocity: Vec3, impulse: Vec3, mass: f32) -> Vec3 {
    velocity + Vec3::new(impulse.x, 0.0, impulse.z) / mass.max(1.0)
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
/// `velocity` with `spin`, and both then: the floor under it pulls it down hill by `gravity` and
/// rubs on it, and it bounces off the level's walls by its `own` surface and the material it meets.
pub(crate) fn roll<S: SpatialQuery>(
    physics: &S,
    (own, surfaces): (Surface, &SurfaceTable),
    gravity: f32,
    from: Vec3,
    (velocity, spin): (Vec3, Vec3),
    radius: f32,
    dt: f32,
) -> (Vec3, Vec3, Vec3) {
    let level = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let (velocity, spin) = Ray::new(from, -Vec3::Y)
        .and_then(|ray| physics.raycast(&ray, radius + FLOOR_REACH, &level))
        .map_or((velocity, spin), |floor| {
            let friction = own.friction * surfaces.get(floor.material).friction;
            gripped(
                pulled(velocity, floor.normal, gravity, dt),
                spin,
                friction * gravity * floor.normal.y.max(0.0) * dt,
            )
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
        return (from + step, velocity, spin);
    };
    let mut normal = Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize_or_zero();
    if normal.dot(way) > 0.0 {
        normal = -normal;
    }
    let reached = hit.distance - radius;
    (
        from + way * reached.clamp(0.0, length),
        bounce(
            velocity,
            normal,
            wall_restitution(own, surfaces, hit.material),
        ),
        spin,
    )
}

#[cfg(test)]
#[path = "ball_drive_tests.rs"]
mod tests;
