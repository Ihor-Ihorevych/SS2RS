//! Turned boxes and capsules as the **probes** of casts and overlaps, and box probes against turned
//! colliders (T07-046, RFC 0007 amendment 4). The static world answers them in [`crate::spatial`];
//! this is the half against moving colliders. Upright probes do not come here.
//!
//! * A turned capsule is a segment with a radius, which [`Solid`] sweeps already.
//! * A box against a sphere or a capsule is the same sweep with the roles turned round.
//! * A box against a box: the separating axis test in motion over the 15 axes.
//! * A box against a cylinder: the distance between the two (Gilbert, Johnson and Keerthi) and
//!   advancing by it over the approach speed.

use crate::geometry::{Aabb, Capsule, Obb};
use crate::query::Shape;
use crate::turned::{Contact, Solid, capsule_axis};
use ss2_core::math::{Quat, Vec3};

/// A gap smaller than this is a touch.
const TOUCH: f32 = 1e-4;
/// An approach slower than this never arrives.
const GRAZE: f32 = 1e-6;
/// The most advances of one cast.
const ADVANCES: usize = 64;
/// The most steps of one distance.
const STEPS: usize = 32;

/// A probe that is answered here.
pub(crate) enum Probe {
    /// A box, turned or not.
    Box(Obb),
    /// A turned capsule: the ends of its axis and its radius.
    Capsule(Capsule),
}

impl Probe {
    /// `shape` at `at` as a probe of a **turned** collider, or as a turned probe of any collider.
    /// `None` for the shapes that have their own closed forms, and for a cylinder.
    pub(crate) fn of(shape: &Shape, at: Vec3) -> Option<Self> {
        match *shape {
            Shape::Box { half_extents } => {
                Some(Self::Box(Obb::new(at, half_extents, Quat::IDENTITY)))
            }
            Shape::TurnedBox {
                half_extents,
                rotation,
            } => Some(Self::Box(Obb::new(at, half_extents, rotation))),
            Shape::TurnedCapsule {
                half_height,
                radius,
                rotation,
            } => {
                let (a, b) = capsule_axis(at, rotation, half_height);
                Some(Self::Capsule(Capsule::new(a, b, radius)))
            }
            Shape::Sphere { .. } | Shape::Capsule { .. } | Shape::Cylinder { .. } => None,
        }
    }

    /// Move the probe by `delta` against `target`. [`Contact::point`] is the contact on the target
    /// for a capsule and the box's centre at the hit for a box, as for the upright probes.
    pub(crate) fn sweep(&self, target: &Solid, delta: Vec3) -> Option<Contact> {
        match *self {
            Self::Capsule(k) => target.sweep(k.a, k.b, k.radius, delta),
            Self::Box(probe) => {
                let contact = match *target {
                    Solid::Capsule(k) => {
                        let back = Solid::Box(probe).sweep(k.a, k.b, k.radius, -delta)?;
                        Contact {
                            normal: -back.normal,
                            ..back
                        }
                    }
                    Solid::Box(other) => sweep_boxes(&probe, &other, delta)?,
                    Solid::Cylinder { .. } => sweep_box_cylinder(&probe, target, delta)?,
                };
                let travel = delta.normalize_or_zero() * contact.distance;
                Some(Contact {
                    point: probe.center + travel,
                    ..contact
                })
            }
        }
    }

    /// Whether the probe touches `target`.
    pub(crate) fn overlaps(&self, target: &Solid) -> bool {
        match *self {
            Self::Capsule(k) => target.probe_segment(k.a, k.b).0 <= k.radius,
            Self::Box(probe) => match *target {
                Solid::Capsule(k) => Solid::Box(probe).probe_segment(k.a, k.b).0 <= k.radius,
                Solid::Box(other) => sweep_boxes(&probe, &other, Vec3::ZERO).is_some(),
                Solid::Cylinder { .. } => distance(&probe, target).is_none_or(|(d, _)| d <= TOUCH),
            },
        }
    }
}

/// A collider's shape at `at` as a solid, upright and axis-aligned ones too.
pub(crate) fn solid_of(shape: &Shape, at: Vec3) -> Solid {
    match *shape {
        Shape::Sphere { radius } => Solid::Capsule(Capsule::new(at, at, radius)),
        Shape::Capsule {
            half_height,
            radius,
        } => {
            let up = Vec3::Y * half_height;
            Solid::Capsule(Capsule::new(at - up, at + up, radius))
        }
        Shape::Box { half_extents } => Solid::Box(Obb::new(at, half_extents, Quat::IDENTITY)),
        Shape::TurnedBox {
            half_extents,
            rotation,
        } => Solid::Box(Obb::new(at, half_extents, rotation)),
        Shape::Cylinder {
            half_height,
            radius,
            rotation,
        } => Solid::Cylinder {
            center: at,
            rotation,
            half_height,
            radius,
        },
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        } => {
            let (a, b) = capsule_axis(at, rotation, half_height);
            Solid::Capsule(Capsule::new(a, b, radius))
        }
    }
}

