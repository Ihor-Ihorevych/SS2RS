//! Outline shadows (roadmap T04-011): the engine's best shadow quality, where a character's shadow has its shape.
//!
//! The character is drawn from the side of the light around it into a small picture, and the picture is laid on the
//! level's surfaces under it, which it darkens by the average light as the disc of [`crate::blob_shadow`] does. The
//! light's direction is first leaned towards straight up (or down, for light from below) by the quality's `slant`:
//! at 1 the shadow falls where the light throws it, at 0 right under the character. The shadow reaches as far below the
//! character as its box is long across. It is drawn on the level's collision surfaces, as the original's is.
//!
//! The numbers (slant, screen shares) are the settings screen's own for its two best levels. **Chosen here:** the
//! picture's size is half the original's; the shadow fades in a line to nothing over its reach; the box is around the
//! bones as they are posed, with a margin for the flesh; the picture goes to the characters that are largest on the
//! screen and the rest keep the disc. **Not drawn:** what a character holds and what its materials blend (glows).

use std::ops::Range;

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::geometry::Aabb as Region;
use ss2_physics::query::{QueryFilter, QueryWorld};
use ss2_render::Outline;
use ss2_render_api::particles::ParticleVertex;
use ss2_render_api::quality::ShadowQuality;

use crate::blob_shadow::{Light, vertex_bytes};

/// How outline shadows are drawn at a quality.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Style {
    /// Pixels a side of one picture.
    pub(crate) side: u32,
    /// How much of the light's own direction the shadow has.
    pub(crate) slant: f32,
    /// The screen share below which there is no shadow, and the one from which it is whole.
    pub(crate) cull: f32,
    pub(crate) fade: f32,
}

/// The style of `quality`; `None`: it has the disc (or nothing).
pub(crate) fn style(quality: ShadowQuality) -> Option<Style> {
    match quality {
        ShadowQuality::Off | ShadowQuality::Low => None,
        ShadowQuality::Medium => Some(Style {
            side: 256,
            slant: 0.75,
            cull: 0.02,
            fade: 0.03,
        }),
        ShadowQuality::High => Some(Style {
            side: 512,
            slant: 1.0,
            cull: 0.01,
            fade: 0.01,
        }),
    }
}

/// The most surface triangles one shadow is laid on. That of Kwongo falls on some 3200 of his arena's.
const MAX_SURFACES: usize = 4096;
/// A surface turned further from the light than this (the cosine) takes no shadow.
const GRAZING: f32 = 0.1;
/// The margin around the bones, as a share of their box's diagonal.
const FLESH: f32 = 0.1;

/// The light's view of one character.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View {
    /// World to light space: z towards the light.
    to_light: Mat4,
    min: Vec3,
    max: Vec3,
    /// How far below `min.z` the shadow reaches.
    reach: f32,
}

/// The unit direction towards the light, leaned to the vertical.
fn leaned(towards: Vec3, slant: f32) -> Option<Vec3> {
    let pole = if towards.y < 0.0 { -1.0 } else { 1.0 };
    Vec3::new(
        towards.x * slant,
        pole + (towards.y - pole) * slant,
        towards.z * slant,
    )
    .try_normalize()
}

impl View {
    /// The view of a character whose bones are at `points`, for a picture of `side` pixels.
    pub(crate) fn new(points: &[Vec3], towards: Vec3, style: &Style) -> Option<Self> {
        let z = leaned(towards, style.slant)?;
        let helper = if z.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let x = z.cross(helper).try_normalize()?;
        let y = z.cross(x);
        let to_light = Mat4::from_cols(
            Vec3::new(x.x, y.x, z.x).extend(0.0),
            Vec3::new(x.y, y.y, z.y).extend(0.0),
            Vec3::new(x.z, y.z, z.z).extend(0.0),
            Vec3::ZERO.extend(1.0),
        );
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for p in points {
            let p = to_light.transform_point3(*p);
            min = min.min(p);
            max = max.max(p);
        }
        let diagonal = (max - min).length();
        if !diagonal.is_finite() || diagonal < 1e-3 {
            return None;
        }
        // One pixel of the picture's rim stays empty.
        let margin = diagonal * FLESH + diagonal * 2.0 / style.side as f32;
        Some(Self {
            to_light,
            min: min - margin,
            max: max + margin,
            reach: diagonal,
        })
    }

