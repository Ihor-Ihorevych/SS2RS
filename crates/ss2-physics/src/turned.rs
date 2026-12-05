//! Turned solids as moving colliders (T09-145, RFC 0007 amendment 2): a box, a cylinder and a
//! capsule that are not axis aligned, which is what the mechanism hulls of the game's models are.
//!
//! All three are convex, so one rule answers every cast: the signed distance from the probe's
//! axis (a point for a sphere, a segment for an upright capsule) to the solid is a convex function
//! both along the axis (found by a ternary search) and along the path, where advancing by the gap
//! over the approach speed never passes the contact and converges on it. Rays are solved in the
//! solid's own frame.

use crate::geometry::{Aabb, Capsule, Obb, Ray, RayHit, closest_on_segment};
use ss2_core::math::{Quat, Vec3};

/// A gap smaller than this is a touch.
const TOUCH: f32 = 1e-4;
/// A shape that starts this deep in a solid starts overlapping.
const DEPTH: f32 = 1e-5;
/// An approach slower than this (the cosine of the path against the normal) never arrives.
const GRAZE: f32 = 1e-6;
/// The most advances of one cast.
const ADVANCES: usize = 64;
/// The steps of the search along a probe's axis (each keeps two thirds of it).
const SEARCH: usize = 30;

/// A convex solid placed in the world.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Solid {
    /// A turned box.
    Box(Obb),
    /// A cylinder along its turned Y axis.
    Cylinder {
        /// The centre.
        center: Vec3,
        /// The orientation.
        rotation: Quat,
        /// Half its length.
        half_height: f32,
        /// Its radius.
        radius: f32,
    },
    /// A capsule, its axis in the world.
    Capsule(Capsule),
}

/// Where a swept probe met a solid.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Contact {
    /// The travel to the contact.
    pub distance: f32,
    /// The contact point on the solid.
    pub point: Vec3,
    /// The normal away from the solid.
    pub normal: Vec3,
    /// The probe began inside.
    pub overlapping: bool,
}

/// The two ends of a turned capsule's axis.
pub(crate) fn capsule_axis(center: Vec3, rotation: Quat, half_height: f32) -> (Vec3, Vec3) {
    let up = rotation.normalize() * Vec3::Y * half_height;
    (center - up, center + up)
}

/// Half the size of the axis-aligned box around a cylinder turned by `rotation`.
pub(crate) fn cylinder_reach(rotation: Quat, half_height: f32, radius: f32) -> Vec3 {
    let u = rotation.normalize() * Vec3::Y;
    let across = (Vec3::ONE - u * u).max(Vec3::ZERO);
    u.abs() * half_height + Vec3::new(across.x.sqrt(), across.y.sqrt(), across.z.sqrt()) * radius
}

/// The signed distance from `p` (in the box's frame) to a box of half size `half`, and the
/// outward normal there.
fn box_probe(half: Vec3, p: Vec3) -> (f32, Vec3) {
    let q = p.abs() - half;
    let out = p - p.clamp(-half, half);
    let gap = out.length();
    if gap > 0.0 {
        return (gap, out / gap);
    }
    // Inside: out through the nearest face.
    let axis = if q.x >= q.y && q.x >= q.z {
        0
    } else if q.y >= q.z {
        1
    } else {
        2
    };
    let mut normal = Vec3::ZERO;
    normal[axis] = if p[axis] < 0.0 { -1.0 } else { 1.0 };
    (q[axis], normal)
}

/// The same for a cylinder along Y.
fn cylinder_probe(half_height: f32, radius: f32, p: Vec3) -> (f32, Vec3) {
    let flat = Vec3::new(p.x, 0.0, p.z);
    let from_axis = flat.length();
    let side = flat.try_normalize().unwrap_or(Vec3::X);
    let cap = Vec3::new(0.0, if p.y < 0.0 { -1.0 } else { 1.0 }, 0.0);
    let radial = from_axis - radius;
    let axial = p.y.abs() - half_height;
    if radial <= 0.0 && axial <= 0.0 {
        return if radial > axial {
            (radial, side)
        } else {
            (axial, cap)
        };
    }
    let out = side * radial.max(0.0) + cap * axial.max(0.0);
    let gap = out.length();
    (gap, out.try_normalize().unwrap_or(side))
}

impl Solid {
    /// The axis-aligned box around the solid.
    fn bounds(&self) -> Aabb {
        match *self {
            Self::Box(b) => b.bounding_aabb(),
            Self::Cylinder {
                center,
                rotation,
                half_height,
                radius,
            } => Aabb::from_center_half(center, cylinder_reach(rotation, half_height, radius)),
            Self::Capsule(k) => Aabb::new(
                k.a.min(k.b) - Vec3::splat(k.radius),
                k.a.max(k.b) + Vec3::splat(k.radius),
            ),
        }
    }

    /// The signed distance from `p` to the surface (negative inside) and the outward normal.
    pub(crate) fn probe(&self, p: Vec3) -> (f32, Vec3) {
        match *self {
            Self::Box(b) => {
                let (d, n) = box_probe(b.half_extents, b.rotation.inverse() * (p - b.center));
                (d, b.rotation * n)
            }
            Self::Cylinder {
                center,
                rotation,
                half_height,
                radius,
            } => {
                let turn = rotation.normalize();
                let (d, n) = cylinder_probe(half_height, radius, turn.inverse() * (p - center));
                (d, turn * n)
            }
            Self::Capsule(k) => {
                let away = p - closest_on_segment(k.a, k.b, p);
                (
                    away.length() - k.radius,
                    away.try_normalize().unwrap_or(Vec3::Y),
                )
            }
        }
    }

