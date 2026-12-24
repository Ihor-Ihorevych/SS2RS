//! A loose prop as its own hulls (T09-814): the shapes its sweeps take, the axis it rolls about
//! and the pose it comes to lie in.
//!
//! **What the original does.** A prop with a body is a rigid body of the physics with the
//! primitive hulls of its model's mechanism, its mass and the diagonal of its inertia
//! (`docs/re/wld-physics.md`), so contacts and gravity turn it until it lies.
//!
//! **What this is.** A stand-in with no solver: the hulls are swept together and never part
//! against part ([`crate::free_body`]), the turning is made from the velocity, and the pose at
//! rest is chosen here. A prop of several hulls lies on the side of its own frame.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};

use crate::free_body::{Whole, shrunk};
use crate::prop_hulls::{HullKind, PlacedHull};

/// The most hulls a prop is swept as; one with more is swept as the ball, for each hull is a cast.
pub(crate) const MAX_PARTS: usize = 8;
/// An axis whose upward part is under this lies: it is swept as a capsule.
const LYING: f32 = 0.7;
/// An axis whose upward part is under this rolls (about 17 degrees from level).
const ROLLS: f32 = 0.3;

/// How many times its thickness a single hull may be long and still be swept as itself.
const COMPACT: f32 = 4.0;

/// Whether `hull` is a trunk, a plank or a pole.
fn long(hull: &PlacedHull) -> bool {
    match hull.kind {
        HullKind::Sphere { .. } => false,
        HullKind::Box { half } => half.max_element() > COMPACT * half.min_element(),
        HullKind::Capsule {
            half_length,
            radius,
        }
        | HullKind::Cylinder {
            half_length,
            radius,
        } => half_length > COMPACT * radius,
    }
}

/// What a free prop with `hulls`, its origin at `position`, is swept as; empty for one that moves
/// as the ball: one of too many hulls, or a single long one. Measured on the levels' woken props
/// (`tests/prop_rest.rs`): the logs of `2_3_branchester`, which lie into each other in their
/// piles, were thrown out of the level when they were swept as long as they are.
pub(crate) fn parts(hulls: &[PlacedHull], position: Vec3) -> Vec<Whole> {
    match hulls {
        [one] if long(one) => Vec::new(),
        _ => shapes(hulls, position),
    }
}

/// Every hull of `hulls` as a shape that can probe the world. A cylinder, which cannot, is the capsule
/// inside it when it lies (the same side, so it rolls with no corners) and the box round it when
/// it stands. Empty for more than [`MAX_PARTS`].
fn shapes(hulls: &[PlacedHull], position: Vec3) -> Vec<Whole> {
    if hulls.len() > MAX_PARTS {
        return Vec::new();
    }
    hulls
        .iter()
        .map(|hull| {
            let shape = match hull.kind {
                HullKind::Cylinder {
                    half_length,
                    radius,
                } => {
                    let axis = hull.rotation * Vec3::Y;
                    if half_length > radius && axis.y.abs() < LYING {
                        Shape::TurnedCapsule {
                            half_height: half_length - radius,
                            radius,
                            rotation: hull.rotation,
                        }
                    } else {
                        Shape::TurnedBox {
                            half_extents: Vec3::new(radius, half_length, radius),
                            // Without the roll about the axis: the corners would lift it.
                            rotation: Quat::from_rotation_arc(Vec3::Y, axis.normalize()),
                        }
                    }
                }
                _ => hull.shape(),
            };
            Whole {
                shape,
                middle: hull.position - position,
            }
        })
        .collect()
}

/// The lowest point of what `hulls` are swept as; `or` for those swept as the ball.
pub(crate) fn foot(hulls: &[PlacedHull], or: f32) -> f32 {
    parts(hulls, Vec3::ZERO)
        .iter()
        .map(|p| p.shape.bounds_at(p.middle).min.y)
        .reduce(f32::min)
        .unwrap_or(or)
}

/// Whether no hull of `hulls` is inside anything `filter` sees.
pub(crate) fn clear<S: SpatialQuery + ?Sized>(
    physics: &S,
    hulls: &[PlacedHull],
    filter: &QueryFilter,
) -> bool {
    let mut found = Vec::new();
    shapes(hulls, Vec3::ZERO).iter().all(|part| {
        found.clear();
        physics
            .overlap(&shrunk(part.shape), part.middle, filter, &mut found)
            .is_ok()
            && found.is_empty()
    })
}

/// The level axis a prop rolls about: that of one long round hull that lies.
pub(crate) fn rolling_axis(hulls: &[PlacedHull]) -> Option<Vec3> {
    let [hull] = hulls else {
        return None;
    };
    let (HullKind::Capsule {
        half_length,
        radius,
    }
    | HullKind::Cylinder {
        half_length,
        radius,
    }) = hull.kind
    else {
        return None;
    };
    let axis = hull.rotation * Vec3::Y;
    if half_length <= radius || long(hull) || axis.y.abs() >= ROLLS {
        return None;
    }
    Vec3::new(axis.x, 0.0, axis.z).try_normalize()
}

/// The pose a prop turned by `rotation`, whose hulls are `hulls`, comes to lie in: a box on the
/// face nearest to down; a round hull upright while its middle is over its end, else on its side
/// at whatever roll it has; a ball as it is; several hulls on the side of the prop's own frame.
pub(crate) fn rest_rotation(hulls: &[PlacedHull], rotation: Quat) -> Quat {
    let [hull] = hulls else {
        return flattened(rotation, rotation);
    };
    match hull.kind {
        HullKind::Sphere { .. } => rotation,
        HullKind::Box { .. } => flattened(rotation, hull.rotation),
        HullKind::Capsule {
            half_length,
            radius,
        }
        | HullKind::Cylinder {
            half_length,
            radius,
        } => {
            let axis = (hull.rotation * Vec3::Y).normalize();
            let tips = half_length / half_length.hypot(radius);
            let to = if axis.y.abs() > tips {
                Vec3::Y * axis.y.signum()
            } else {
                Vec3::new(axis.x, 0.0, axis.z)
                    .try_normalize()
                    .unwrap_or(axis)
            };
            (Quat::from_rotation_arc(axis, to) * rotation).normalize()
        }
    }
}

/// `rotation` after the least turn that lays flat the side of `frame` nearest to level.
fn flattened(rotation: Quat, frame: Quat) -> Quat {
    let up = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .flat_map(|a| [frame * a, frame * -a])
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or(Vec3::Y);
    (Quat::from_rotation_arc(up.normalize(), Vec3::Y) * rotation).normalize()
}

#[cfg(test)]
#[path = "prop_body_tests.rs"]
mod tests;