    /// World to the picture's clip space.
    pub(crate) fn view_projection(&self) -> Mat4 {
        let size = self.max - self.min;
        let centre = (self.max + self.min) * 0.5;
        // Depth is not used: everything is put halfway.
        let squash = Mat4::from_cols(
            Vec3::new(2.0 / size.x, 0.0, 0.0).extend(0.0),
            Vec3::new(0.0, 2.0 / size.y, 0.0).extend(0.0),
            Vec3::ZERO.extend(0.0),
            Vec3::new(-2.0 * centre.x / size.x, -2.0 * centre.y / size.y, 0.5).extend(1.0),
        );
        squash * self.to_light
    }

    /// Whether the shadow can fall on `triangle`: `false` when it is wholly on the far side of one side of the space.
    fn can_reach(&self, triangle: &[Vec3; 3]) -> bool {
        let (low, high) = bounds(triangle.map(|p| self.to_light.transform_point3(p)));
        let floor = self.min - Vec3::Z * self.reach;
        high.cmpge(floor).all() && low.cmple(self.max).all()
    }

    /// The world box of the space the shadow can fall in.
    fn region(&self) -> (Vec3, Vec3) {
        let back = self.to_light.transpose();
        let low = self.min - Vec3::Z * self.reach;
        let corners = (0..8).map(|i| {
            let pick = |bit: u32, a: f32, b: f32| if i >> bit & 1 == 0 { a } else { b };
            back.transform_point3(Vec3::new(
                pick(0, low.x, self.max.x),
                pick(1, low.y, self.max.y),
                pick(2, low.z, self.max.z),
            ))
        });
        corners.fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(a, b), p| (a.min(p), b.max(p)),
        )
    }
}

/// The least and the greatest corner of a triangle.
fn bounds(points: [Vec3; 3]) -> (Vec3, Vec3) {
    let [a, b, c] = points;
    (a.min(b).min(c), a.max(b).max(c))
}

/// The surfaces of `world`'s static part the shadow of `view` can fall on, as triangles.
pub(crate) fn surfaces(world: &QueryWorld, view: &View) -> Vec<[Vec3; 3]> {
    let (min, max) = view.region();
    let mut out = Vec::new();
    let region = Region { min, max };
    world.static_triangles(&region, QueryFilter::default().mask, &mut |t| {
        // Most of what is near a character is outside the space its shadow falls in.
        if out.len() < MAX_SURFACES && view.can_reach(&t) {
            out.push(t);
        }
    });
    out
}

/// The most corners a triangle has after the six sides and the line where the fading starts: each adds at most one.
const MAX_CORNERS: usize = 3 + 6 + 1;

/// What is left of a triangle, on the stack: thousands are cut in a frame.
#[derive(Clone, Copy)]
struct Polygon {
    corners: [Vec3; MAX_CORNERS],
    len: usize,
}

impl Polygon {
    fn new(points: &[Vec3]) -> Self {
        let mut polygon = Self {
            corners: [Vec3::ZERO; MAX_CORNERS],
            len: 0,
        };
        points.iter().for_each(|p| polygon.push(*p));
        polygon
    }

    fn push(&mut self, p: Vec3) {
        // Rounding could cross a side of a sliver more often than a convex polygon can: the corner is left out.
        if let Some(corner) = self.corners.get_mut(self.len) {
            *corner = p;
            self.len += 1;
        }
    }

    fn corners(&self) -> &[Vec3] {
        &self.corners[..self.len]
    }

