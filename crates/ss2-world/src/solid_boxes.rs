//! A collision mesh as a few axis-aligned boxes (roadmap T07-059).
//!
//! The physics world can move boxes, spheres and capsules (`ss2_physics::query::DynamicCollider`) but
//! not a triangle mesh. A platform a lift carries is one such mesh, and a single box around it would
//! be wrong for anything hollow (a cabin, a gondola: the box is solid inside and its roof is where the
//! mesh's highest point is). [`solid_boxes`] approximates the mesh instead:
//!
//! 1. the mesh's box is cut into a grid of at most `cells` cells along its longest side;
//! 2. every triangle is clipped to every cell it crosses, and a cell keeps the **tight box of what is
//!    inside it** (so a 2 cm thick floor in a 1 m cell is a 2 cm thick box at the floor's real height,
//!    not a 1 m block);
//! 3. cells next to each other whose tight boxes line up in the other two axes are merged, along x, then
//!    z, then y (a flat floor or a long thin rope becomes one box; a hollow cabin stays hollow).
//!
//! **Labelled simplification:** the boxes cover the mesh's surface cell by cell, within the cell size; a
//! sloped or curved surface becomes a staircase of boxes whose steps are the cell size (at most the
//! longest side over `cells`).

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_render_api::Aabb;

use crate::scene::CollisionData;

/// Boxes that meet within this distance count as touching.
const EPS: f32 = 1e-3;

/// A cell's grid position and the tight box of the geometry in it.
#[derive(Clone, Copy, Debug)]
struct Cell {
    /// First and last grid index, per axis (a merged box spans several).
    lo: [i32; 3],
    hi: [i32; 3],
    min: Vec3,
    max: Vec3,
}

fn quantize(v: f32) -> i32 {
    (v / EPS).round() as i32
}

/// The triangle `poly` clipped to the box `[lo, hi]`; empty when it misses it.
fn clip_to_box(poly: &[Vec3], lo: Vec3, hi: Vec3) -> Vec<Vec3> {
    let mut poly = poly.to_vec();
    for axis in 0..3 {
        for (bound, keep_above) in [(lo[axis], true), (hi[axis], false)] {
            if poly.is_empty() {
                return poly;
            }
            let inside = |p: Vec3| {
                if keep_above {
                    p[axis] >= bound - EPS * 0.01
                } else {
                    p[axis] <= bound + EPS * 0.01
                }
            };
            let mut out = Vec::with_capacity(poly.len() + 2);
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                let (a_in, b_in) = (inside(a), inside(b));
                if a_in {
                    out.push(a);
                }
                if a_in != b_in {
                    let t = (bound - a[axis]) / (b[axis] - a[axis]);
                    let mut p = a + (b - a) * t;
                    p[axis] = bound;
                    out.push(p);
                }
            }
            poly = out;
        }
    }
    poly
}

/// Merge `cells` along `axis` where they are next to each other and equal in the other two axes.
fn merge_along(cells: Vec<Cell>, axis: usize) -> Vec<Cell> {
    let others = [(axis + 1) % 3, (axis + 2) % 3];
    let mut groups: BTreeMap<[i32; 8], Vec<Cell>> = BTreeMap::new();
    for c in cells {
        let key = [
            c.lo[others[0]],
            c.hi[others[0]],
            c.lo[others[1]],
            c.hi[others[1]],
            quantize(c.min[others[0]]),
            quantize(c.max[others[0]]),
            quantize(c.min[others[1]]),
            quantize(c.max[others[1]]),
        ];
        groups.entry(key).or_default().push(c);
    }
    let mut out = Vec::new();
    for (_, mut group) in groups {
        group.sort_by_key(|c| c.lo[axis]);
        let mut current: Option<Cell> = None;
        for c in group {
            current = match current {
                Some(mut run)
                    if run.hi[axis] + 1 == c.lo[axis] && run.max[axis] >= c.min[axis] - EPS =>
                {
                    run.hi[axis] = c.hi[axis];
                    run.min = run.min.min(c.min);
                    run.max = run.max.max(c.max);
                    Some(run)
                }
                Some(run) => {
                    out.push(run);
                    Some(c)
                }
                None => Some(c),
            };
        }
        out.extend(current);
    }
    out
}

/// The boxes that approximate `collision` (module docs): at most `cells` grid cells along its longest
/// side, and if that gives more than `max_boxes` boxes the grid is coarsened until it does not. Empty
/// for a mesh without triangles. Deterministic.
#[must_use]
pub fn solid_boxes(collision: &CollisionData, cells: usize, max_boxes: usize) -> Vec<Aabb> {
    let Some(bounds) = collision.bounds() else {
        return Vec::new();
    };
    let mut cells = cells.max(1);
    loop {
        let boxes = boxes_with(collision, bounds, cells);
        if boxes.len() <= max_boxes || cells == 1 {
            return boxes;
        }
        cells = (cells / 2).max(1);
    }
}

