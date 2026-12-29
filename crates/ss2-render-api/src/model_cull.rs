//! How far a mesh is drawn and how it fades out (roadmap T04-024c).
//!
//! What the original does (read as behaviour, not copied). Besides choosing a level of detail
//! ([`crate::model_lod`]), the engine draws **nothing** of a model past a *cull distance* and fades the model out over
//! the last metres before it:
//!
//! - the mesh has a cull distance of its own (the Kleer's is 150 m, the tank's 200 m) and a fade length (10 m in every
//!   file); both are in the model's own space, so a model stretched to twice its size is culled twice as far;
//! - the model has a second, cruder cull distance (1000 m for most, 200 m for a few) that cuts it without a fade;
//! - a placement in a level can carry **its own** cull distance and fade length, which shorten the mesh's (the
//!   swamp's trees are gone at 30 to 250 m, not at the mesh's 1000);
//! - the number each is compared with is the distance from the eye to the model's **box** (not its origin), times the
//!   view's zoom, times the square root of the `ren_fLODBias` setting: a bias of 4 halves every cull distance;
//! - between `cull - fade` and `cull` the model is drawn with an alpha that goes linearly from 1 to 0.
//!
//! This module is that rule over plain numbers. The renderer applies it to every placement of a mesh that was given a
//! [`MeshCull`] (`Renderer::set_mesh_cull`); the quality setting
//! [`QualitySettings::view_distance`](crate::quality::QualitySettings) multiplies the distances, so the highest
//! settings never cull nearer than the original does.
//!
//! **What a lower setting may take away (T04-183).** The distances are the level author's: they were chosen so that
//! architecture is not seen to go. A lower quality level (`view_distance` below 1, a `lod_bias` above 0 that makes
//! [`cull_factor`] exceed 1) shortens them to save work, and that saving is only fair for small things: a whole
//! building that vanishes at half its distance leaves a hole to the sky. So the shortening is weighed by the world
//! size of the thing (the diagonal of its box times its stretch): [`shortening_share`] is 1 below
//! [`SHORTEN_FULL_BELOW`] metres, 0 above [`SHORTEN_NONE_ABOVE`] metres and eases between. A big thing keeps the
//! distance its level gives it and its fade; raising (a bias below 0, a `view_distance` above 1) is not weighed and
//! stays as it was, and at the default (bias 0, view distance 1) nothing is shortened, so nothing changes.

use ss2_core::math::{Mat4, Quat, Vec3};

use crate::Aabb;

/// What the engine's own default fade length is, metres in a model's space: the same in every `.bmf` of the install.
pub const DEFAULT_FADE_LENGTH: f32 = 10.0;

/// A distance at or above this is "no limit" (the files use a very large sentinel).
pub const NO_LIMIT: f32 = 1.0e30;

/// A thing smaller than this (metres, the diagonal of its box in the world) is cut as near as the quality level says.
pub const SHORTEN_FULL_BELOW: f32 = 4.0;

/// A thing bigger than this (metres, as above) is never cut nearer than its level says; between the two the quality
/// level's shortening eases out.
pub const SHORTEN_NONE_ABOVE: f32 = 12.0;