    /// The point of the segment `a..b` nearest to the solid (deepest in it): the signed distance
    /// there, the point and the normal.
    pub(crate) fn probe_segment(&self, a: Vec3, b: Vec3) -> (f32, Vec3, Vec3) {
        let at = |t: f32| a + (b - a) * t;
        if (b - a).length_squared() <= 1e-12 {
            let (d, n) = self.probe(a);
            return (d, a, n);
        }
        let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
        for _ in 0..SEARCH {
            let third = (hi - lo) / 3.0;
            let (m1, m2) = (lo + third, hi - third);
            if self.probe(at(m1)).0 < self.probe(at(m2)).0 {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let mut best = at((lo + hi) * 0.5);
        for end in [a, b] {
            if self.probe(end).0 < self.probe(best).0 {
                best = end;
            }
        }
        let (d, n) = self.probe(best);
        (d, best, n)
    }

    /// The segment `a..b` grown by `radius`, moved by `delta`: where it first meets the solid.
    pub(crate) fn sweep(&self, a: Vec3, b: Vec3, radius: f32, delta: Vec3) -> Option<Contact> {
        let length = delta.length();
        let direction = delta.try_normalize().unwrap_or(Vec3::ZERO);
        // Nothing is met before the probe's own box reaches the solid's: most casts end here, and
        // the rest start their advance there.
        let bounds = self.bounds();
        let reach = (b - a).abs() * 0.5 + Vec3::splat(radius + TOUCH);
        let grown = Aabb::new(bounds.min - reach, bounds.max + reach);
        let middle = (a + b) * 0.5;
        let mut travel = 0.0_f32;
        if !grown.contains_point(middle) {
            travel = grown.raycast(&Ray::new(middle, delta)?, length)?.t;
        }
        for step in 0..ADVANCES {
            let shift = direction * travel;
            let (d, on_axis, normal) = self.probe_segment(a + shift, b + shift);
            let gap = d - radius;
            let contact = |overlapping| Contact {
                distance: if overlapping { 0.0 } else { travel },
                point: on_axis - normal * radius,
                normal,
                overlapping,
            };
            if step == 0 && travel == 0.0 && gap < -DEPTH {
                return Some(contact(true));
            }
            let approach = -direction.dot(normal);
            if approach <= GRAZE {
                return None;
            }
            if gap <= TOUCH || step + 1 == ADVANCES {
                return Some(contact(false));
            }
            travel += gap / approach;
            if travel > length {
                return None;
            }
        }
        None
    }

    /// Cast a ray, at most `max_t` long.
    pub(crate) fn raycast(&self, ray: &Ray, max_t: f32) -> Option<RayHit> {
        match *self {
            Self::Box(b) => b.raycast(ray, max_t),
            Self::Capsule(k) => k.raycast(ray, max_t),
            Self::Cylinder {
                center,
                rotation,
                half_height,
                radius,
            } => {
                let turn = rotation.normalize();
                let inverse = turn.inverse();
                let (o, d) = (inverse * (ray.origin - center), inverse * ray.dir);
                if cylinder_probe(half_height, radius, o).0 < 0.0 {
                    return Some(RayHit {
                        t: 0.0,
                        point: ray.origin,
                        normal: -ray.dir,
                        inside: true,
                    });
                }
                let mut best: Option<(f32, Vec3)> = None;
                let mut take = |t: f32, normal: Vec3| {
                    if t >= -DEPTH && t <= max_t && best.is_none_or(|(b, _)| t < b) {
                        best = Some((t.max(0.0), normal));
                    }
                };
                // The side.
                let qa = d.x * d.x + d.z * d.z;
                if qa > 1e-12 {
                    let qb = o.x * d.x + o.z * d.z;
                    let qc = o.x * o.x + o.z * o.z - radius * radius;
                    let disc = qb * qb - qa * qc;
                    if disc >= 0.0 {
                        let t = (-qb - disc.sqrt()) / qa;
                        let p = o + d * t;
                        if p.y.abs() <= half_height {
                            take(
                                t,
                                Vec3::new(p.x, 0.0, p.z).try_normalize().unwrap_or(Vec3::X),
                            );
                        }
                    }
                }
                // The two ends: only the one the ray comes towards.
                if d.y.abs() > 1e-12 {
                    let face = if d.y > 0.0 { -1.0 } else { 1.0 };
                    let t = (face * half_height - o.y) / d.y;
                    let p = o + d * t;
                    if p.x * p.x + p.z * p.z <= radius * radius {
                        take(t, Vec3::new(0.0, face, 0.0));
                    }
                }
                best.map(|(t, normal)| RayHit {
                    t,
                    point: ray.point_at(t),
                    normal: turn * normal,
                    inside: false,
                })
            }
        }
    }
}

#[cfg(test)]
#[path = "turned_tests.rs"]
mod tests;
