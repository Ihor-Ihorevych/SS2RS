//! The order the surfaces blended in an order-dependent mode (alpha, premultiplied) are drawn in (T04-016b, T04-085).
//!
//! The original sorts what it draws by one small key and, within a key, by the **distance from the eye to the
//! placement's box** (the nearest point of the box, zero inside it). The key is the ordinary one while that distance is
//! below the model's **fade distance** (times the placement's largest stretch), where it sorts **nearest first**; at or
//! beyond it the draw is in the last key, with the distance negated, so it is drawn **farthest first** after
//! everything else. Translucent models (glass, water, most waterfalls, ice, forcefields, screens) have a fade distance
//! of 0 and so are always last. The original's blended surfaces write no depth, so two blended models of the ordinary
//! key that overlap show the farther one over the nearer: that is the original's own order.
//!
//! This module does that for a frame's blended surfaces ([`blend_order`]): the box distance ([`PlacedBox`]), the last
//! key through [`ss2_render_api::transparency::sort_draws`], so it is the same deterministic order the particle
//! batches use, and in both keys the parts of one model, which share a placement and so a distance, keep the order
//! they were given in (the model's own surface order).

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::transparency::{BlendMode, DrawItem, sort_draws};
use ss2_render_api::{Aabb, RenderId};

/// A placement's box in the world: the box of its model (own space) and the matrix that places it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedBox {
    transform: Mat4,
    inverse: Mat4,
    bounds: Aabb,
}

impl PlacedBox {
    pub(crate) fn new(transform: Mat4, bounds: Aabb) -> Self {
        Self {
            transform,
            inverse: transform.inverse(),
            bounds,
        }
    }

    /// The largest factor the placement stretches its model by along one of its axes (1 unstretched).
    pub(crate) fn stretch(&self) -> f32 {
        [
            self.transform.x_axis,
            self.transform.y_axis,
            self.transform.z_axis,
        ]
        .iter()
        .map(|a| a.truncate().length())
        .fold(0.0, f32::max)
    }

    /// The squared distance from `eye` to the nearest point of the box (0 when the eye is inside it). A matrix that
    /// cannot be inverted (a collapsed placement) gives the distance to its box's centre.
    pub(crate) fn distance_sq(&self, eye: Vec3) -> f32 {
        if !self.inverse.is_finite() {
            return self
                .transform
                .transform_point3(self.bounds.center())
                .distance_squared(eye);
        }
        let local = self.inverse.transform_point3(eye);
        let nearest = local.clamp(self.bounds.min, self.bounds.max);
        self.transform
            .transform_point3(nearest)
            .distance_squared(eye)
    }
}

/// The order a frame's blended surfaces are drawn in, `items` being each surface's squared distance from the eye, its
/// fade distance in the world and what it is: first those nearer than their fade distance, nearest first; then the
/// others, farthest first. In both the items at one distance keep the order they were given in.
pub(crate) fn blend_order<T: Copy>(items: &[(f32, f32, T)]) -> Vec<T> {
    let mut ordinary = Vec::new();
    let mut last = Vec::new();
    for &(distance_sq, fade, item) in items {
        // A NaN distance or fade is never "nearer", so it goes to the last key.
        if fade > 0.0 && distance_sq < fade * fade {
            ordinary.push((distance_sq, item));
        } else {
            last.push((distance_sq, item));
        }
    }
    // Stable: the surfaces of one model, which are at one distance, stay in their order.
    ordinary.sort_by(|a, b| a.0.total_cmp(&b.0));
    ordinary
        .into_iter()
        .map(|(_, item)| item)
        .chain(far_to_near(&last))
        .collect()
}

