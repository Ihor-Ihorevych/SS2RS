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

use ss2_core::math::{Mat4, Quat, Vec3};

use crate::Aabb;

/// What the engine's own default fade length is, metres in a model's space: the same in every `.bmf` of the install.
pub const DEFAULT_FADE_LENGTH: f32 = 10.0;

/// A distance at or above this is "no limit" (the files use a very large sentinel).
pub const NO_LIMIT: f32 = 1.0e30;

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
/// box it is nested in, than that box's cull distance times the `view_distance` option. The distance is cut at once,
/// without a fade. `scale` multiplies the measured distance: the view's zoom times the quality bias's
/// [`cull_factor`], the latter never above 1, so that no setting cuts a group nearer than the level says.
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
    /// `scaled` is the distance to its box times the view's zoom and [`cull_factor`]; `stretch` its largest scale
    /// factor; `own` what the placement itself says; `view_distance` the quality option (a multiplier on the cull
    /// distances, 1 for the original's own). A NaN distance draws it whole.
    pub fn opacity(
        &self,
        scaled: f32,
        stretch: f32,
        own: PlacementCull,
        view_distance: f32,
    ) -> f32 {
        if scaled.is_nan() {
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
        assert_eq!(k.opacity(0.0, 1.0, none, 1.0), 1.0);
        assert_eq!(k.opacity(139.9, 1.0, none, 1.0), 1.0);
        assert!((k.opacity(145.0, 1.0, none, 1.0) - 0.5).abs() < 1e-6);
        assert!(k.opacity(149.9, 1.0, none, 1.0) > 0.0);
        assert_eq!(k.opacity(150.0, 1.0, none, 1.0), 0.0);
        assert_eq!(k.opacity(5000.0, 1.0, none, 1.0), 0.0);
    }

    #[test]
    fn it_is_never_drawn_nearer_than_the_cull_distance() {
        // The same scan the renderer does: the alpha only goes down with the distance, is 1 up to cull - fade.
        let k = kleer();
        let mut last = 1.0;
        for i in 0..20_000 {
            let d = i as f32 * 0.01;
            let a = k.opacity(d, 1.0, PlacementCull::default(), 1.0);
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
        assert!(k.opacity(299.0, 2.0, none, 1.0) > 0.0);
        assert_eq!(k.opacity(300.0, 2.0, none, 1.0), 0.0);
        assert_eq!(k.opacity(279.0, 2.0, none, 1.0), 1.0);
        assert!((k.opacity(290.0, 2.0, none, 1.0) - 0.5).abs() < 1e-6);
        // Nonsense counts as 1.
        assert!(k.opacity(149.0, f32::NAN, none, 1.0) > 0.0);
        assert_eq!(k.opacity(150.0, 0.0, none, 1.0), 0.0);
    }

    #[test]
    fn a_placement_shortens_the_distance_and_replaces_the_fade() {
        let k = kleer();
        let own = PlacementCull {
            cull: Some(40.0),
            fade_length: Some(20.0),
        };
        assert_eq!(k.opacity(19.0, 1.0, own, 1.0), 1.0);
        assert!((k.opacity(30.0, 1.0, own, 1.0) - 0.5).abs() < 1e-6);
        assert_eq!(k.opacity(40.0, 1.0, own, 1.0), 0.0);
        // A longer own distance does not lengthen the mesh's.
        let long = PlacementCull {
            cull: Some(900.0),
            fade_length: None,
        };
        assert_eq!(k.opacity(150.0, 1.0, long, 1.0), 0.0);
        // A zero fade length cuts without a fade.
        let hard = PlacementCull {
            cull: Some(40.0),
            fade_length: Some(0.0),
        };
        assert_eq!(k.opacity(39.9, 1.0, hard, 1.0), 1.0);
        assert_eq!(k.opacity(40.0, 1.0, hard, 1.0), 0.0);
        // An own distance of nothing is the mesh's.
        let unset = PlacementCull {
            cull: Some(f32::NAN),
            fade_length: None,
        };
        assert_eq!(k.opacity(100.0, 1.0, unset, 1.0), 1.0);
    }

    #[test]
    fn the_model_cuts_off_without_a_fade() {
        let mut k = kleer();
        k.object_cull = 100.0;
        let none = PlacementCull::default();
        assert_eq!(k.opacity(99.9, 1.0, none, 1.0), 1.0);
        assert_eq!(k.opacity(100.0, 1.0, none, 1.0), 0.0);
        // No limit: the sentinel of the files.
        k.object_cull = 3.0e38;
        k.cull = 3.0e38;
        assert_eq!(k.opacity(1.0e6, 1.0, none, 1.0), 1.0);
    }

    #[test]
    fn the_view_distance_option_multiplies_the_distance() {
        let k = kleer();
        let none = PlacementCull::default();
        assert_eq!(k.opacity(200.0, 1.0, none, 2.0), 1.0);
        assert_eq!(k.opacity(300.0, 1.0, none, 2.0), 0.0);
        assert_eq!(k.opacity(100.0, 1.0, none, 0.5), 0.0);
        // Nonsense is the original's own.
        assert!(k.opacity(149.0, 1.0, none, f32::NAN) > 0.0);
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
}
