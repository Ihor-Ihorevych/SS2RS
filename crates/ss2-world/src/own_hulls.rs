//! Static models that collide with their own primitive hulls (T09-139). The original makes such a model's collision
//! from its named mechanism and not from its mesh (`wld-geometry.md`, "Mechanisms and hulls"): here the hulls become
//! triangles in the model's own space, which every reader of a model's [`CollisionData`] takes as it is.

use std::f32::consts::{PI, TAU};

use ss2_core::math::{Mat4, Vec3};
use ss2_format_wld::{HullShape, PrimitiveHull};

use crate::scene::{CollisionData, CollisionSurfaces};

/// The fewest and the most sides a round hull is cut into.
const SIDES: (f32, f32) = (12.0, 48.0);

/// The collision of a placement at `placement` (model to world) that has `hulls`, in the model's own space; `mesh` is
/// the model's collision mesh, whose commonest material the hulls take (a stand-in: a hull's own is not read).
/// `None` without hulls, or for a placement that cannot be turned back.
pub(crate) fn collision(
    hulls: &[PrimitiveHull],
    placement: Mat4,
    mesh: Option<&CollisionData>,
) -> Option<CollisionData> {
    let back = placement.inverse();
    if hulls.is_empty() || !back.is_finite() {
        return None;
    }
    // The static world turns the corners of a mirrored placement round; turn them here first.
    let mirrored = placement.determinant() < 0.0;
    let mut out = CollisionData::default();
    for hull in hulls {
        let base = u32::try_from(out.positions.len()).ok()?;
        let (positions, triangles) = tessellate(hull.shape, hull.size);
        out.positions.extend(
            positions
                .iter()
                .map(|p| back.transform_point3(hull.translation + hull.rotation * *p)),
        );
        for [a, b, c] in triangles {
            let corners = if mirrored { [a, c, b] } else { [a, b, c] };
            out.indices.extend(corners.map(|i| base + i));
        }
    }
    let triangles = out.indices.len() / 3;
    out.surfaces = surfaces(mesh, triangles);
    Some(out)
}

fn surfaces(mesh: Option<&CollisionData>, triangles: usize) -> CollisionSurfaces {
    let mut out = CollisionSurfaces {
        // A hull is closed: a shot that starts inside one passes out of it.
        one_sided: vec![true; triangles],
        ..CollisionSurfaces::default()
    };
    let Some(mesh) = mesh else {
        return out;
    };
    let mut count = vec![0_usize; mesh.surfaces.materials.len() + 1];
    for &m in &mesh.surfaces.triangles {
        if let Some(n) = count.get_mut(usize::from(m)) {
            *n += 1;
        }
    }
    let commonest = (1..count.len())
        .filter(|&m| count[m] > 0)
        .max_by_key(|&m| count[m]);
    if let Some(path) = commonest.and_then(|m| mesh.surfaces.materials.get(m - 1)) {
        out.materials = vec![path.clone()];
        out.triangles = vec![1; triangles];
    }
    out
}

/// The corners and the triangles (counter-clockwise from outside) of a shape round the origin.
fn tessellate(shape: HullShape, size: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    if shape == HullShape::Box {
        let h = size * 0.5;
        let corners = (0..8)
            .map(|i| {
                let side = |bit: u32, half: f32| if i & bit == 0 { -half } else { half };
                Vec3::new(side(1, h.x), side(2, h.y), side(4, h.z))
            })
            .collect();
        let faces = [
            [0, 4, 6, 2], // -x
            [1, 3, 7, 5], // +x
            [0, 1, 5, 4], // -y
            [2, 6, 7, 3], // +y
            [0, 2, 3, 1], // -z
            [4, 5, 7, 6], // +z
        ];
        let triangles = faces
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect();
        return (corners, triangles);
    }
    let radius = size.x * 0.5;
    let sides = (radius * 8.0).clamp(SIDES.0, SIDES.1) as u32;
    // The rings from the bottom to the top: (height, radius).
    let half_sphere = (sides / 4).max(3);
    let mut rings: Vec<(f32, f32)> = Vec::new();
    let mut arc = |centre: f32, from: f32, to: f32, steps: u32| {
        for i in 0..=steps {
            let a = from + (to - from) * i as f32 / steps as f32;
            rings.push((centre + radius * a.sin(), (radius * a.cos()).max(0.0)));
        }
    };
    match shape {
        HullShape::Sphere => arc(0.0, -PI / 2.0, PI / 2.0, half_sphere * 2),
        HullShape::Capsule => {
            // The second size is the whole length, the caps included.
            let straight = (size.y * 0.5 - radius).max(0.0);
            arc(-straight, -PI / 2.0, 0.0, half_sphere);
            arc(straight, 0.0, PI / 2.0, half_sphere);
        }
        HullShape::Cylinder | HullShape::Box => {
            let h = size.y * 0.5;
            rings = vec![(-h, 0.0), (-h, radius), (h, radius), (h, 0.0)];
        }
    }
    let mut corners = Vec::with_capacity(rings.len() * sides as usize);
    for &(y, r) in &rings {
        for i in 0..sides {
            let a = TAU * i as f32 / sides as f32;
            corners.push(Vec3::new(r * a.cos(), y, r * a.sin()));
        }
    }
    let mut triangles = Vec::new();
    for ring in 0..rings.len() as u32 - 1 {
        for i in 0..sides {
            let (low, high) = (ring * sides, (ring + 1) * sides);
            let next = (i + 1) % sides;
            // At a pole or the middle of an end one of the two has no area and is dropped by the mesh.
            triangles.push([low + i, high + i, high + next]);
            triangles.push([low + i, high + next, low + next]);
        }
    }
    (corners, triangles)
}

#[cfg(test)]
mod tests;
