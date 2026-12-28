//! Which UV stream of a mesh is its lightmap's (`wld-lighting.md`, "Baked lightmaps").
//!
//! The world's oven modifier names its UV map in the **world's** identifier table (`Shadow` in most placements), and
//! every stream of a mesh names its map in the **mesh file's** table: the two ids mean nothing to each other, the names
//! do. So the stream of the modifier's name is the lightmap's (T01-419). All retail lit placements but 58, of 8
//! models, have such a stream on every drawn surface.
//!
//! For a mesh without it the stream is guessed from the mesh data: a lightmap unwrap lies entirely inside [0, 1] and
//! its triangles do not overlap (each texel lights one spot). A stream is **in range** when, on every surface of the
//! level of detail that has triangles, it exists and its coordinates are inside [0, 1] (within [`RANGE_EPS`]); its
//! **overlap** is the share of the rasterized area of all its triangles (all surfaces together, since they share one
//! lightmap) covered twice or more. The in-range stream with the least overlap is taken; overlaps within
//! [`OVERLAP_TIE`] of it go to a stream no surface's material uses (the UV map of a non-empty texture group of any
//! config, `mtr.md`), then to the lowest position. With no stream in range the lightmap is read at the vertices'
//! positions, as the original reads any UV map a mesh lacks (T04-138, T04-181: the bonsai of `3_4` and `3_5`).

use ss2_format_bmf::Surface;

/// How far outside [0, 1] a coordinate may lie and still count as inside.
pub(crate) const RANGE_EPS: f32 = 1e-3;
/// Cells per side of the grid the overlap is measured on.
const GRID: usize = 256;
/// Overlaps this close to the least count as tied with it: an unwrap can have a few cells covered twice along its
/// seams.
const OVERLAP_TIE: f64 = 0.001;

/// Where each surface of a model has its lightmap coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LightStream {
    /// The stream of this UV map name, wherever the surface has it.
    Named(String),
    /// The stream at this position: the guess for a mesh that does not have the name.
    At(usize),
    /// No stream at all: the lightmap is read at each vertex's own position, across and up. The original looks a UV map
    /// up by its name among the channels a mesh gives and takes the position channel when there is none (T04-138);
    /// `bonsai.mdl`, whose placements are baked against a stream named `Shadow` that the mesh does not have, is the one
    /// retail model that comes to this (T04-181).
    Positions,
}

impl LightStream {
    /// The position of the lightmap stream among `surface`'s UV streams.
    pub(crate) fn of(&self, surface: &Surface) -> Option<usize> {
        match self {
            Self::Named(name) => surface.uv_map_names.iter().position(|n| n == name),
            Self::At(k) => Some(*k),
            Self::Positions => None,
        }
    }

    /// The lightmap coordinates of every vertex of `surface`, in step with its vertices: zeros where the surface has
    /// no such stream or a value is not finite.
    pub(crate) fn uvs(&self, surface: &Surface) -> Vec<[f32; 2]> {
        let finite = |uv: [f32; 2]| Some(uv).filter(|u| u.iter().all(|c| c.is_finite()));
        if matches!(self, Self::Positions) {
            return surface
                .positions
                .iter()
                .map(|p| finite([p[0], p[1]]).unwrap_or([0.0, 0.0]))
                .collect();
        }
        let set = self.of(surface).and_then(|k| surface.uv_sets.get(k));
        (0..surface.positions.len())
            .map(|i| {
                set.and_then(|s| s.get(i))
                    .copied()
                    .and_then(finite)
                    .unwrap_or([0.0, 0.0])
            })
            .collect()
    }
}

/// Choose the lightmap stream of the surfaces of one level of detail: the one named `uv_map` when every surface with
/// triangles has it, else the guess of the module docs, else the positions; `None` when no surface has triangles.
/// `material_uv_ids[i]` holds the
/// UV map ids that surface `i`'s material uses (empty without a material); a surface past its end counts as using
/// none.
pub(crate) fn choose(
    surfaces: &[Surface],
    uv_map: &str,
    material_uv_ids: &[Vec<u32>],
) -> Option<LightStream> {
    let drawn = || {
        surfaces
            .iter()
            .enumerate()
            .filter(|(_, s)| s.indices.len() >= 3)
    };
    let named = LightStream::Named(uv_map.to_owned());
    if !uv_map.is_empty() && drawn().next().is_some() && drawn().all(|(_, s)| named.of(s).is_some())
    {
        return Some(named);
    }
    drawn().next()?;
    let streams = drawn().map(|(_, s)| s.uv_sets.len()).max().unwrap_or(0);
    let used = |k: usize| {
        drawn().any(|(i, s)| {
            let ids = material_uv_ids.get(i).map_or(&[][..], Vec::as_slice);
            s.uv_map_ids.get(k).is_some_and(|id| ids.contains(id))
        })
    };
    // (overlap, position) of every stream in range, by position.
    let in_range: Vec<(f64, usize)> = (0..streams)
        .filter(|&k| is_in_range(surfaces, k))
        .map(|k| (overlap(surfaces, k), k))
        .collect();
    let least = in_range
        .iter()
        .map(|(o, _)| *o)
        .fold(f64::INFINITY, f64::min);
    in_range
        .iter()
        .filter(|(o, _)| *o <= least + OVERLAP_TIE)
        .map(|(_, k)| *k)
        .min_by_key(|&k| (used(k), k))
        .map_or(LightStream::Positions, LightStream::At)
        .into()
}