/// `items` (each with its squared distance from the eye) farthest first. The order is total: items at the same
/// distance (the parts of one model) keep the order they were given in, whatever the machine.
fn far_to_near<T: Copy>(items: &[(f32, T)]) -> Vec<T> {
    let mut draws: Vec<DrawItem> = items
        .iter()
        .enumerate()
        .map(|(i, (distance, _))| DrawItem::new(RenderId(i as u64), BlendMode::Alpha, 0, *distance))
        .collect();
    sort_draws(&mut draws);
    draws.iter().map(|d| items[d.id.0 as usize].1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_box() -> Aabb {
        Aabb {
            min: Vec3::splat(-1.0),
            max: Vec3::splat(1.0),
        }
    }

    #[test]
    fn far_ones_first_and_ties_keep_the_order_given() {
        let order = far_to_near(&[(1.0, 'a'), (9.0, 'b'), (4.0, 'c'), (9.0, 'd')]);
        assert_eq!(order, ['b', 'd', 'c', 'a']);
        // The same whatever the length (the sort is not stable by itself; the ids make it so).
        let many: Vec<(f32, usize)> = (0..200).map(|i| ((i % 3) as f32, i)).collect();
        let sorted = far_to_near(&many);
        for pair in sorted.windows(2) {
            let (a, b) = (many[pair[0]].0, many[pair[1]].0);
            assert!(a > b || (a == b && pair[0] < pair[1]));
        }
    }

    #[test]
    fn a_non_finite_distance_cannot_poison_the_order() {
        let order = far_to_near(&[(2.0, 'a'), (f32::NAN, 'n'), (5.0, 'b')]);
        assert_eq!(order, ['n', 'b', 'a'], "a NaN is the farthest");
    }

    #[test]
    fn a_model_with_a_fade_distance_is_drawn_nearest_first_before_the_translucent_ones() {
        // (distance squared, fade distance, what): two glass panes (fade 0) and two waterfalls (fade 990).
        let order = blend_order(&[
            (4.0, 0.0, "near glass"),
            (400.0, 990.0, "far fall"),
            (900.0, 0.0, "far glass"),
            (100.0, 990.0, "near fall, surface 0"),
            (100.0, 990.0, "near fall, surface 1"),
        ]);
        assert_eq!(
            order,
            [
                "near fall, surface 0",
                "near fall, surface 1",
                "far fall",
                "far glass",
                "near glass"
            ]
        );
    }

    #[test]
    fn at_its_fade_distance_a_surface_moves_to_the_last_key() {
        // Both are 10 away: one fades at 10 (last), one at 11 (ordinary).
        assert_eq!(
            blend_order(&[(100.0, 10.0, 'a'), (100.0, 11.0, 'b')]),
            ['b', 'a']
        );
        assert_eq!(
            blend_order(&[
                (f32::NAN, 990.0, 'n'),
                (1.0, f32::NAN, 'f'),
                (1.0, 5.0, 'o')
            ]),
            ['o', 'n', 'f']
        );
    }

    #[test]
    fn the_stretch_is_the_largest_of_the_three_axes() {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(1.0, -3.0, 2.0),
            ss2_core::math::Quat::from_rotation_y(0.7),
            Vec3::splat(5.0),
        );
        let s = PlacedBox::new(m, unit_box()).stretch();
        assert!((s - 3.0).abs() < 1e-5, "{s}");
    }

    #[test]
    fn the_distance_is_to_the_box_not_to_its_centre() {
        // A box 20 wide whose centre is at x 10: its near face is at x 0.
        let placed = PlacedBox::new(Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)), {
            Aabb {
                min: Vec3::new(-10.0, -1.0, -1.0),
                max: Vec3::new(10.0, 1.0, 1.0),
            }
        });
        let eye = Vec3::new(-5.0, 0.0, 0.0);
        assert_eq!(placed.distance_sq(eye), 25.0, "5 from the near face");
        assert_eq!(
            placed.distance_sq(Vec3::new(10.0, 0.5, 0.0)),
            0.0,
            "inside the box"
        );
    }

    #[test]
    fn a_big_wall_beats_a_small_card_in_front_of_it_by_its_box() {
        // Measured to the centre the wall (centre 30 away) would be "behind" the card (10 away); its near face is 2
        // away, so it is nearer and the card is drawn first.
        let wall = PlacedBox::new(
            Mat4::from_translation(Vec3::new(0.0, 0.0, -30.0)),
            Aabb {
                min: Vec3::new(-50.0, -50.0, -28.0),
                max: Vec3::new(50.0, 50.0, 28.0),
            },
        );
        let card = PlacedBox::new(
            Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0)),
            unit_box(),
        );
        let eye = Vec3::ZERO;
        let order = far_to_near(&[(wall.distance_sq(eye), 'w'), (card.distance_sq(eye), 'c')]);
        assert_eq!(order, ['c', 'w']);
    }

    #[test]
    fn a_rotated_and_scaled_placement_measures_in_the_world() {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(0.0, 0.0, -10.0),
        );
        let placed = PlacedBox::new(m, unit_box());
        // The unit box scaled to 2 spans z -12 .. -8: its near face is 8 from the origin.
        let d = placed.distance_sq(Vec3::ZERO);
        assert!((d - 64.0).abs() < 1e-3, "{d}");
    }

    #[test]
    fn a_collapsed_placement_falls_back_to_its_centre() {
        let placed = PlacedBox::new(Mat4::from_scale(Vec3::ZERO), unit_box());
        assert!(placed.distance_sq(Vec3::ONE).is_finite());
    }
}