    /// The part on the side of the plane `axis` = `at` where `sign` times the axis is larger.
    fn cut(&self, axis: usize, at: f32, sign: f32) -> Self {
        let inside = |p: Vec3| (p[axis] - at) * sign;
        let mut out = Self::new(&[]);
        let polygon = self.corners();
        for (i, &a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            let (da, db) = (inside(a), inside(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                out.push(a + (b - a) * (da / (da - db)));
            }
        }
        out
    }
}

/// The picture laid on `surfaces`: tile `tile` of a picture with `tiles` a side, darkening by `colour` (stored values 0
/// to 1). `eye` is where it is seen from: the shadow is lifted off the surface by more the farther it is.
pub(crate) fn project(
    view: &View,
    surfaces: &[[Vec3; 3]],
    colour: [f32; 3],
    (tile, tiles): (u32, u32),
    eye: Vec3,
    srgb: bool,
    out: &mut Vec<ParticleVertex>,
) {
    let back = view.to_light.transpose();
    let size = view.max - view.min;
    let corner = |axis: u32| axis as f32 / tiles as f32;
    let (left, top) = (corner(tile % tiles), corner(tile / tiles));
    let bytes = vertex_bytes(srgb);
    for triangle in surfaces {
        let points = triangle.map(|p| view.to_light.transform_point3(p));
        let (low, high) = bounds(points);
        let Some(normal) = (points[1] - points[0])
            .cross(points[2] - points[0])
            .try_normalize()
        else {
            continue;
        };
        // Whichever way it is wound, the side the light falls on is the one it is seen from.
        let normal = if normal.z < 0.0 { -normal } else { normal };
        if normal.z < GRAZING {
            continue;
        }
        let up = back.transform_vector3(normal);
        let mut polygon = Polygon::new(&points);
        for (axis, at, sign) in [
            (0, view.min.x, 1.0),
            (0, view.max.x, -1.0),
            (1, view.min.y, 1.0),
            (1, view.max.y, -1.0),
            (2, view.max.z, -1.0),
            (2, view.min.z - view.reach, 1.0),
        ] {
            // A side the whole triangle is on the right side of cuts nothing.
            let farthest = if sign > 0.0 { low[axis] } else { high[axis] };
            if (farthest - at) * sign < 0.0 {
                polygon = polygon.cut(axis, at, sign);
            }
        }
        // Whole beside the character, fading below it: two parts, so that each fades evenly over its corners.
        for part in [
            polygon.cut(2, view.min.z, 1.0),
            polygon.cut(2, view.min.z, -1.0),
        ] {
            let part = part.corners();
            if part.len() < 3 {
                continue;
            }
            let mut corners = [ParticleVertex::default(); MAX_CORNERS];
            for (corner, p) in corners.iter_mut().zip(part) {
                *corner = {
                    let strength = (1.0 - (view.min.z - p.z) / view.reach).clamp(0.0, 1.0);
                    let u = (p.x - view.min.x) / size.x;
                    let v = (view.max.y - p.y) / size.y;
                    let at = back.transform_point3(*p);
                    let lift = 0.01 + at.distance(eye) * 0.0015;
                    let [r, g, b] = colour
                        .map(|c| bytes[((c * strength).clamp(0.0, 1.0) * 255.0).round() as usize]);
                    ParticleVertex {
                        position: (at + up * lift).to_array(),
                        uv: [left + u / tiles as f32, top + v / tiles as f32],
                        color: [r, g, b, 255],
                    }
                };
            }
            for i in 1..part.len() - 1 {
                out.extend([corners[0], corners[i], corners[i + 1]]);
            }
        }
    }
}

/// A character's skinned instances and where its bones are now.
pub(crate) type Pose = (Range<usize>, Vec<Vec3>);

/// One outline to draw and lay down.
pub(crate) struct Cast {
    pub(crate) outline: Outline,
    pub(crate) view: View,
    pub(crate) colour: [f32; 3],
}

/// The outline shadow of a character posed as `pose` in `light`, `fade` (0 to 1) of it.
pub(crate) fn cast(pose: Pose, light: Light, fade: f32, style: &Style) -> Option<Cast> {
    let (instances, points) = pose;
    let view = View::new(&points, light.towards, style)?;
    Some(Cast {
        outline: Outline {
            instances,
            view_projection: view.view_projection(),
        },
        view,
        colour: light.colour.map(|c| (c * fade).clamp(0.0, 1.0)),
    })
}

#[cfg(test)]
#[path = "outline_shadow_tests.rs"]
mod tests;