/// Whether stream `k` exists and is in [0, 1] on every surface with triangles (and there is one).
fn is_in_range(surfaces: &[Surface], k: usize) -> bool {
    let mut any = false;
    for s in surfaces.iter().filter(|s| s.indices.len() >= 3) {
        let Some(uvs) = s.uv_sets.get(k) else {
            return false;
        };
        let used = s.indices.iter().map(|&i| uvs.get(usize::from(i)));
        for uv in used {
            let Some(&[u, v]) = uv else { return false };
            if !(inside(u) && inside(v)) {
                return false;
            }
        }
        any = true;
    }
    any
}

fn inside(c: f32) -> bool {
    c.is_finite() && (-RANGE_EPS..=1.0 + RANGE_EPS).contains(&c)
}

/// The share of the covered cells that are covered by two triangles or more.
fn overlap(surfaces: &[Surface], k: usize) -> f64 {
    let mut grid = vec![0u8; GRID * GRID];
    for s in surfaces.iter().filter(|s| s.indices.len() >= 3) {
        let uvs = &s.uv_sets[k];
        for t in s.indices.as_chunks::<3>().0 {
            let p = [0, 1, 2].map(|j| {
                let [u, v] = uvs[usize::from(t[j])];
                [f64::from(u) * GRID as f64, f64::from(v) * GRID as f64]
            });
            rasterize(&mut grid, p);
        }
    }
    let covered = grid.iter().filter(|&&c| c > 0).count();
    if covered == 0 {
        return 0.0;
    }
    let twice = grid.iter().filter(|&&c| c > 1).count();
    twice as f64 / covered as f64
}

/// Add one to every cell whose centre lies in the triangle (edges shared by two triangles count
/// for one of them only: the top-left rule).
fn rasterize(grid: &mut [u8], p: [[f64; 2]; 3]) {
    let area = cross(p[0], p[1], p[2]);
    if area.abs() < 1e-12 {
        return;
    }
    // Counter-clockwise order.
    let p = if area < 0.0 { [p[0], p[2], p[1]] } else { p };
    let min = |a: usize| p.iter().map(|q| q[a]).fold(f64::MAX, f64::min);
    let max = |a: usize| p.iter().map(|q| q[a]).fold(f64::MIN, f64::max);
    let cell = |x: f64| (x - 0.5).ceil().clamp(0.0, GRID as f64) as usize;
    let (x0, x1) = (cell(min(0)), cell(max(0)).min(GRID - 1));
    let (y0, y1) = (cell(min(1)), cell(max(1)).min(GRID - 1));
    let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
    let top_left = edges.map(|(a, b)| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        // For a counter-clockwise triangle (y up): a "left" edge goes down, a "top" edge is
        // horizontal and goes left.
        dy < 0.0 || (dy == 0.0 && dx < 0.0)
    });
    for y in y0..=y1 {
        for x in x0..=x1 {
            let c = [x as f64 + 0.5, y as f64 + 0.5];
            let inside = edges.iter().zip(top_left).all(|((a, b), tl)| {
                let w = cross(*a, *b, c);
                w > 0.0 || (w == 0.0 && tl)
            });
            if inside {
                let g = &mut grid[y * GRID + x];
                *g = g.saturating_add(1);
            }
        }
    }
}

/// Twice the signed area of the triangle `a b c` (positive when counter-clockwise).
fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

#[cfg(test)]
mod tests {
    use ss2_format_bmf::MaterialRef;

    use super::*;