/// How much of a quality level's shortening of the cull distance a thing of world `size` (the diagonal of its box in
/// metres) gets: 1 below [`SHORTEN_FULL_BELOW`], 0 above [`SHORTEN_NONE_ABOVE`], a smooth step between (never rising
/// with the size). A size that is not a number counts as small (1: today's cut); an endless one as big.
pub fn shortening_share(size: f32) -> f32 {
    if size.is_nan() {
        return 1.0;
    }
    let t =
        ((size - SHORTEN_FULL_BELOW) / (SHORTEN_NONE_ABOVE - SHORTEN_FULL_BELOW)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The `view_distance` option a thing with `share` of the shortening ([`shortening_share`]) is cut by: the option
/// itself below 1 for a thing with the whole share, 1 for one with none. A raised option (1 or more) stays.
pub fn eased_view_distance(view_distance: f32, share: f32) -> f32 {
    if view_distance >= 1.0 {
        view_distance
    } else {
        view_distance + (1.0 - view_distance) * (1.0 - share.clamp(0.0, 1.0))
    }
}

/// The [`cull_factor`] a thing with `share` of the shortening is cut by: the factor above 1 for a thing with the
/// whole share, 1 for one with none. A factor of 1 or less (a finer setting) stays.
pub fn eased_cull_factor(factor: f32, share: f32) -> f32 {
    if factor <= 1.0 {
        factor
    } else {
        factor - (factor - 1.0) * (1.0 - share.clamp(0.0, 1.0))
    }
}

/// What a model brings to the cull test (one per model; every mesh of every level of it is tagged with it).
#[derive(Clone, Debug, PartialEq)]
pub struct MeshCull {
    /// The mesh's own cull distance in the model's space (metres, times the stretch in the world).
    pub cull: f32,
    /// The fade length of the mesh in the model's space.
    pub fade_length: f32,
    /// The model's own cull distance in the model's space: it cuts the model off at once, without a fade.
    pub object_cull: f32,
    /// The model's box in its own space: the distance to a placement is the distance to this box.
    pub bounds: Aabb,
}

/// What one placement adds: its own cull distance and fade length, in world metres, when it has them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlacementCull {
    /// The placement's cull distance: it can only shorten the model's.
    pub cull: Option<f32>,
    /// The placement's fade length, replacing the mesh's.
    pub fade_length: Option<f32>,
}

impl PlacementCull {
    /// Whether the placement has an own value at all.
    pub fn is_set(&self) -> bool {
        self.cull.is_some() || self.fade_length.is_some()
    }
}

/// A vis box of a level: a hand-placed box naming a group of placements, none of which is drawn once the eye is
/// farther from the box than its cull distance (`docs/re/wld-visibility.md`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisBox {
    /// The world rotation of the box.
    pub rotation: Quat,
    /// The world position of its centre.
    pub center: Vec3,
    /// Half of its edge lengths.
    pub half: Vec3,
    /// The group's cull distance in metres; `None` without a limit.
    pub cull: Option<f32>,
    /// The box this one is a member of: beyond that one's distance this group is gone too.
    pub parent: Option<usize>,
}

impl VisBox {
    /// The distance in metres from `eye` to the box, 0 inside it.
    pub fn distance(&self, eye: Vec3) -> f32 {
        let local = self.rotation.inverse() * (eye - self.center);
        (local - local.clamp(-self.half.abs(), self.half.abs())).length()
    }
}

/// Whether the group of each of `boxes` is drawn from `eye`, into `drawn`: the eye is nearer to the box, and to every
/// box it is nested in, than that box's cull distance times the `view_distance` option (an option below 1 only for a
/// small box: [`shortening_share`] of its diagonal). The distance is cut at once, without a fade. `scale` multiplies the
/// measured distance: the view's zoom times the quality bias's [`cull_factor`], the latter never above 1, so that no
/// setting cuts a group nearer than the level says.
pub fn vis_groups_drawn(
    boxes: &[VisBox],
    eye: Vec3,
    scale: f32,
    view_distance: f32,
    drawn: &mut Vec<bool>,
) {
    let view = if view_distance.is_finite() && view_distance > 0.0 {
        view_distance
    } else {
        1.0
    };
    // A NaN distance leaves the group drawn.
    let near = |b: &VisBox| {
        b.cull.is_none_or(|cull| {
            let distance = b.distance(eye) * scale;
            // A group is usually a building: a big box keeps its distance whatever the option says (T04-183).
            let view = eased_view_distance(view, shortening_share((b.half * 2.0).length()));
            distance.is_nan() || distance < limit(cull) * view
        })
    };
    drawn.clear();
    drawn.extend((0..boxes.len()).map(|start| {
        let mut at = Some(start);
        // Bounded by the list's length, so that a circle ends.
        for _ in 0..boxes.len() {
            let Some(b) = at.and_then(|i| boxes.get(i)) else {
                break;
            };
            if !near(b) {
                return false;
            }
            at = b.parent;
        }
        true
    }));
}

/// The multiplier the cull distances are compared with, for a quality `lod_bias` (the base-2 logarithm of
/// `ren_fLODBias`): the square root of `ren_fLODBias`, so a bias of +2 (4 times) halves every cull distance.
pub fn cull_factor(lod_bias: f32) -> f32 {
    (lod_bias.clamp(-4.0, 4.0) * 0.5).exp2()
}

/// The largest scale factor of a model-to-world matrix: its longest axis.
pub fn stretch_of(m: &Mat4) -> f32 {
    m.x_axis
        .truncate()
        .length()
        .max(m.y_axis.truncate().length())
        .max(m.z_axis.truncate().length())
}

