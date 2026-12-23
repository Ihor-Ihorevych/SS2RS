//! The walker's step among the characters ([`crate::solid_bodies`], T09-205).

use ss2_core::math::{Vec2, Vec3};
use ss2_physics::controller::{MAX_FRAME, SUBSTEP, WalkConfig, WalkInput, Walker};
use ss2_physics::query::{QueryFilter, QueryWorld, Shape, SpatialQuery};
use ss2_physics::spatial::Layers;

use crate::entities::GameplayWorld;
use crate::player_hull::{PLAYER_HULL_CROUCH_HEIGHT, PLAYER_HULL_HEIGHT};
use crate::prop_push;
use crate::solid_bodies::{Grip, Solid, limit, push_out, shoves, way_out};

/// [`Walker::step`] with the characters of `gameplay` in the way. `world` is what the walker
/// collides with, `physics` the level the shoved puppets move in.
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_among(
    walker: &mut Walker,
    grip: &mut Grip,
    gameplay: &mut GameplayWorld,
    physics: &QueryWorld,
    world: &dyn SpatialQuery,
    cfg: &WalkConfig,
    gravity: Vec3,
    input: &WalkInput,
    dt: f32,
) {
    let feet = walker.position;
    let height = if walker.crouched() {
        PLAYER_HULL_CROUCH_HEIGHT
    } else {
        PLAYER_HULL_HEIGHT
    };
    // T07-068: the free props at his side he pushes, and does not walk into.
    let pushed;
    let input = if dt.is_finite() && dt > 0.0 {
        pushed = push_props(
            walker,
            gameplay,
            world,
            cfg,
            input,
            height,
            dt.min(MAX_FRAME),
        );
        &pushed
    } else {
        input
    };
    let mut solids = gameplay.player_solids(feet);
    if solids.is_empty() || !dt.is_finite() || dt <= 0.0 {
        *grip = Grip::default();
        walker.step(world, cfg, gravity, input, dt);
        return;
    }
    let dt = dt.min(MAX_FRAME);
    let Wanted {
        wanted,
        right,
        forward,
        speed,
        wish,
    } = Wanted::of(walker, cfg, input);
    grip.close(feet, height, &solids, wanted != Vec3::ZERO, dt);
    solids.retain(|s| !grip.passes(s.id));

    for (id, by) in shoves(wanted, feet, height, &solids, dt) {
        let moved = gameplay.shove_puppet(physics, id, by, dt);
        if let Some(solid) = solids.iter_mut().find(|s| s.id == id) {
            solid.shift(moved);
        }
    }

    let allowed = limit(wanted, feet, height, &solids, dt);
    let mut velocity = limit(walker.velocity, feet, height, &solids, dt);
    let out = push_out(feet, height, &solids, !walker.grounded);
    if let Some(way) = out.velocity.try_normalize() {
        let short = out.velocity.length() - velocity.dot(way);
        velocity += way * short.max(0.0);
    }
    walker.velocity.x = velocity.x;
    walker.velocity.z = velocity.z;
    if out.held_up {
        // What keeps it level over the substeps of this frame.
        let hold = gravity.y.abs() * (dt + SUBSTEP) * 0.5;
        walker.velocity.y = walker.velocity.y.max(hold);
    }
    let adjusted = WalkInput {
        wish: if speed > 0.0 {
            Vec2::new(allowed.dot(right), allowed.dot(forward)) / speed
        } else {
            wish
        },
        ..*input
    };
    walker.step(world, cfg, gravity, &adjusted, dt);

    let at = walker.position;
    let direction = wanted.normalize_or_zero();
    let got = (at - feet).dot(direction);
    let stuck = (direction != Vec3::ZERO && got < 0.25 * wanted.length() * dt) || out.held_up;
    let holders: Vec<&Solid> = if stuck {
        Grip::holders(at, height, wanted, &solids)
    } else {
        Vec::new()
    };
    let enclosed = || !way_out(at, height, &solids, &|a, b| level_lets(world, a, b));
    grip.step(&holders, &solids, enclosed, dt);
}

/// The ground velocity the walker would steer to, and the axes of its keys.
struct Wanted {
    wanted: Vec3,
    right: Vec3,
    forward: Vec3,
    speed: f32,
    wish: Vec2,
}

impl Wanted {
    fn of(walker: &Walker, cfg: &WalkConfig, input: &WalkInput) -> Self {
        let (sin, cos) = input.yaw.sin_cos();
        let forward = Vec3::new(-sin, 0.0, -cos);
        let right = Vec3::new(cos, 0.0, -sin);
        let wish = input.wish.clamp_length_max(1.0);
        let sprint = if input.sprint && !walker.crouched() {
            cfg.sprint_multiplier
        } else {
            1.0
        };
        let multiplier = if input.speed_multiplier.is_finite() && input.speed_multiplier > 0.0 {
            input.speed_multiplier
        } else {
            1.0
        };
        let speed = cfg.speed * sprint * multiplier;
        Self {
            wanted: (right * wish.x + forward * wish.y) * speed,
            right,
            forward,
            speed,
            wish,
        }
    }
}

/// The walker against the free props beside him (T07-068, [`crate::prop_push`]): those he walks
/// into are pushed, and his way and his velocity lose what would take him into their sides, so he
/// does not climb them. The keys he is left with.
fn push_props(
    walker: &mut Walker,
    gameplay: &mut GameplayWorld,
    world: &dyn SpatialQuery,
    cfg: &WalkConfig,
    input: &WalkInput,
    height: f32,
    dt: f32,
) -> WalkInput {
    let feet = walker.position;
    let props = gameplay.prop_obstacles(feet);
    if props.is_empty() {
        return *input;
    }
    let Wanted {
        wanted,
        right,
        forward,
        speed,
        wish,
    } = Wanted::of(walker, cfg, input);
    for (id, way, into) in prop_push::pushes(wanted, feet, height, &props) {
        gameplay.push_prop(id, way, into, dt, world);
    }
    let allowed = prop_push::limit(wanted, feet, height, &props, dt);
    let velocity = prop_push::limit(walker.velocity, feet, height, &props, dt);
    walker.velocity.x = velocity.x;
    walker.velocity.z = velocity.z;
    WalkInput {
        wish: if speed > 0.0 {
            Vec2::new(allowed.dot(right), allowed.dot(forward)) / speed
        } else {
            wish
        },
        ..*input
    }
}

/// Whether the level lets the walker's body from `from` to `to` (its upper part: what is lower he
/// steps onto).
fn level_lets(world: &dyn SpatialQuery, from: Vec3, to: Vec3) -> bool {
    let shape = Shape::Capsule {
        half_height: 0.3,
        radius: 0.45,
    };
    let filter = QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    };
    let delta = to - from;
    !matches!(
        world.shapecast(&shape, from + Vec3::Y * 1.3, delta, &filter),
        Ok(Some(hit)) if !(hit.started_overlapping && hit.normal.dot(delta) >= 0.0)
    )
}