    /// A surface of `quads` side-by-side unit quads (two triangles each), with the given UV
    /// streams (one `[u, v]` per vertex, four vertices per quad).
    fn surface(quads: usize, uv_sets: Vec<Vec<[f32; 2]>>) -> Surface {
        let n = quads * 4;
        let indices = (0..quads as u16)
            .flat_map(|q| [0, 1, 2, 2, 1, 3].map(|i| q * 4 + i))
            .collect();
        Surface {
            indices,
            positions: (0..n).map(|i| [i as f32, 0.0, 0.0]).collect(),
            normals: vec![[0.0, 1.0, 0.0]; n],
            tangents: None,
            uv_map_ids: (0..uv_sets.len() as u32).map(|i| i + 3).collect(),
            uv_map_names: Vec::new(),
            uv_sets,
            bone_weights: None,
            bone_indices: None,
            bone_palette: Vec::new(),
            material: MaterialRef::None,
            name: String::new(),
            master: None,
            morphs: Vec::new(),
            broken_morphs: Vec::new(),
        }
    }

    /// Quad `q` of `n` as a vertical strip of the unit square: an unwrap.
    fn strip(q: usize, n: usize) -> [[f32; 2]; 4] {
        let (a, b) = (q as f32 / n as f32, (q + 1) as f32 / n as f32);
        [[a, 0.0], [b, 0.0], [a, 1.0], [b, 1.0]]
    }

    /// Every quad covering the unit square times `scale`: a tiling stream.
    fn tile(scale: f32) -> [[f32; 2]; 4] {
        [[0.0, 0.0], [scale, 0.0], [0.0, scale], [scale, scale]]
    }

    fn stream(quads: usize, f: impl Fn(usize) -> [[f32; 2]; 4]) -> Vec<[f32; 2]> {
        (0..quads).flat_map(f).collect()
    }

    /// Guess with no name and no material: no stream is used by the material.
    fn pick(surfaces: &[Surface]) -> Option<LightStream> {
        choose(surfaces, "", &[])
    }

    /// `strip` with quad 0 widened to `w` (it then overlaps quad 1).
    fn widened(n: usize, w: f32) -> impl Fn(usize) -> [[f32; 2]; 4] {
        move |q| {
            let mut s = strip(q, n);
            if q == 0 {
                s[1][0] = w;
                s[3][0] = w;
            }
            s
        }
    }

    fn named(mut s: Surface, names: &[&str]) -> Surface {
        s.uv_map_names = names.iter().map(|n| (*n).to_owned()).collect();
        s
    }

    #[test]
    fn the_stream_of_the_modifiers_name_wins_over_the_layout() {
        // Slot 1 is the better unwrap, but slot 0 (overlapping, and outside [0, 1]) carries the name.
        let s = surface(
            4,
            vec![stream(4, |_| tile(3.0)), stream(4, |q| strip(q, 4))],
        );
        let s = [named(s, &["Shadow", "Texture"])];
        let choice = choose(&s, "Shadow", &[]);
        assert_eq!(choice, Some(LightStream::Named("Shadow".to_owned())));
        assert_eq!(choice.unwrap().of(&s[0]), Some(0));
    }

    #[test]
    fn each_surface_has_the_named_stream_at_its_own_position() {
        let uvs = || vec![stream(1, |_| tile(1.0)), stream(1, |_| tile(1.0))];
        let s = [
            named(surface(1, uvs()), &["Shadow", "Texture"]),
            named(surface(1, uvs()), &["Texture", "Shadow"]),
        ];
        let choice = choose(&s, "Shadow", &[]).unwrap();
        assert_eq!([choice.of(&s[0]), choice.of(&s[1])], [Some(0), Some(1)]);
    }

    #[test]
    fn a_surface_without_the_name_leaves_the_mesh_to_the_guess() {
        let uvs = || vec![stream(1, |_| tile(3.0)), stream(1, |q| strip(q, 1))];
        let s = [
            named(surface(1, uvs()), &["Shadow", "Texture"]),
            named(surface(1, uvs()), &["Bump", "Texture"]),
        ];
        assert_eq!(choose(&s, "Shadow", &[]), Some(LightStream::At(1)));
    }

    #[test]
    fn the_unwrap_is_guessed_over_a_tiling_or_a_stacked_stream() {
        for other in [3.0, 1.0] {
            let s = surface(
                4,
                vec![stream(4, |_| tile(other)), stream(4, |q| strip(q, 4))],
            );
            assert_eq!(pick(&[s]), Some(LightStream::At(1)), "{other}");
        }
    }

    #[test]
    fn the_surfaces_of_a_mesh_share_the_lightmap() {
        // Each surface alone is a fine unwrap, but in slot 0 both use the same half: they
        // overlap. In slot 1 they use different halves.
        let left = |q| strip(q, 4);
        let right = |q| strip(q + 2, 4);
        let a = surface(2, vec![stream(2, left), stream(2, left)]);
        let b = surface(2, vec![stream(2, left), stream(2, right)]);
        assert_eq!(pick(&[a, b]), Some(LightStream::At(1)));
    }

