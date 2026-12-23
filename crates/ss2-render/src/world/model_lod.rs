//! Levels of detail by distance (RFC 0013 amendment 50, T04-024b): a mesh that is a level of a model
//! ([`ss2_render_api::model_lod::MeshLod`]) is drawn only where the model's level for that distance is this mesh's.
//!
//! The distance is the eye's to the placement's origin (its matrix's translation), scaled by
//! [`ss2_render_api::model_lod::lod_distance`]: the view's zoom, the quality bias and the placement's largest scale.
//! A static batch keeps one origin and one scale per instance (`BatchLod`), and the frame draws the runs of
//! consecutive instances that choose its level; a skinned draw is shown or not by its transform's origin.

use std::collections::HashMap;
use std::ops::Range;

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::model_lod::{MeshLod, lod_distance};
use ss2_render_api::{Camera, Projection};

use super::{GpuBatch, MeshHandle, SkinnedMeshHandle, WorldGpu};
use crate::context::RenderError;

/// The instance ranges of one batch that are drawn this frame ([`WorldGpu::drawn_runs`]).
pub(super) enum Runs {
    /// The whole batch.
    All(Option<Range<u32>>),
    /// The runs that choose the batch's level.
    Some(std::vec::IntoIter<Range<u32>>),
}

impl Iterator for Runs {
    type Item = Range<u32>;

    fn next(&mut self) -> Option<Range<u32>> {
        match self {
            Runs::All(one) => one.take(),
            Runs::Some(runs) => runs.next(),
        }
    }
}

impl WorldGpu {
    /// The instance ranges of `b` to draw: all of them, or for a batch whose mesh is a level of detail the runs that
    /// choose its level at the frame's eye.
    pub(super) fn drawn_runs(&self, b: &GpuBatch) -> Runs {
        match &b.lod {
            Some(lod) => Runs::Some(self.lod.runs(lod, &b.instances).into_iter()),
            None => Runs::All(Some(b.instances.clone())),
        }
    }

    /// Make `mesh` a level of detail of a model: drawn only where the model's level is its own (RFC 0013 amendment
    /// 49). Call it before the batches that use the mesh are set.
    pub(crate) fn set_mesh_lod(
        &mut self,
        mesh: MeshHandle,
        lod: MeshLod,
    ) -> Result<(), RenderError> {
        let index = self.mesh_index(mesh)?;
        self.lod.tag_mesh(index, lod);
        Ok(())
    }

    /// [`WorldGpu::set_mesh_lod`] for a skinned mesh, which takes effect for the draws that use it at once.
    pub(crate) fn set_skinned_mesh_lod(
        &mut self,
        mesh: SkinnedMeshHandle,
        lod: MeshLod,
    ) -> Result<(), RenderError> {
        let index = self.skinned_mesh_index(mesh)?;
        self.lod.tag_skinned(index, lod);
        Ok(())
    }

    /// The quality's `lod_bias` ([`ss2_render_api::model_lod::distance_factor`]), from the next frame on.
    pub(crate) fn set_lod_bias(&mut self, bias: f32) {
        if bias.is_finite() {
            self.lod.bias = bias.clamp(-1.0, 3.0);
        }
    }

    pub(crate) fn lod_bias(&self) -> f32 {
        self.lod.bias
    }
}

/// The levels of detail the world is drawn with.
pub(super) struct LodState {
    /// The quality bias ([`ss2_render_api::quality::QualitySettings::lod_bias`]): 2 to this multiplies every distance.
    pub(super) bias: f32,
    /// The static meshes that are a level of a model, by mesh index.
    meshes: HashMap<u32, MeshLod>,
    /// The skinned meshes that are, by mesh index.
    skinned: HashMap<u32, MeshLod>,
    /// The eye and the view's zoom of the frame being drawn.
    eye: Vec3,
    zoom: f32,
}

impl Default for LodState {
    fn default() -> Self {
        Self {
            bias: 0.0,
            meshes: HashMap::new(),
            skinned: HashMap::new(),
            eye: Vec3::ZERO,
            zoom: 1.0,
        }
    }
}

/// What a batch needs to choose its instances: its level and each instance's origin and scale.
pub(super) struct BatchLod {
    lod: MeshLod,
    places: Vec<(Vec3, f32)>,
}