/// The distance in metres from `eye` to the box `bounds` of a model placed by `model` (whose inverse is `inverse`):
/// 0 inside it. A matrix that cannot be inverted gives the distance to its origin.
pub fn box_distance(eye: Vec3, model: &Mat4, inverse: &Mat4, bounds: &Aabb) -> f32 {
    let local = inverse.transform_point3(eye);
    if !local.is_finite() {
        return eye.distance(model.w_axis.truncate());
    }
    let nearest = local.clamp(bounds.min, bounds.max);
    model.transform_vector3(local - nearest).length()
}

/// A usable distance: finite, positive; anything else counts as "none".
fn limit(v: f32) -> f32 {
    if v.is_nan() || v < 0.0 {
        f32::INFINITY
    } else {
        v
    }
}

impl MeshCull {
    /// How opaque a placement is drawn: 1 whole, 0 not at all, in between while it fades out.
    ///
    /// `near` is the distance to its box times the view's zoom; `stretch` its largest scale factor; `own` what the
    /// placement itself says; `bias_factor` the quality bias's [`cull_factor`] and `view_distance` the quality option
    /// (a multiplier on the cull distances, 1 for the original's own). The two make the distances shorter when the
    /// quality is low, but only as far as [`shortening_share`] of the placement's world size lets them; a bias
    /// below 0 and an option above 1 reach every placement. A NaN distance draws it whole.
    pub fn opacity(
        &self,
        near: f32,
        stretch: f32,
        own: PlacementCull,
        bias_factor: f32,
        view_distance: f32,
    ) -> f32 {
        if near.is_nan() {
            return 1.0;
        }
        let s = if stretch.is_finite() && stretch > 0.0 {
            stretch
        } else {
            1.0
        };
        let view = if view_distance.is_finite() && view_distance > 0.0 {
            view_distance
        } else {
            1.0
        };
        let share = shortening_share((self.bounds.max - self.bounds.min).length() * s);
        let view = eased_view_distance(view, share);
        let bias = if bias_factor.is_finite() && bias_factor > 0.0 {
            bias_factor
        } else {
            1.0
        };
        let scaled = near * eased_cull_factor(bias, share);
        let own_cull = own.cull.map_or(f32::INFINITY, limit);
        let object = (limit(self.object_cull) * s).min(own_cull) * view;
        let mesh = (limit(self.cull) * s).min(own_cull) * view;
        if scaled >= object || scaled >= mesh {
            return 0.0;
        }
        let fade = own.fade_length.map_or(limit(self.fade_length) * s, limit);
        if fade > 0.0 && fade.is_finite() && scaled > mesh - fade {
            ((mesh - scaled) / fade).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kleer() -> MeshCull {
        MeshCull {
            cull: 150.0,
            fade_length: 10.0,
            object_cull: 1000.0,
            bounds: Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)),
        }
    }

    #[test]
    fn a_model_is_whole_then_fades_over_its_last_metres_then_gone() {
        let k = kleer();
        let none = PlacementCull::default();
        assert_eq!(k.opacity(0.0, 1.0, none, 1.0, 1.0), 1.0);
        assert_eq!(k.opacity(139.9, 1.0, none, 1.0, 1.0), 1.0);
        assert!((k.opacity(145.0, 1.0, none, 1.0, 1.0) - 0.5).abs() < 1e-6);
        assert!(k.opacity(149.9, 1.0, none, 1.0, 1.0) > 0.0);
        assert_eq!(k.opacity(150.0, 1.0, none, 1.0, 1.0), 0.0);
        assert_eq!(k.opacity(5000.0, 1.0, none, 1.0, 1.0), 0.0);
    }