/// The axis-aligned box round a probe's whole sweep.
pub(crate) fn swept_bounds(start: &Aabb, delta: Vec3) -> Aabb {
    start.union(&Aabb::new(start.min + delta, start.max + delta))
}

fn axes(b: &Obb) -> [Vec3; 3] {
    [Vec3::X, Vec3::Y, Vec3::Z].map(|a| b.rotation * a)
}

/// Half the length of a box's shadow on `axis`.
fn shadow(axes: &[Vec3; 3], half: Vec3, axis: Vec3) -> f32 {
    axes[0].dot(axis).abs() * half.x
        + axes[1].dot(axis).abs() * half.y
        + axes[2].dot(axis).abs() * half.z
}

/// The separating axis test of two boxes while `mine` moves by `delta` (as
/// [`crate::spatial::Triangle::sweep_aabb`] does for a triangle). `point` is left at zero.
fn sweep_boxes(mine: &Obb, other: &Obb, delta: Vec3) -> Option<Contact> {
    let (a, b) = (axes(mine), axes(other));
    let mut candidates = [Vec3::ZERO; 15];
    candidates[..3].copy_from_slice(&a);
    candidates[3..6].copy_from_slice(&b);
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            candidates[6 + i * 3 + j] = x.cross(*y);
        }
    }
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    let mut enter_normal = Vec3::ZERO;
    let mut overlapping = true;
    let (mut least, mut way_out) = (f32::INFINITY, Vec3::Y);
    for axis in candidates {
        // Parallel edges span no axis.
        if axis.length_squared() <= 1e-10 {
            continue;
        }
        let axis = axis.normalize();
        let (center, reach) = (mine.center.dot(axis), shadow(&a, mine.half_extents, axis));
        let (at, width) = (other.center.dot(axis), shadow(&b, other.half_extents, axis));
        let (lo, hi) = (at - width, at + width);
        let (push_up, push_down) = (hi - (center - reach), (center + reach) - lo);
        if push_up <= 0.0 || push_down <= 0.0 {
            overlapping = false;
        } else {
            let (depth, out) = if push_up < push_down {
                (push_up, axis)
            } else {
                (push_down, -axis)
            };
            if depth < least {
                least = depth;
                way_out = out;
            }
        }
        let v = delta.dot(axis);
        if v == 0.0 {
            if push_up <= 0.0 || push_down <= 0.0 {
                return None;
            }
            continue;
        }
        let (t0, t1, normal) = if v > 0.0 {
            (
                (lo - (center + reach)) / v,
                (hi - (center - reach)) / v,
                -axis,
            )
        } else {
            (
                (hi - (center - reach)) / v,
                (lo - (center + reach)) / v,
                axis,
            )
        };
        if t0 > enter {
            enter = t0;
            enter_normal = normal;
        }
        exit = exit.min(t1);
    }
    let contact = |distance, normal, overlapping| Contact {
        distance,
        point: Vec3::ZERO,
        normal,
        overlapping,
    };
    if overlapping {
        return Some(contact(0.0, way_out, true));
    }
    if !(0.0..=1.0).contains(&enter) || enter >= exit {
        return None;
    }
    Some(contact(enter * delta.length(), enter_normal, false))
}

/// The point of a box or a cylinder furthest along `direction`.
fn support(solid: &Solid, direction: Vec3) -> Vec3 {
    match *solid {
        Solid::Box(b) => {
            let local = b.rotation.inverse() * direction;
            let corner = Vec3::new(
                b.half_extents.x.copysign(local.x),
                b.half_extents.y.copysign(local.y),
                b.half_extents.z.copysign(local.z),
            );
            b.center + b.rotation * corner
        }
        Solid::Cylinder {
            center,
            rotation,
            half_height,
            radius,
        } => {
            let up = rotation.normalize() * Vec3::Y;
            let along = direction.dot(up);
            // Along the axis what is left is rounding, in no direction across it: the middle of
            // the end is as far as any point of it.
            let side = direction - up * along;
            let across = if side.length_squared() > direction.length_squared() * 1e-8 {
                side.normalize()
            } else {
                Vec3::ZERO
            };
            center + up * half_height.copysign(along) + across * radius
        }
        Solid::Capsule(k) => {
            let end = if (k.b - k.a).dot(direction) > 0.0 {
                k.b
            } else {
                k.a
            };
            end + direction.normalize_or_zero() * k.radius
        }
    }
}