fn boxes_with(collision: &CollisionData, bounds: Aabb, cells: usize) -> Vec<Aabb> {
    let extent = bounds.max - bounds.min;
    let size = (extent.max_element() / cells as f32).max(1e-3);
    let dims = [0, 1, 2].map(|a| ((extent[a] / size).ceil() as i32).max(1));
    let to_cell = |v: f32, axis: usize| {
        (((v - bounds.min[axis]) / size).floor() as i32).clamp(0, dims[axis] - 1)
    };
    let mut grid: BTreeMap<[i32; 3], Cell> = BTreeMap::new();
    for tri in collision.indices.as_chunks::<3>().0 {
        let corners = [0, 1, 2].map(|i| collision.positions[tri[i] as usize]);
        let (tmin, tmax) = (
            corners[0].min(corners[1]).min(corners[2]),
            corners[0].max(corners[1]).max(corners[2]),
        );
        let (a, b) = (
            [0, 1, 2].map(|k| to_cell(tmin[k], k)),
            [0, 1, 2].map(|k| to_cell(tmax[k], k)),
        );
        for i in a[0]..=b[0] {
            for j in a[1]..=b[1] {
                for k in a[2]..=b[2] {
                    let lo = bounds.min + Vec3::new(i as f32, j as f32, k as f32) * size;
                    let clipped = clip_to_box(&corners, lo, lo + Vec3::splat(size));
                    let Some(first) = clipped.first().copied() else {
                        continue;
                    };
                    let (cmin, cmax) = clipped
                        .iter()
                        .fold((first, first), |(a, b), p| (a.min(*p), b.max(*p)));
                    grid.entry([i, j, k])
                        .and_modify(|c| {
                            c.min = c.min.min(cmin);
                            c.max = c.max.max(cmax);
                        })
                        .or_insert(Cell {
                            lo: [i, j, k],
                            hi: [i, j, k],
                            min: cmin,
                            max: cmax,
                        });
                }
            }
        }
    }
    let mut merged: Vec<Cell> = grid.into_values().collect();
    for axis in [0, 2, 1] {
        merged = merge_along(merged, axis);
    }
    merged.sort_by_key(|c| (c.lo, c.hi));
    merged
        .into_iter()
        .map(|c| Aabb::new(c.min, c.max))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(y: f32, half: f32) -> (Vec<Vec3>, Vec<u32>) {
        (
            vec![
                Vec3::new(-half, y, -half),
                Vec3::new(half, y, -half),
                Vec3::new(half, y, half),
                Vec3::new(-half, y, half),
            ],
            vec![0, 1, 2, 0, 2, 3],
        )
    }

    fn data(positions: Vec<Vec3>, indices: Vec<u32>) -> CollisionData {
        CollisionData {
            positions,
            indices,
            from_collision_mesh: true,
            surfaces: crate::scene::CollisionSurfaces::default(),
        }
    }

    /// The six faces of a box as 12 triangles (a hollow shell).
    fn shell(min: Vec3, max: Vec3) -> CollisionData {
        let mut positions = Vec::new();
        for i in 0..8u32 {
            positions.push(Vec3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            ));
        }
        let faces: [[u32; 4]; 6] = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        let mut indices = Vec::new();
        for [a, b, c, d] in faces {
            indices.extend([a, b, c, a, c, d]);
        }
        data(positions, indices)
    }

    fn contains(b: &Aabb, p: Vec3) -> bool {
        p.cmpge(b.min - Vec3::splat(2e-3)).all() && p.cmple(b.max + Vec3::splat(2e-3)).all()
    }

    #[test]
    fn a_flat_floor_is_one_thin_box_at_its_real_height() {
        let (p, i) = quad(1.25, 10.0);
        let boxes = solid_boxes(&data(p, i), 16, 100);
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        assert!((boxes[0].min.y - 1.25).abs() < 1e-3 && (boxes[0].max.y - 1.25).abs() < 1e-3);
        assert!((boxes[0].min.x + 10.0).abs() < 1e-3 && (boxes[0].max.z - 10.0).abs() < 1e-3);
    }

    #[test]
    fn a_hollow_shell_stays_hollow_and_covers_its_surface() {
        let shell = shell(Vec3::ZERO, Vec3::splat(8.0));
        let boxes = solid_boxes(&shell, 8, 1000);
        assert!(boxes.len() > 1 && boxes.len() < 100, "{}", boxes.len());
        // Nothing is inside the cabin ...
        let centre = Vec3::splat(4.0);
        assert!(boxes.iter().all(|b| !contains(b, centre)));
        // ... every corner of the shell is still covered, and so is a point on a wall.
        for p in &shell.positions {
            assert!(boxes.iter().any(|b| contains(b, *p)), "{p}");
        }
        assert!(boxes.iter().any(|b| contains(b, Vec3::new(4.0, 8.0, 4.0))));
    }

    #[test]
    fn a_long_thin_beam_is_one_box_and_the_count_is_capped() {
        let beam = shell(Vec3::new(-25.0, -0.2, -0.2), Vec3::new(25.0, 0.2, 0.2));
        assert_eq!(solid_boxes(&beam, 32, 100).len(), 1);
        let big = shell(Vec3::ZERO, Vec3::splat(40.0));
        assert!(solid_boxes(&big, 32, 20).len() <= 20);
    }

    #[test]
    fn it_is_deterministic_and_empty_without_triangles() {
        let s = shell(Vec3::ZERO, Vec3::new(8.0, 3.0, 5.0));
        assert_eq!(solid_boxes(&s, 8, 1000), solid_boxes(&s, 8, 1000));
        assert!(solid_boxes(&data(Vec::new(), Vec::new()), 8, 10).is_empty());
    }
}