    #[test]
    fn it_is_never_drawn_nearer_than_the_cull_distance() {
        // The same scan the renderer does: the alpha only goes down with the distance, is 1 up to cull - fade.
        let k = kleer();
        let mut last = 1.0;
        for i in 0..20_000 {
            let d = i as f32 * 0.01;
            let a = k.opacity(d, 1.0, PlacementCull::default(), 1.0, 1.0);
            assert!(a <= last + 1e-6, "{d}");
            if d < 140.0 {
                assert_eq!(a, 1.0, "{d}");
            }
            last = a;
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn the_stretch_scales_the_distances_and_the_fade() {
        let k = kleer();
        let none = PlacementCull::default();
        // Twice the size: culled twice as far, fading over twice the length.
        assert!(k.opacity(299.0, 2.0, none, 1.0, 1.0) > 0.0);
        assert_eq!(k.opacity(300.0, 2.0, none, 1.0, 1.0), 0.0);
        assert_eq!(k.opacity(279.0, 2.0, none, 1.0, 1.0), 1.0);
        assert!((k.opacity(290.0, 2.0, none, 1.0, 1.0) - 0.5).abs() < 1e-6);
        // Nonsense counts as 1.
        assert!(k.opacity(149.0, f32::NAN, none, 1.0, 1.0) > 0.0);
        assert_eq!(k.opacity(150.0, 0.0, none, 1.0, 1.0), 0.0);
    }

    #[test]
    fn a_placement_shortens_the_distance_and_replaces_the_fade() {
        let k = kleer();
        let own = PlacementCull {
            cull: Some(40.0),
            fade_length: Some(20.0),
        };
        assert_eq!(k.opacity(19.0, 1.0, own, 1.0, 1.0), 1.0);
        assert!((k.opacity(30.0, 1.0, own, 1.0, 1.0) - 0.5).abs() < 1e-6);
        assert_eq!(k.opacity(40.0, 1.0, own, 1.0, 1.0), 0.0);
        // A longer own distance does not lengthen the mesh's.
        let long = PlacementCull {
            cull: Some(900.0),
            fade_length: None,
        };
        assert_eq!(k.opacity(150.0, 1.0, long, 1.0, 1.0), 0.0);
        // A zero fade length cuts without a fade.
        let hard = PlacementCull {
            cull: Some(40.0),
            fade_length: Some(0.0),
        };
        assert_eq!(k.opacity(39.9, 1.0, hard, 1.0, 1.0), 1.0);
        assert_eq!(k.opacity(40.0, 1.0, hard, 1.0, 1.0), 0.0);
        // An own distance of nothing is the mesh's.
        let unset = PlacementCull {
            cull: Some(f32::NAN),
            fade_length: None,
        };
        assert_eq!(k.opacity(100.0, 1.0, unset, 1.0, 1.0), 1.0);
    }

    #[test]
    fn the_model_cuts_off_without_a_fade() {
        let mut k = kleer();
        k.object_cull = 100.0;
        let none = PlacementCull::default();
        assert_eq!(k.opacity(99.9, 1.0, none, 1.0, 1.0), 1.0);
        assert_eq!(k.opacity(100.0, 1.0, none, 1.0, 1.0), 0.0);
        // No limit: the sentinel of the files.
        k.object_cull = 3.0e38;
        k.cull = 3.0e38;
        assert_eq!(k.opacity(1.0e6, 1.0, none, 1.0, 1.0), 1.0);
    }

    #[test]
    fn the_view_distance_option_multiplies_the_distance() {
        let k = kleer();
        let none = PlacementCull::default();
        assert_eq!(k.opacity(200.0, 1.0, none, 1.0, 2.0), 1.0);
        assert_eq!(k.opacity(300.0, 1.0, none, 1.0, 2.0), 0.0);
        assert_eq!(k.opacity(100.0, 1.0, none, 1.0, 0.5), 0.0);
        // Nonsense is the original's own.
        assert!(k.opacity(149.0, 1.0, none, 1.0, f32::NAN) > 0.0);
    }

    #[test]
    fn the_bias_is_the_square_root_of_the_lod_setting() {
        assert_eq!(cull_factor(0.0), 1.0);
        assert!((cull_factor(2.0) - 2.0).abs() < 1e-6);
        assert!((cull_factor(-2.0) - 0.5).abs() < 1e-6);
        assert!(cull_factor(f32::MAX).is_finite());
        // A finer setting (Ultra's -0.5) keeps things farther, never nearer.
        assert!(cull_factor(-0.5) < 1.0);
    }

    fn vis(center: Vec3, cull: Option<f32>, parent: Option<usize>) -> VisBox {
        VisBox {
            rotation: Quat::IDENTITY,
            center,
            half: Vec3::new(10.0, 2.0, 1.0),
            cull,
            parent,
        }
    }

    fn drawn(boxes: &[VisBox], eye: Vec3, scale: f32, view: f32) -> Vec<bool> {
        let mut out = Vec::new();
        vis_groups_drawn(boxes, eye, scale, view, &mut out);
        out
    }

    #[test]
    fn a_vis_group_is_cut_past_its_distance_to_the_box() {
        let boxes = [
            vis(Vec3::ZERO, Some(100.0), None),
            vis(Vec3::ZERO, None, None),
        ];
        let at = |x: f32| drawn(&boxes, Vec3::new(x, 0.0, 0.0), 1.0, 1.0);
        // Inside, and just short of and past 100 m from the face at x = 10.
        assert_eq!(at(3.0), [true, true]);
        assert_eq!(at(109.9), [true, true]);
        assert_eq!(at(110.1), [false, true]);
        assert_eq!(at(1.0e9), [false, true]);
        // The view-distance option and the zoom move it.
        let far = Vec3::new(150.0, 0.0, 0.0);
        assert_eq!(drawn(&boxes, far, 1.0, 2.0), [true, true]);
        assert_eq!(drawn(&boxes, far, 0.5, 1.0), [true, true]);
        assert_eq!(drawn(&boxes, Vec3::splat(f32::NAN), 1.0, 1.0), [true, true]);
    }

    #[test]
    fn a_turned_vis_box_is_measured_along_its_own_edges() {
        let mut b = vis(Vec3::new(5.0, 0.0, 0.0), Some(20.0), None);
        b.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        // The long edge now lies along z.
        assert!((b.distance(Vec3::new(5.0, 0.0, 30.0)) - 20.0).abs() < 1e-3);
        assert!((b.distance(Vec3::new(35.0, 0.0, 0.0)) - 29.0).abs() < 1e-3);
    }

    #[test]
    fn a_nested_vis_group_needs_its_outer_box_too() {
        let boxes = [
            vis(Vec3::new(500.0, 0.0, 0.0), Some(50.0), None),
            vis(Vec3::ZERO, Some(50.0), Some(0)),
            vis(Vec3::ZERO, None, Some(2)),
        ];
        // Beside the inner box, far from the outer one; a box that is its own parent ends.
        assert_eq!(drawn(&boxes, Vec3::ZERO, 1.0, 1.0), [false, false, true]);
        let between = Vec3::new(500.0, 0.0, 0.0);
        assert_eq!(drawn(&boxes, between, 1.0, 1.0), [true, false, true]);
    }

    #[test]
    fn the_distance_is_to_the_box_not_the_origin() {
        let b = Aabb::new(Vec3::new(-5.0, 0.0, -5.0), Vec3::new(5.0, 2.0, 5.0));
        let m = Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0));
        let inv = m.inverse();
        // Eye 10 m from the origin along x is 5 m from the box.
        assert!((box_distance(Vec3::new(110.0, 1.0, 0.0), &m, &inv, &b) - 5.0).abs() < 1e-4);
        // Inside the box: 0.
        assert_eq!(box_distance(Vec3::new(101.0, 1.0, 0.0), &m, &inv, &b), 0.0);
        // Scaled by 2 (and turned): the box is 10 m wide each way.
        let m = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::ZERO,
        );
        let d = box_distance(Vec3::new(0.0, 0.0, 30.0), &m, &m.inverse(), &b);
        assert!((d - 20.0).abs() < 1e-3, "{d}");
        // A matrix that cannot be inverted: the origin.
        let flat = Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
        let d = box_distance(Vec3::new(3.0, 4.0, 0.0), &flat, &flat.inverse(), &b);
        assert!(d.is_finite());
    }

    /// A building: 30 m wide, a diagonal of about 52 m, the authored distance 300 m and a fade of 10 m.
    fn building() -> MeshCull {
        MeshCull {
            cull: 300.0,
            fade_length: 10.0,
            object_cull: NO_LIMIT,
            bounds: Aabb::new(Vec3::new(-15.0, 0.0, -15.0), Vec3::new(15.0, 30.0, 15.0)),
        }
    }

    /// What the cull distance of a placement was before T04-183: both quality shortenings applied to everything.
    fn old_opacity(
        m: &MeshCull,
        near: f32,
        stretch: f32,
        own: PlacementCull,
        bias_factor: f32,
        view: f32,
    ) -> f32 {
        let scaled = near * bias_factor;
        let own_cull = own.cull.map_or(f32::INFINITY, limit);
        let object = (limit(m.object_cull) * stretch).min(own_cull) * view;
        let mesh = (limit(m.cull) * stretch).min(own_cull) * view;
        if scaled >= object || scaled >= mesh {
            return 0.0;
        }
        let fade = own
            .fade_length
            .map_or(limit(m.fade_length) * stretch, limit);
        if fade > 0.0 && fade.is_finite() && scaled > mesh - fade {
            ((mesh - scaled) / fade).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    #[test]
    fn a_big_placement_keeps_its_authored_distance_and_fade_on_the_lower_levels() {
        let b = building();
        let none = PlacementCull::default();
        // Medium (bias 1, option 0.8) and Low (bias 2, option 0.6) as the presets give them.
        for (bias, view) in [(1.0, 0.8), (2.0, 0.6), (3.0, 0.5)] {
            let f = cull_factor(bias);
            assert_eq!(b.opacity(0.0, 1.0, none, f, view), 1.0);
            assert_eq!(b.opacity(150.0, 1.0, none, f, view), 1.0, "{bias}");
            assert_eq!(b.opacity(289.0, 1.0, none, f, view), 1.0, "{bias}");
            assert!(
                (b.opacity(295.0, 1.0, none, f, view) - 0.5).abs() < 1e-5,
                "{bias}"
            );
            assert_eq!(b.opacity(300.0, 1.0, none, f, view), 0.0, "{bias}");
            // What the placement itself says still shortens it.
            let own = PlacementCull {
                cull: Some(100.0),
                fade_length: None,
            };
            assert_eq!(b.opacity(89.0, 1.0, own, f, view), 1.0);
            assert_eq!(b.opacity(100.0, 1.0, own, f, view), 0.0);
        }
        // A small model of the same distance is still cut nearer: Medium 150 m * 0.8 / sqrt 2.
        let k = kleer();
        let f = cull_factor(1.0);
        assert_eq!(k.opacity(70.0, 1.0, none, f, 0.8), 1.0);
        assert_eq!(k.opacity(85.0, 1.0, none, f, 0.8), 0.0);
        assert_eq!(k.opacity(85.0, 1.0, none, 1.0, 1.0), 1.0);
        // The same model stretched big (box diagonal 3.5 m * 6 = 21 m) keeps its distance, 6 times 150 m.
        assert_eq!(k.opacity(830.0, 6.0, none, f, 0.8), 1.0);
        assert_eq!(k.opacity(900.0, 6.0, none, f, 0.8), 0.0);
    }

    #[test]
    fn the_share_is_whole_for_small_nothing_for_big_and_never_rises() {
        assert_eq!(shortening_share(0.0), 1.0);
        assert_eq!(shortening_share(SHORTEN_FULL_BELOW), 1.0);
        assert_eq!(shortening_share(SHORTEN_NONE_ABOVE), 0.0);
        assert_eq!(shortening_share(1.0e6), 0.0);
        assert_eq!(shortening_share(f32::INFINITY), 0.0);
        let mid = shortening_share((SHORTEN_FULL_BELOW + SHORTEN_NONE_ABOVE) * 0.5);
        assert!((mid - 0.5).abs() < 1e-6, "{mid}");
        let mut last = 1.0;
        for i in 0..5000 {
            let s = shortening_share(i as f32 * 0.01);
            assert!((0.0..=1.0).contains(&s));
            assert!(s <= last, "{i}");
            last = s;
        }
        // Nonsense counts as small: today's cut.
        assert_eq!(shortening_share(f32::NAN), 1.0);
        assert_eq!(shortening_share(-3.0), 1.0);
    }

    #[test]
    fn a_larger_placement_is_never_cut_nearer_than_a_smaller_one() {
        // The same distance, the model stretched more and more: what is drawn only grows (the fade is
        // in the model's space, so it is not compared: whether a placement is drawn at all is).
        let k = kleer();
        let none = PlacementCull::default();
        for (bias, view) in [(1.0, 0.8), (2.0, 0.6)] {
            let f = cull_factor(bias);
            let mut last = false;
            for i in 1..400 {
                let stretch = i as f32 * 0.05;
                let drawn = k.opacity(100.0, stretch, none, f, view) > 0.0;
                assert!(drawn || !last, "{bias} {stretch}");
                last = drawn;
            }
        }
        // And the cut distance of one placement grows smoothly with its size: no jump past a metre of it.
        let f = cull_factor(2.0);
        let mut last_cut = 0.0f32;
        for i in 0..2000 {
            let stretch = 1.0 + i as f32 * 0.005;
            // The nearest distance at which it is gone.
            let (mut lo, mut hi) = (0.0f32, 5000.0f32);
            for _ in 0..40 {
                let mid = (lo + hi) * 0.5;
                if k.opacity(mid, stretch, none, f, 0.6) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            assert!(lo >= last_cut - 1e-2, "{stretch}");
            last_cut = lo;
        }
    }

    #[test]
    fn the_default_quality_and_every_raised_one_are_what_they_were() {
        let none = PlacementCull::default();
        let own = PlacementCull {
            cull: Some(60.0),
            fade_length: Some(7.0),
        };
        let boxes = [
            kleer(),
            building(),
            MeshCull {
                bounds: Aabb::new(Vec3::splat(-6.0), Vec3::splat(6.0)),
                ..kleer()
            },
        ];
        // Bias 0, option 1: and a finer bias, a longer option: nothing a size could change.
        for m in &boxes {
            for (f, view) in [
                (1.0, 1.0),
                (cull_factor(-0.5), 1.0),
                (cull_factor(-1.0), 1.5),
                (1.0, 2.0),
            ] {
                for stretch in [0.5, 1.0, 1.7, 6.0] {
                    for own in [none, own] {
                        for i in 0..4000 {
                            let near = i as f32 * 0.37;
                            let new = m.opacity(near, stretch, own, f, view).to_bits();
                            let old = old_opacity(m, near, stretch, own, f, view).to_bits();
                            assert_eq!(new, old, "{near} {stretch} {f} {view}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_size_that_is_not_a_number_is_safe() {
        let none = PlacementCull::default();
        let f = cull_factor(1.0);
        let mut k = kleer();
        // An unusable box counts as small: today's cut, and no panic.
        k.bounds = Aabb::new(Vec3::splat(f32::NAN), Vec3::splat(f32::NAN));
        assert_eq!(k.opacity(70.0, 1.0, none, f, 0.8), 1.0);
        assert_eq!(k.opacity(90.0, 1.0, none, f, 0.8), 0.0);
        // An endless one counts as big.
        k.bounds = Aabb::new(Vec3::splat(f32::NEG_INFINITY), Vec3::splat(f32::INFINITY));
        assert_eq!(k.opacity(130.0, 1.0, none, f, 0.8), 1.0);
        assert_eq!(k.opacity(150.0, 1.0, none, f, 0.8), 0.0);
        // A nonsense stretch, bias factor or option never gives anything but a number in 0 to 1.
        let k = building();
        for stretch in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
            for f in [f32::NAN, f32::INFINITY, 0.0, -2.0, 1.0e30] {
                for view in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
                    let o = k.opacity(100.0, stretch, none, f, view);
                    assert!((0.0..=1.0).contains(&o), "{stretch} {f} {view} {o}");
                }
            }
        }
    }

    #[test]
    fn a_big_vis_group_keeps_its_distance_a_small_one_is_cut() {
        let big = vis(Vec3::ZERO, Some(100.0), None);
        let mut small = vis(Vec3::ZERO, Some(100.0), None);
        small.half = Vec3::splat(1.0);
        // 10 m past the big box's face (x = 10) and past the small one's (x = 1): 100 m * 0.6 = 60 m for the small.
        let at = |b: &VisBox, x: f32, view: f32| drawn(&[*b], Vec3::new(x, 0.0, 0.0), 1.0, view)[0];
        assert!(at(&big, 99.0, 0.6));
        assert!(!at(&big, 111.0, 0.6));
        assert!(at(&small, 58.0, 0.6));
        assert!(!at(&small, 63.0, 0.6));
        // The default, and an option above 1, as they were.
        assert!(at(&small, 99.0, 1.0) && !at(&small, 102.0, 1.0));
        assert!(at(&small, 150.0, 2.0) && !at(&small, 205.0, 2.0));
        assert!(at(&big, 150.0, 2.0) && !at(&big, 215.0, 2.0));
        // A nested group is judged box by box, each by its own size.
        let boxes = [big, small];
        let mut inner = boxes;
        inner[1].parent = Some(0);
        assert_eq!(
            drawn(&inner, Vec3::new(80.0, 0.0, 0.0), 1.0, 0.6),
            [true, false]
        );
    }
}