/// The point nearest the origin of the flat piece through `points` (one to four of them), when it
/// lies between them; `None` outside it or when the points do not span a piece of that order.
fn nearest_within(points: &[Vec3]) -> Option<Vec3> {
    let first = points[0];
    let count = points.len() - 1;
    let mut edges = [Vec3::ZERO; 3];
    for (edge, p) in edges.iter_mut().zip(&points[1..]) {
        *edge = *p - first;
    }
    // Four points near one plane span nothing: the elimination would put the origin in them.
    let [x, y, z] = edges;
    if count == 3 && x.dot(y.cross(z)).abs() <= 1e-4 * x.length() * y.length() * z.length() {
        return None;
    }
    // The normal equations of the projection, solved by elimination.
    let mut rows = [[0.0_f64; 4]; 3];
    for i in 0..count {
        for j in 0..count {
            rows[i][j] = edges[i].as_dvec3().dot(edges[j].as_dvec3());
        }
        rows[i][3] = -edges[i].as_dvec3().dot(first.as_dvec3());
    }
    for c in 0..count {
        let scale = edges[c].as_dvec3().length_squared();
        if rows[c][c].abs() <= scale * 1e-10 {
            return None;
        }
        for r in 0..count {
            if r != c {
                let f = rows[r][c] / rows[c][c];
                let pivot = rows[c];
                for (value, from) in rows[r].iter_mut().zip(pivot).skip(c) {
                    *value -= f * from;
                }
            }
        }
    }
    let mut rest = 1.0;
    let mut point = first.as_dvec3();
    for i in 0..count {
        let weight = rows[i][3] / rows[i][i];
        if weight < -1e-7 {
            return None;
        }
        rest -= weight;
        point += edges[i].as_dvec3() * weight;
    }
    (rest >= -1e-7).then(|| point.as_vec3())
}

/// The distance between a box and another convex solid and the direction from the solid to the
/// box; `None` when they share a point.
fn distance(mine: &Obb, other: &Solid) -> Option<(f32, Vec3)> {
    let mine = Solid::Box(*mine);
    let point = |d: Vec3| support(&mine, d) - support(other, -d);
    // A simplex of the difference of the two, and the point of it nearest the origin.
    let mut simplex = [Vec3::ZERO; 4];
    simplex[0] = point(Vec3::X);
    let mut count = 1;
    let mut nearest = simplex[0];
    for _ in 0..STEPS {
        let length = nearest.length();
        if length <= TOUCH * 0.1 {
            return None;
        }
        let next = point(-nearest);
        // Nothing of the difference is much nearer than the nearest point found.
        if length - next.dot(nearest) / length <= TOUCH * 0.1 {
            break;
        }
        // The nearest point of the simplex with the new corner; the corners it rests on stay.
        let mut all = [next; 4];
        all[1..=count.min(3)].copy_from_slice(&simplex[..count.min(3)]);
        let size = count.min(3) + 1;
        let mut best: Option<(Vec3, u32)> = None;
        for set in 1_u32..(1 << size) {
            let mut piece = [Vec3::ZERO; 4];
            let mut n = 0;
            for (i, p) in all[..size].iter().enumerate() {
                if set & (1 << i) != 0 {
                    piece[n] = *p;
                    n += 1;
                }
            }
            if let Some(p) = nearest_within(&piece[..n])
                && best.is_none_or(|(b, _)| p.length_squared() < b.length_squared())
            {
                best = Some((p, set));
            }
        }
        let (p, set) = best?;
        if p.length_squared() >= nearest.length_squared() {
            break;
        }
        nearest = p;
        count = 0;
        for (i, corner) in all[..size].iter().enumerate() {
            if set & (1 << i) != 0 {
                simplex[count] = *corner;
                count += 1;
            }
        }
        if count == 4 {
            return None;
        }
    }
    let length = nearest.length();
    Some((length, nearest / length))
}

/// The shortest way for the box out of the cylinder, among the axes of the two and the line
/// between their middles.
fn way_out(mine: &Obb, other: &Solid) -> Vec3 {
    let Solid::Cylinder {
        center, rotation, ..
    } = *other
    else {
        return Vec3::Y;
    };
    let up = rotation.normalize() * Vec3::Y;
    let between = mine.center - center;
    let [x, y, z] = axes(mine);
    let radial = (between - up * between.dot(up)).normalize_or_zero();
    let mine = Solid::Box(*mine);
    let mut best = (f32::INFINITY, Vec3::Y);
    for axis in [x, y, z, up, radial, between.normalize_or_zero()] {
        for n in [axis, -axis] {
            if n == Vec3::ZERO {
                continue;
            }
            let depth = support(other, n).dot(n) - support(&mine, -n).dot(n);
            if depth < best.0 {
                best = (depth, n);
            }
        }
    }
    best.1
}

/// A box moved by `delta` against a cylinder. `point` is left at zero.
fn sweep_box_cylinder(mine: &Obb, other: &Solid, delta: Vec3) -> Option<Contact> {
    let length = delta.length();
    let direction = delta.normalize_or_zero();
    let contact = |distance, normal, overlapping| Contact {
        distance,
        point: Vec3::ZERO,
        normal,
        overlapping,
    };
    let mut travel = 0.0_f32;
    let mut normal = -direction;
    for step in 0..ADVANCES {
        let moved = Obb {
            center: mine.center + direction * travel,
            ..*mine
        };
        let Some((gap, away)) = distance(&moved, other) else {
            return Some(if step == 0 {
                contact(0.0, way_out(mine, other), true)
            } else {
                contact(travel, normal, false)
            });
        };
        normal = away;
        let approach = -direction.dot(normal);
        if approach <= GRAZE {
            return None;
        }
        if gap <= TOUCH || step + 1 == ADVANCES {
            return Some(contact(travel, normal, false));
        }
        travel += gap / approach;
        if travel > length {
            return None;
        }
    }
    None
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