/// The largest scale of a model-to-world matrix: its longest axis.
fn stretch_of(m: &Mat4) -> f32 {
    m.x_axis
        .truncate()
        .length()
        .max(m.y_axis.truncate().length())
        .max(m.z_axis.truncate().length())
}

/// The view's zoom for the level choice: `tan(horizontal fov / 2)`, 1 for an orthographic view (the reciprocal of
/// the factor the crumbs' draw distance takes, `crumbs::view_scale`).
fn zoom_of(camera: &Camera, aspect: f32) -> f32 {
    match camera.projection {
        Projection::Perspective { fov_y, .. } => (fov_y * 0.5).tan() * aspect,
        Projection::Orthographic { .. } => 1.0,
    }
}

impl LodState {
    /// Make mesh `index` a level of a model.
    pub(super) fn tag_mesh(&mut self, index: u32, lod: MeshLod) {
        self.meshes.insert(index, lod);
    }

    /// Make skinned mesh `index` a level of a model.
    pub(super) fn tag_skinned(&mut self, index: u32, lod: MeshLod) {
        self.skinned.insert(index, lod);
    }

    /// Forget every tag (the world's meshes are gone).
    pub(super) fn clear(&mut self) {
        self.meshes.clear();
        self.skinned.clear();
    }

    /// Whether static mesh `index` is a level of detail after the first: what the lighting boxes leave out.
    pub(super) fn is_coarser(&self, index: u32) -> bool {
        self.meshes.get(&index).is_some_and(|l| l.level > 0)
    }

    /// Take the frame's eye and zoom.
    pub(super) fn begin_frame(&mut self, camera: &Camera, aspect: f32) {
        self.eye = camera.position;
        self.zoom = zoom_of(camera, aspect);
    }

    fn level_at(&self, lod: &MeshLod, origin: Vec3, stretch: f32) -> bool {
        let distance = lod_distance(self.eye.distance(origin), self.zoom, self.bias, stretch);
        lod.is_drawn_at(distance)
    }

    /// What `mesh` (a static mesh index) needs of a batch drawing it at `instances`; `None` for a mesh that is no level
    /// of a model, which draws all of its instances.
    pub(super) fn batch_of(&self, mesh: u32, instances: &[Mat4]) -> Option<BatchLod> {
        let lod = self.meshes.get(&mesh)?.clone();
        let places = instances
            .iter()
            .map(|m| (m.w_axis.truncate(), stretch_of(m)))
            .collect();
        Some(BatchLod { lod, places })
    }