    #[test]
    fn the_least_overlap_wins_whatever_the_material() {
        // Slot 0 overlaps a little, slot 2 not at all; slot 1 tiles.
        let s = surface(
            4,
            vec![
                stream(4, widened(4, 0.26)),
                stream(4, |_| tile(3.0)),
                stream(4, |q| strip(q, 4)),
            ],
        );
        let s = std::slice::from_ref(&s);
        assert!(overlap(s, 0) > OVERLAP_TIE);
        for used in [vec![], vec![3], vec![5], vec![3, 5]] {
            assert_eq!(choose(s, "", &[used]), Some(LightStream::At(2)));
        }
    }

    #[test]
    fn a_few_cells_covered_twice_still_tie_with_a_stream_that_has_none() {
        // Slot 0 is an unwrap but for one tiny quad lying on another; slot 1 fills a corner of the square without
        // any overlap.
        let patch = 3.0 / GRID as f32;
        let seam = stream(5, |q| {
            if q < 4 {
                strip(q, 4)
            } else {
                let a = 0.1;
                [
                    [a, a],
                    [a + patch, a],
                    [a, a + patch],
                    [a + patch, a + patch],
                ]
            }
        });
        let corner = stream(5, |q| strip(q, 5).map(|[u, v]| [u * 0.3, v * 0.3]));
        let s = surface(5, vec![seam, corner]);
        let s = std::slice::from_ref(&s);
        let o = overlap(s, 0);
        assert!(o > 0.0 && o <= OVERLAP_TIE, "{o}");
        assert_eq!(overlap(s, 1), 0.0);
        // Tied, so the material decides: id 4 is slot 1.
        assert_eq!(choose(s, "", &[vec![4]]), Some(LightStream::At(0)));
    }

    #[test]
    fn equal_overlaps_go_to_a_stream_the_material_does_not_use_then_the_lowest_slot() {
        let s = surface(2, vec![stream(2, |_| tile(1.0)), stream(2, |_| tile(1.0))]);
        let s = std::slice::from_ref(&s);
        assert_eq!(pick(s), Some(LightStream::At(0)));
        // Ids 3 and 4 by slot.
        assert_eq!(choose(s, "", &[vec![3]]), Some(LightStream::At(1)));
        assert_eq!(choose(s, "", &[vec![3, 4]]), Some(LightStream::At(0)));
    }

    #[test]
    fn a_stream_outside_the_unit_square_is_never_guessed() {
        let s = surface(2, vec![stream(2, |_| tile(3.0)), stream(2, |_| tile(2.0))]);
        assert_eq!(pick(&[s]), Some(LightStream::Positions));
        // A stream in range on one surface but missing from another is not in range either.
        let a = surface(1, vec![stream(1, |_| tile(2.0)), stream(1, |_| tile(1.0))]);
        let b = surface(1, vec![stream(1, |_| tile(2.0))]);
        assert_eq!(pick(&[a, b]), Some(LightStream::Positions));
        // Nothing drawn: nothing to light.
        assert_eq!(pick(&[]), None);
    }

    /// T04-181: the bonsai's meshes have the streams `Gradient` and `Texture` and no `Shadow`, though their placements
    /// carry a lightmap baked against `Shadow`; the lightmap is read at the vertices' positions, across and up (the
    /// original takes the position channel for a UV map it does not find), not left off.
    #[test]
    fn a_mesh_with_neither_the_name_nor_an_unwrap_reads_its_lightmap_at_the_positions() {
        let mut s = named(
            surface(2, vec![stream(2, |_| tile(3.0)), stream(2, |_| tile(4.0))]),
            &["Gradient", "Texture"],
        );
        s.positions = [
            [0.25, 0.5, 9.0],
            [1.0, 2.0, 9.0],
            [f32::NAN, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ]
        .into_iter()
        .cycle()
        .take(8)
        .collect();
        let s = [s];
        let choice = choose(&s, "Shadow", &[]).expect("a choice");
        assert_eq!(choice, LightStream::Positions);
        assert_eq!(choice.of(&s[0]), None);
        assert_eq!(
            &choice.uvs(&s[0])[..4],
            &[[0.25, 0.5], [1.0, 2.0], [0.0, 0.0], [0.0, 0.0]]
        );
        assert_eq!(choice.uvs(&s[0]).len(), 8);
    }
}