    /// The runs of consecutive instances of the batch (`range` of the instance buffer, one place each) whose
    /// level is the batch's own.
    pub(super) fn runs(&self, batch: &BatchLod, range: &Range<u32>) -> Vec<Range<u32>> {
        let mut runs = Vec::new();
        let mut start = None;
        for (i, &(origin, stretch)) in (range.start..range.end).zip(&batch.places) {
            let shown = self.level_at(&batch.lod, origin, stretch);
            match (shown, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    runs.push(s..i);
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            runs.push(s..range.end.min(range.start + batch.places.len() as u32));
        }
        runs
    }

    /// Whether instance `instance` (an index of the instance buffer) of a batch that starts at `first` is drawn at
    /// this level.
    pub(super) fn shows(&self, batch: &BatchLod, first: u32, instance: u32) -> bool {
        batch
            .places
            .get((instance - first) as usize)
            .is_none_or(|&(origin, stretch)| self.level_at(&batch.lod, origin, stretch))
    }

    /// Whether the skinned draw of skinned mesh `mesh` placed by `transform` is drawn at this distance.
    pub(super) fn shows_skinned(&self, mesh: u32, transform: &Mat4) -> bool {
        self.skinned.get(&mesh).is_none_or(|lod| {
            self.level_at(lod, transform.w_axis.truncate(), stretch_of(transform))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::model_lod::DistanceLods;

    fn state_at(eye: Vec3) -> LodState {
        LodState {
            eye,
            ..LodState::default()
        }
    }

    fn lods() -> DistanceLods {
        DistanceLods::new(vec![10.0, 30.0]).unwrap()
    }

    fn at(x: f32) -> Mat4 {
        Mat4::from_translation(Vec3::new(x, 0.0, 0.0))
    }

    #[test]
    fn a_batch_draws_the_runs_of_instances_at_its_level() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_mesh(0, MeshLod::new(lods(), 0).unwrap());
        s.tag_mesh(1, MeshLod::new(lods(), 1).unwrap());
        // Distances 5, 15, 20, 5, 40, 12.
        let places: Vec<Mat4> = [5.0, 15.0, 20.0, 5.0, 40.0, 12.0].map(at).to_vec();
        let near = s.batch_of(0, &places).unwrap();
        let mid = s.batch_of(1, &places).unwrap();
        assert!(
            s.batch_of(7, &places).is_none(),
            "an untagged mesh draws everything"
        );
        let range = 100..106;
        assert_eq!(s.runs(&near, &range), vec![100..101, 103..104]);
        assert_eq!(s.runs(&mid, &range), vec![101..103, 104..106]);
        assert!(s.shows(&near, 100, 103) && !s.shows(&near, 100, 104));
        assert!(s.shows(&mid, 100, 105) && s.shows(&mid, 100, 104));
    }

    #[test]
    fn every_instance_is_drawn_by_exactly_one_level() {
        let mut s = state_at(Vec3::new(1.0, 2.0, 3.0));
        let places: Vec<Mat4> = (0..500).map(|i| at(i as f32 * 0.37 - 20.0)).collect();
        let levels = DistanceLods::new(vec![10.0, 30.0, 70.0]).unwrap();
        for l in 0..3 {
            s.tag_mesh(l, MeshLod::new(levels.clone(), l as u8).unwrap());
        }
        let mut count = vec![0u32; 500];
        for l in 0..3 {
            let b = s.batch_of(l, &places).unwrap();
            for r in s.runs(&b, &(0..500)) {
                for i in r {
                    count[i as usize] += 1;
                }
            }
        }
        assert!(count.iter().all(|&c| c == 1));
    }

    #[test]
    fn the_bias_and_the_stretch_move_the_switch() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_mesh(0, MeshLod::new(lods(), 0).unwrap());
        let near = |s: &LodState, m: Mat4| {
            let b = s.batch_of(0, &[m]).unwrap();
            !s.runs(&b, &(0..1)).is_empty()
        };
        assert!(near(&s, at(9.0)));
        assert!(!near(&s, at(11.0)));
        // A model twice as big keeps its finest level twice as far; a bias of 1 halves the reach.
        assert!(near(&s, at(11.0) * Mat4::from_scale(Vec3::splat(2.0))));
        s.bias = 1.0;
        assert!(near(&s, at(4.0)));
        assert!(!near(&s, at(6.0)));
        s.bias = -1.0;
        assert!(near(&s, at(19.0)));
    }

    #[test]
    fn a_zoomed_view_judges_models_nearer() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_skinned(3, MeshLod::new(lods(), 0).unwrap());
        assert!(!s.shows_skinned(3, &at(12.0)));
        s.zoom = 0.5;
        assert!(s.shows_skinned(3, &at(12.0)));
        assert!(
            s.shows_skinned(9, &at(500.0)),
            "an untagged mesh is always shown"
        );
        assert!(!s.is_coarser(3));
        s.tag_mesh(4, MeshLod::new(lods(), 1).unwrap());
        assert!(s.is_coarser(4));
    }

    #[test]
    fn the_zoom_is_the_tangent_of_half_the_horizontal_field() {
        // A vertical field whose half tangent is 0.5 on a 2:1 view is a horizontal one of 1.0: 90 degrees.
        let camera = Camera {
            projection: Projection::Perspective {
                fov_y: 2.0 * 0.5f32.atan(),
                near: 0.1,
            },
            ..Camera::default()
        };
        assert!((zoom_of(&camera, 2.0) - 1.0).abs() < 1e-6);
        let ortho = Camera {
            projection: Projection::Orthographic {
                height: 10.0,
                near: 0.1,
                far: 100.0,
            },
            ..Camera::default()
        };
        assert_eq!(zoom_of(&ortho, 1.5), 1.0);
    }
}
