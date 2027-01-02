//! Levels of detail and cull distances by distance (RFC 0013 amendments 51, T04-024b, and 53, T04-024c): a mesh that is a
//! level of a model ([`ss2_render_api::model_lod::MeshLod`]) is drawn only where the model's level for that distance is
//! this mesh's, and a mesh that has a [`MeshCull`] is not drawn past the model's cull distance and fades out before it.
//!
//! The distance is the eye's to the placement's **box** (the model's own box, moved by the placement's matrix) when the
//! mesh has a cull, else to its origin (the matrix's translation), scaled by [`ss2_render_api::model_lod::lod_distance`]
//! for the level and by [`ss2_render_api::model_cull::cull_factor`] for the cull: the view's zoom, the quality bias and
//! the placement's largest scale. A static batch keeps one place per instance ([`BatchLod`]) and, once a frame
//! ([`LodState::update`]), the runs of consecutive instances that are drawn and each instance's opacity; a skinned draw
//! is judged by its transform ([`LodState::opacity_of_skinned`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::model_cull::{
    MeshCull, PlacementCull, VisBox, box_distance, cull_factor, stretch_of, vis_groups_drawn,
};
use ss2_render_api::model_lod::{MeshLod, lod_distance};
use ss2_render_api::{Camera, Frustum, Projection, Visibility};

use super::{GpuBatch, MeshHandle, SkinnedMeshHandle, WorldGpu};
use crate::context::RenderError;

/// The instance ranges of one batch that are drawn this frame ([`WorldGpu::drawn_runs`]).
pub(super) enum Runs<'a> {
    /// The whole batch.
    All(Option<Range<u32>>),
    /// The runs that were chosen for the frame ([`LodState::update`]).
    Some(std::iter::Cloned<std::slice::Iter<'a, Range<u32>>>),
}

impl Iterator for Runs<'_> {
    type Item = Range<u32>;

    fn next(&mut self) -> Option<Range<u32>> {
        match self {
            Runs::All(one) => one.take(),
            Runs::Some(runs) => runs.next(),
        }
    }
}

impl<'a> Runs<'a> {
    /// What a pass of its own (layered ground, water) draws of a batch of `count` instances: those of them that are in range
    /// at the frame's eye (T04-195).
    pub(super) fn in_range(lod: Option<&'a BatchLod>, count: u32) -> Self {
        match lod {
            Some(lod) => Runs::Some(lod.runs.iter().cloned()),
            None => Runs::All(Some(0..count)),
        }
    }
}

/// The parts of a batch's runs whose instances the view can show ([`WorldGpu::drawn_runs`]).
pub(super) struct SeenRuns<'a> {
    batch: &'a GpuBatch,
    frustum: &'a Frustum,
    runs: Runs<'a>,
    /// What is left of the run being cut.
    rest: Range<u32>,
}

impl Iterator for SeenRuns<'_> {
    type Item = Range<u32>;

    fn next(&mut self) -> Option<Range<u32>> {
        loop {
            let seen = |i: &u32| self.batch.seen(*i, self.frustum);
            if let Some(start) = self.rest.clone().find(seen) {
                let end = (start + 1..self.rest.end)
                    .find(|i| !seen(i))
                    .unwrap_or(self.rest.end);
                self.rest.start = end;
                return Some(start..end);
            }
            self.rest = self.runs.next()?;
        }
    }
}

impl GpuBatch {
    /// Whether the view can show `instance` (an index into the instance buffer) in the world. Never `false` for one it
    /// shows, except for those of the sky ([`super::sky_scene`]).
    pub(super) fn seen(&self, instance: u32, frustum: &Frustum) -> bool {
        !self.in_sky.contains(&instance)
            && self
                .placed
                .get((instance - self.instances.start) as usize)
                .is_none_or(|b| frustum.test_aabb(*b) != Visibility::Outside)
    }

    /// Whether none of the instances `run` (indices into the instance buffer) is fading out.
    pub(super) fn is_whole(&self, run: &Range<u32>) -> bool {
        let at = |i: u32| (i - self.instances.start) as usize;
        self.lod
            .as_ref()
            .and_then(|lod| lod.written.get(at(run.start)..at(run.end)))
            .is_none_or(|faded| faded.iter().all(|&f| f == 0))
    }
}

impl WorldGpu {
    /// Per batch, the instance ranges `camera` can show on a square target, for the tests.
    #[cfg(test)]
    pub(crate) fn runs_seen(&self, camera: &Camera) -> Vec<Vec<Range<u32>>> {
        let frustum = Frustum::from_camera(camera, 1.0);
        let batches = self.batches.iter();
        batches
            .map(|b| self.drawn_runs(b, &frustum).collect())
            .collect()
    }

    /// The instance ranges of `b` to draw: those the view can show, of all of them or, for a batch whose mesh has a
    /// level of detail or a cull distance, of the runs that are drawn at the frame's eye.
    pub(super) fn drawn_runs<'a>(&self, b: &'a GpuBatch, frustum: &'a Frustum) -> SeenRuns<'a> {
        SeenRuns {
            batch: b,
            frustum,
            runs: match &b.lod {
                Some(lod) => Runs::Some(lod.runs.iter().cloned()),
                None => Runs::All(Some(b.instances.clone())),
            },
            rest: 0..0,
        }
    }

    /// A batch holds the levels of its mesh: the list is made again when it draws `mesh`. That of a model read in play
    /// is in no batch yet (T03-104: the first shot of a weapon made the whole level's batches again).
    fn remake_batches_of(&mut self, mesh: MeshHandle) {
        if self.kept_list.draws(mesh) {
            self.kept_list.make_again();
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
        self.lod.tag_mesh(index).lod = Some(lod);
        self.remake_batches_of(mesh);
        Ok(())
    }

    /// [`WorldGpu::set_mesh_lod`] for a skinned mesh, which takes effect for the draws that use it at once.
    pub(crate) fn set_skinned_mesh_lod(
        &mut self,
        mesh: SkinnedMeshHandle,
        lod: MeshLod,
    ) -> Result<(), RenderError> {
        let index = self.skinned_mesh_index(mesh)?;
        self.lod.tag_skinned(index).lod = Some(lod);
        Ok(())
    }

    /// Give `mesh` its model's cull distance and fade-out (RFC 0013 amendment 53). Call it before the batches that use
    /// the mesh are set.
    pub(crate) fn set_mesh_cull(
        &mut self,
        mesh: MeshHandle,
        cull: MeshCull,
    ) -> Result<(), RenderError> {
        let index = self.mesh_index(mesh)?;
        self.lod.tag_mesh(index).cull = Some(cull);
        self.remake_batches_of(mesh);
        Ok(())
    }

    /// [`WorldGpu::set_mesh_cull`] for a skinned mesh, which takes effect for the draws that use it at once.
    pub(crate) fn set_skinned_mesh_cull(
        &mut self,
        mesh: SkinnedMeshHandle,
        cull: MeshCull,
    ) -> Result<(), RenderError> {
        let index = self.skinned_mesh_index(mesh)?;
        self.lod.tag_skinned(index).cull = Some(cull);
        Ok(())
    }

    /// The placements that carry their own cull distance or fade length, by their matrix (RFC 0013 amendment 53): a
    /// static instance placed by exactly one of them takes its values. Call it before the batches are set.
    pub(crate) fn set_placement_culls(&mut self, placements: &[(Mat4, PlacementCull)]) {
        self.lod.overrides = placements
            .iter()
            .filter(|(m, c)| c.is_set() && m.is_finite())
            .map(|(m, c)| (super::matrix_key(m), *c))
            .collect();
        self.kept_list.make_again();
    }

    /// The level's vis boxes, and which box's group each placement (by its matrix) and each flare (by its position)
    /// is in: past a box's cull distance its group is not drawn (T04-145). Every placement is given, those in no group
    /// with `None`, so that two that stand alike and differ are both drawn. Call it before the batches are set.
    pub(crate) fn set_vis_boxes(
        &mut self,
        boxes: &[VisBox],
        placements: &[(Mat4, Option<usize>)],
        flares: &[(Vec3, Option<usize>)],
    ) {
        self.lod.vis_boxes = boxes.to_vec();
        self.lod.vis_placed.clear();
        self.lod.add_vis_placements(placements);
        self.lod.vis_flares = one_group(flares.iter().map(|(p, g)| {
            (
                p.to_array().map(f32::to_bits),
                g.filter(|&g| g < boxes.len()),
            )
        }));
        self.lod.vis_drawn.clear();
        // A batch holds the group of each of its placements.
        self.kept_list.make_again();
    }

    /// More placements and the vis box each is in, for what is made after the level was sent: items, props and doors
    /// (T04-145). Like [`Self::set_vis_boxes`]; a placement already given keeps its group, or loses it when it is now
    /// given another. Call it before the batches that hold them are set.
    pub(crate) fn add_vis_placements(&mut self, placements: &[(Mat4, Option<usize>)]) {
        if self.lod.add_vis_placements(placements) {
            // A batch holds the group of each of its placements.
            self.kept_list.make_again();
        }
    }

    /// The quality's `lod_bias` ([`ss2_render_api::model_lod::distance_factor`]), from the next frame on.
    pub(crate) fn set_lod_bias(&mut self, bias: f32) {
        if bias.is_finite() {
            // The range of the original's multiplier, 1/16 to 16: its own presets go down to a quarter.
            self.lod.bias = bias.clamp(-4.0, 4.0);
        }
    }

    pub(crate) fn lod_bias(&self) -> f32 {
        self.lod.bias
    }

    /// Which vis box's group the effect of each entity (by serial) is in.
    pub(crate) fn set_vis_effects(&mut self, effects: impl IntoIterator<Item = (u32, usize)>) {
        self.lod.vis_effects = effects.into_iter().collect();
    }

    /// The entities (by serial) whose effect a frame of `size` pixels from `camera` leaves out.
    pub(crate) fn hidden_vis_effects(&self, camera: &Camera, size: (u32, u32)) -> BTreeSet<u32> {
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        self.lod.hidden_effects(camera, aspect, self.view_distance)
    }

    /// [`LodState::vis_groups`] for a frame of `size` pixels.
    pub(crate) fn vis_groups(&self, camera: &Camera, size: (u32, u32), drawn: &mut Vec<bool>) {
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        self.lod
            .vis_groups(camera, aspect, self.view_distance, drawn);
    }

    /// Judge every placement that has a level of detail or a cull distance at this frame's eye: the runs each static
    /// batch draws, and the opacity of the placements that fade out, written into their instances (a faded placement
    /// carries `1 - opacity` in the free float of its lighting, which the fragment shader dithers away). Call it after
    /// [`LodState::begin_frame`].
    pub(super) fn update_levels(&mut self, queue: &wgpu::Queue) {
        if let Some(buffer) = &self.instances {
            for b in &mut self.batches {
                let Some(lod) = &mut b.lod else { continue };
                let (first, in_sky) = (b.instances.start, &b.in_sky);
                self.lod.update(lod, first, |instance, faded| {
                    // A model of the sky is whole, however near its place the eye is: it is seen from the sky's viewer.
                    if in_sky.contains(&instance) {
                        return;
                    }
                    let at = (u64::from(instance) * super::INSTANCE_FLOATS as u64
                        + super::FADE_SLOT as u64)
                        * 4;
                    queue.write_buffer(buffer, at, bytemuck::bytes_of(&faded));
                });
            }
        }
        self.lod.limit_fine_levels(
            self.skinned
                .iter()
                .map(|d| (d.mesh, d.transform.w_axis.truncate())),
        );
        let fine = self
            .lod
            .fine_models(self.skinned.iter().map(|d| (d.transform, d.fine)));
        let pool = self.pool.get_mut();
        for (d, fine) in self.skinned.iter_mut().zip(fine) {
            d.fine = fine;
            let opacity = self.lod.opacity_of_skinned(d.mesh, &d.transform, fine);
            d.opacity = opacity;
            let faded = fade_byte(opacity);
            if faded != d.faded {
                d.faded = faded;
                let at = (super::FADE_SLOT - 16) * 4;
                pool.write(&d.region, at, &[byte_to_fade(faded)]);
            }
        }
    }
}

/// The group of each key: none for a key that is given two different ones.
fn one_group<K: std::hash::Hash + Eq + Copy>(
    items: impl Iterator<Item = (K, Option<usize>)>,
) -> HashMap<K, usize> {
    let mut seen: HashMap<K, Option<usize>> = HashMap::new();
    for (key, group) in items {
        merge_group(&mut seen, key, group);
    }
    members_of(&seen)
}

/// Give `key` the group `group`: none for a key that is given two different ones. Whether that changed which keys are in
/// a group.
fn merge_group<K: std::hash::Hash + Eq>(
    seen: &mut HashMap<K, Option<usize>>,
    key: K,
    group: Option<usize>,
) -> bool {
    match seen.entry(key) {
        std::collections::hash_map::Entry::Vacant(e) => {
            e.insert(group);
            group.is_some()
        }
        std::collections::hash_map::Entry::Occupied(mut e) => {
            let changed = *e.get() != group && e.get().is_some();
            if *e.get() != group {
                e.insert(None);
            }
            changed
        }
    }
}

/// The keys of `seen` that are in a group.
fn members_of<K: std::hash::Hash + Eq + Copy>(
    seen: &HashMap<K, Option<usize>>,
) -> HashMap<K, usize> {
    seen.iter()
        .filter_map(|(k, g)| g.map(|g| (*k, g)))
        .collect()
}

/// How many animated models, the nearest to the eye, may show finer levels than the original's distances give (a bias
/// below 0). The rest of a crowd is judged at 0: with 200 characters and a bias of -2 the finer levels cost about
/// 1.4 ms of a frame (`docs/LOD.md`).
const FINE_MODELS: usize = 64;

/// How far past [`LodState::fine_reach`], as a share of it, a model that has the finer levels keeps them: without the
/// margin two models that change places around the reach would change their level every frame.
const FINE_MARGIN: f32 = 0.1;

/// The share of an instance that is faded away, 0 (whole) to 255 (gone), for an opacity.
fn fade_byte(opacity: f32) -> u8 {
    ((1.0 - opacity.clamp(0.0, 1.0)) * 255.0).round() as u8
}

/// What the shader reads for a [`fade_byte`].
pub(super) fn byte_to_fade(faded: u8) -> f32 {
    f32::from(faded) / 255.0
}

/// What a mesh brings: its model's level of detail and cull distance.
#[derive(Clone, Default)]
pub(super) struct MeshTag {
    lod: Option<MeshLod>,
    cull: Option<MeshCull>,
}

/// What the quality settings make of the distances a placement is judged by.
#[derive(Clone, Copy)]
struct Judged {
    /// The bias its level of detail is chosen with.
    level_bias: f32,
    /// What the bias makes of its cull distance ([`cull_factor`]).
    cull_factor: f32,
    /// The view distance option, which its cull distance is multiplied by.
    view_distance: f32,
}

/// The levels of detail and cull distances the world is drawn with.
pub(super) struct LodState {
    /// The quality bias ([`ss2_render_api::quality::QualitySettings::lod_bias`]): 2 to this multiplies every level
    /// distance, 2 to half of it every cull distance.
    pub(super) bias: f32,
    /// The static meshes that are a level of a model or have a cull distance, by mesh index.
    meshes: HashMap<u32, MeshTag>,
    /// The skinned meshes that are, by mesh index.
    skinned: HashMap<u32, MeshTag>,
    /// The placements with a cull distance of their own, by matrix.
    overrides: HashMap<[u32; 16], PlacementCull>,
    /// The level's vis boxes, the box of each placement (by matrix) and flare (by position) that is in a group, and
    /// which boxes' groups this frame draws.
    vis_boxes: Vec<VisBox>,
    vis_members: HashMap<[u32; 16], usize>,
    /// Every placement given with its group, `None` for one in none or in two; `vis_members` is the part of it that
    /// is in a group.
    vis_placed: HashMap<[u32; 16], Option<usize>>,
    vis_flares: HashMap<[u32; 3], usize>,
    vis_drawn: Vec<bool>,
    vis_effects: BTreeMap<u32, usize>,
    /// The eye, the view's zoom and the view-distance option of the frame being drawn.
    eye: Vec3,
    zoom: f32,
    view_distance: f32,
    /// The distance past which an animated model takes no bias below 0 ([`FINE_MODELS`]).
    fine_reach: f32,
}

impl Default for LodState {
    fn default() -> Self {
        Self {
            bias: 0.0,
            meshes: HashMap::new(),
            skinned: HashMap::new(),
            overrides: HashMap::new(),
            vis_boxes: Vec::new(),
            vis_members: HashMap::new(),
            vis_placed: HashMap::new(),
            vis_flares: HashMap::new(),
            vis_drawn: Vec::new(),
            vis_effects: BTreeMap::new(),
            eye: Vec3::ZERO,
            zoom: 1.0,
            view_distance: 1.0,
            fine_reach: f32::INFINITY,
        }
    }
}

impl BatchLod {
    /// Whether the batch's mesh is the finest level of its model, or its only one.
    pub(super) fn is_finest(&self) -> bool {
        self.tag.lod.as_ref().is_none_or(|l| l.level == 0)
    }
}

/// One instance of a batch: where it stands and what it says about itself.
struct Place {
    matrix: Mat4,
    inverse: Mat4,
    stretch: f32,
    own: PlacementCull,
    /// The vis box whose group it is in.
    group: Option<usize>,
}

/// What a batch needs to choose its instances: its mesh's tag and each instance's place, then what was chosen for the
/// frame.
pub(super) struct BatchLod {
    tag: MeshTag,
    places: Vec<Place>,
    /// The runs of the batch's instances (indices into the instance buffer) that are drawn this frame.
    runs: Vec<Range<u32>>,
    /// Each instance's opacity this frame.
    opacity: Vec<f32>,
    /// What each instance's instance buffer holds as its fade ([`fade_byte`]).
    written: Vec<u8>,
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
    /// The tag of static mesh `index`, made when it has none.
    pub(super) fn tag_mesh(&mut self, index: u32) -> &mut MeshTag {
        self.meshes.entry(index).or_default()
    }

    /// The tag of skinned mesh `index`, made when it has none.
    pub(super) fn tag_skinned(&mut self, index: u32) -> &mut MeshTag {
        self.skinned.entry(index).or_default()
    }

    /// Forget every tag (the world's meshes are gone).
    pub(super) fn clear(&mut self) {
        self.meshes.clear();
        self.skinned.clear();
        self.overrides.clear();
        self.vis_boxes.clear();
        self.vis_members.clear();
        self.vis_placed.clear();
        self.vis_flares.clear();
        self.vis_drawn.clear();
        self.vis_effects.clear();
    }

    /// Take the groups of `placements` into [`Self::vis_members`]; whether that changed which are in one.
    fn add_vis_placements(&mut self, placements: &[(Mat4, Option<usize>)]) -> bool {
        let boxes = self.vis_boxes.len();
        let mut changed = false;
        for (m, g) in placements {
            changed |= merge_group(
                &mut self.vis_placed,
                super::matrix_key(m),
                g.filter(|&g| g < boxes),
            );
        }
        if changed {
            self.vis_members = members_of(&self.vis_placed);
        }
        changed
    }

    /// Whether the group of `group` is drawn this frame; a placement in no group is.
    pub(crate) fn group_drawn(&self, group: Option<usize>) -> bool {
        group
            .and_then(|g| self.vis_drawn.get(g))
            .is_none_or(|&drawn| drawn)
    }

    /// Whether the flare at `position` is drawn this frame: its vis group is.
    pub(crate) fn flare_drawn(&self, position: Vec3) -> bool {
        self.group_drawn(
            self.vis_flares
                .get(&position.to_array().map(f32::to_bits))
                .copied(),
        )
    }

    /// Whether static mesh `index` is a level of detail after the first: what the lighting boxes leave out.
    pub(super) fn is_coarser(&self, index: u32) -> bool {
        self.meshes
            .get(&index)
            .and_then(|t| t.lod.as_ref())
            .is_some_and(|l| l.level > 0)
    }

    /// Take the frame's eye, zoom and view-distance option.
    pub(super) fn begin_frame(&mut self, camera: &Camera, aspect: f32, view_distance: f32) {
        self.eye = camera.position;
        self.zoom = zoom_of(camera, aspect);
        self.view_distance = view_distance;
        let mut drawn = std::mem::take(&mut self.vis_drawn);
        self.vis_groups(camera, aspect, view_distance, &mut drawn);
        self.vis_drawn = drawn;
    }

    /// Whether the group of each vis box is drawn as `camera` sees it, into `drawn`: for what is culled before the
    /// frame is begun.
    pub(crate) fn vis_groups(
        &self,
        camera: &Camera,
        aspect: f32,
        view_distance: f32,
        drawn: &mut Vec<bool>,
    ) {
        vis_groups_drawn(
            &self.vis_boxes,
            camera.position,
            zoom_of(camera, aspect) * cull_factor(self.bias).min(1.0),
            view_distance,
            drawn,
        );
    }

    /// The entities (by serial) whose effect is in a group that `camera` does not get to see.
    fn hidden_effects(&self, camera: &Camera, aspect: f32, view_distance: f32) -> BTreeSet<u32> {
        let mut drawn = Vec::new();
        self.vis_groups(camera, aspect, view_distance, &mut drawn);
        self.vis_effects
            .iter()
            .filter(|(_, group)| drawn.get(**group).is_some_and(|d| !d))
            .map(|(serial, _)| *serial)
            .collect()
    }

    /// Find [`Self::fine_reach`] for the frame: the distance of the [`FINE_MODELS`]th nearest model among the skinned
    /// draws (`(mesh, origin)`) that have levels of detail. The parts and levels of one model stand at one place, so
    /// equal distances count once.
    fn limit_fine_levels(&mut self, draws: impl Iterator<Item = (u32, Vec3)>) {
        self.fine_reach = f32::INFINITY;
        if self.bias >= 0.0 {
            return;
        }
        let mut distances: Vec<f32> = draws
            .filter(|(mesh, _)| self.skinned.get(mesh).is_some_and(|t| t.lod.is_some()))
            .map(|(_, at)| self.eye.distance(at))
            .collect();
        distances.sort_unstable_by(f32::total_cmp);
        distances.dedup();
        if let Some(&reach) = distances.get(FINE_MODELS - 1) {
            self.fine_reach = reach;
        }
    }

    /// Which of the skinned draws (`(transform, had it)`) take a bias below 0 this frame: those within
    /// [`Self::fine_reach`], and those that had it within [`FINE_MARGIN`] past it. The draws of one model stand at one
    /// place and are judged alike (one that had it is enough), so that exactly one of its levels is drawn.
    fn fine_models(&self, draws: impl Iterator<Item = (Mat4, bool)> + Clone) -> Vec<bool> {
        // No limit this frame: nothing to remember or to match.
        if self.fine_reach.is_infinite() {
            return draws.map(|_| true).collect();
        }
        let had: HashSet<[u32; 16]> = draws
            .clone()
            .filter(|(_, had)| *had)
            .map(|(m, _)| super::matrix_key(&m))
            .collect();
        draws
            .map(|(m, _)| {
                let distance = self.eye.distance(m.w_axis.truncate());
                distance <= self.fine_reach
                    || distance <= self.fine_reach * (1.0 + FINE_MARGIN)
                        && had.contains(&super::matrix_key(&m))
            })
            .collect()
    }

    /// How opaque a placement of a mesh with `tag` is drawn: 0 where the level of detail is another or the model is
    /// past its cull distance, 1 whole, between while it fades out. `quality` is what the quality settings make
    /// of the distances for it.
    fn opacity(
        &self,
        tag: &MeshTag,
        matrix: &Mat4,
        inverse: &Mat4,
        stretch: f32,
        own: PlacementCull,
        quality: Judged,
    ) -> f32 {
        let distance = match &tag.cull {
            Some(c) => box_distance(self.eye, matrix, inverse, &c.bounds),
            None => self.eye.distance(matrix.w_axis.truncate()),
        };
        if let Some(lod) = &tag.lod
            && !lod.is_drawn_at(lod_distance(
                distance,
                self.zoom,
                quality.level_bias,
                stretch,
            ))
        {
            return 0.0;
        }
        match &tag.cull {
            Some(c) => c.opacity(
                distance * self.zoom,
                stretch,
                own,
                quality.cull_factor,
                quality.view_distance,
            ),
            None => 1.0,
        }
    }

    /// What the quality settings make of the distances of scenery.
    fn judged(&self) -> Judged {
        Judged {
            level_bias: self.bias,
            cull_factor: cull_factor(self.bias),
            view_distance: self.view_distance,
        }
    }

    /// What they make of those of a skinned model, whose level of detail is chosen with `level_bias`: it is never cut nearer than
    /// the original's distance, whatever the quality level. What has a skeleton is mostly somebody who shoots or is shot at, and
    /// a player on Low has to see them where a player on High does (T04-184). The coarser levels of detail still make a far one
    /// cheap.
    fn judged_skinned(&self, level_bias: f32) -> Judged {
        let scenery = self.judged();
        Judged {
            level_bias,
            cull_factor: scenery.cull_factor.min(1.0),
            view_distance: scenery.view_distance.max(1.0),
        }
    }

    /// What `mesh` (a static mesh index) needs of a batch drawing it at `instances`; `None` for a mesh that is no level
    /// of a model and has no cull distance, which draws all of its instances.
    pub(super) fn batch_of(&self, mesh: u32, instances: &[Mat4]) -> Option<BatchLod> {
        let group = |m: &Mat4| self.vis_members.get(&super::matrix_key(m)).copied();
        let tag = match self.meshes.get(&mesh) {
            Some(tag) => tag.clone(),
            None if instances.iter().any(|m| group(m).is_some()) => MeshTag::default(),
            None => return None,
        };
        let places: Vec<Place> = instances.iter().map(|m| self.place_of(m)).collect();
        Some(BatchLod {
            tag,
            runs: Vec::new(),
            opacity: vec![1.0; places.len()],
            written: vec![0; places.len()],
            places,
        })
    }

    fn place_of(&self, matrix: &Mat4) -> Place {
        let key = super::matrix_key(matrix);
        Place {
            matrix: *matrix,
            inverse: matrix.inverse(),
            stretch: stretch_of(matrix),
            own: self.overrides.get(&key).copied().unwrap_or_default(),
            group: self.vis_members.get(&key).copied(),
        }
    }

    /// Instance `instance` of the batch stands at `matrix` from now on.
    pub(super) fn moved(&self, batch: Option<&mut BatchLod>, instance: usize, matrix: &Mat4) {
        if let Some(place) = batch.and_then(|b| b.places.get_mut(instance)) {
            *place = self.place_of(matrix);
        }
    }

    /// Judge a batch of a pass of its own (layered ground, water, glass), whose instances start at 0 (T04-195). It has no
    /// fade: it is drawn whole until it is gone.
    pub(super) fn update_pass(&self, batch: Option<&mut BatchLod>) {
        if let Some(batch) = batch {
            self.update(batch, 0, |_, _| {});
        }
    }

    /// Judge the batch (its instances start at `first` in the instance buffer) at this frame's eye: its runs and
    /// opacities; `write` is told each instance whose faded share changed, with the share (0 whole, 1 gone).
    pub(super) fn update(&self, batch: &mut BatchLod, first: u32, mut write: impl FnMut(u32, f32)) {
        batch.runs.clear();
        let mut start = None;
        for (k, place) in batch.places.iter().enumerate() {
            let at = first + k as u32;
            let opacity = if self.group_drawn(place.group) {
                self.opacity(
                    &batch.tag,
                    &place.matrix,
                    &place.inverse,
                    place.stretch,
                    place.own,
                    self.judged(),
                )
            } else {
                0.0
            };
            batch.opacity[k] = opacity;
            let shown = opacity > 0.0;
            match (shown, start) {
                (true, None) => start = Some(at),
                (false, Some(s)) => {
                    batch.runs.push(s..at);
                    start = None;
                }
                _ => {}
            }
            if shown {
                let faded = fade_byte(opacity);
                if faded != batch.written[k] {
                    batch.written[k] = faded;
                    write(at, byte_to_fade(faded));
                }
            }
        }
        if let Some(s) = start {
            batch.runs.push(s..first + batch.places.len() as u32);
        }
    }

    /// Whether instance `instance` (an index of the instance buffer) of a batch that starts at `first` is drawn this
    /// frame.
    pub(super) fn shows(&self, batch: &BatchLod, first: u32, instance: u32) -> bool {
        batch
            .opacity
            .get((instance - first) as usize)
            .is_none_or(|&o| o > 0.0)
    }

    /// How opaque the skinned draw of skinned mesh `mesh` placed by `transform` is drawn at this eye (1 for a mesh
    /// with neither a level of detail nor a cull distance). `fine` is what [`Self::fine_models`] says of the draw.
    pub(super) fn opacity_of_skinned(&self, mesh: u32, transform: &Mat4, fine: bool) -> f32 {
        let group = self.vis_members.get(&super::matrix_key(transform));
        if !self.group_drawn(group.copied()) {
            return 0.0;
        }
        // Past the nearest models, no finer than the original's distances; the cull distance keeps the bias.
        let level_bias = if fine { self.bias } else { self.bias.max(0.0) };
        match self.skinned.get(&mesh) {
            Some(tag) => self.opacity(
                tag,
                transform,
                &transform.inverse(),
                stretch_of(transform),
                PlacementCull::default(),
                self.judged_skinned(level_bias),
            ),
            None => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::Aabb;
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

    fn level(s: &mut LodState, mesh: u32, level: u8) {
        s.tag_mesh(mesh).lod = Some(MeshLod::new(lods(), level).unwrap());
    }

    /// The runs a batch of mesh `mesh` at `places` draws, its instances starting at `first`.
    fn runs(s: &LodState, mesh: u32, places: &[Mat4], first: u32) -> Vec<Range<u32>> {
        let mut b = s.batch_of(mesh, places).unwrap();
        s.update(&mut b, first, |_, _| {});
        b.runs
    }

    fn model(cull: f32) -> MeshCull {
        MeshCull {
            cull,
            fade_length: 10.0,
            object_cull: 1000.0,
            bounds: Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)),
        }
    }

    #[test]
    fn a_batch_draws_the_runs_of_instances_at_its_level() {
        let mut s = state_at(Vec3::ZERO);
        level(&mut s, 0, 0);
        level(&mut s, 1, 1);
        // Distances 5, 15, 20, 5, 40, 12.
        let places: Vec<Mat4> = [5.0, 15.0, 20.0, 5.0, 40.0, 12.0].map(at).to_vec();
        assert!(
            s.batch_of(7, &places).is_none(),
            "an untagged mesh draws everything"
        );
        assert_eq!(runs(&s, 0, &places, 100), vec![100..101, 103..104]);
        assert_eq!(runs(&s, 1, &places, 100), vec![101..103, 104..106]);
        let mut mid = s.batch_of(1, &places).unwrap();
        s.update(&mut mid, 100, |_, _| {});
        assert!(s.shows(&mid, 100, 105) && s.shows(&mid, 100, 104) && !s.shows(&mid, 100, 103));
    }

    #[test]
    fn every_instance_is_drawn_by_exactly_one_level() {
        let mut s = state_at(Vec3::new(1.0, 2.0, 3.0));
        let places: Vec<Mat4> = (0..500).map(|i| at(i as f32 * 0.37 - 20.0)).collect();
        let levels = DistanceLods::new(vec![10.0, 30.0, 70.0]).unwrap();
        for l in 0..3 {
            s.tag_mesh(l).lod = Some(MeshLod::new(levels.clone(), l as u8).unwrap());
        }
        let mut count = vec![0u32; 500];
        for l in 0..3 {
            for r in runs(&s, l, &places, 0) {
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
        level(&mut s, 0, 0);
        let near = |s: &LodState, m: Mat4| !runs(s, 0, &[m], 0).is_empty();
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
    fn only_the_nearest_models_of_a_crowd_show_finer_levels() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_skinned(0).lod = Some(MeshLod::new(lods(), 0).unwrap());
        s.bias = -2.0;
        let shown = |s: &LodState, x: f32| drawn(s, 0, at(x)) > 0.0;
        // Two parts each, 0.35 apart: the 64th model stands at 22.05.
        let crowd = |n: u32| (0..n).flat_map(|i| [(0, Vec3::X * (i as f32 * 0.35)); 2]);
        s.limit_fine_levels(crowd(FINE_MODELS as u32 - 1));
        assert!(shown(&s, 25.0), "a bias of -2 keeps level 0 up to 40");
        s.limit_fine_levels(crowd(100));
        assert!(shown(&s, 9.0));
        assert!(shown(&s, 22.0));
        assert!(!shown(&s, 25.0), "past the 64th model it ends at 10 again");
        s.bias = 0.0;
        s.limit_fine_levels(crowd(100));
        assert!(!shown(&s, 25.0));
    }

    /// The opacity of a draw that has no earlier frame.
    fn drawn(s: &LodState, mesh: u32, transform: Mat4) -> f32 {
        let fine = s.fine_models([(transform, false)].into_iter())[0];
        s.opacity_of_skinned(mesh, &transform, fine)
    }

    #[test]
    fn a_model_at_the_limit_of_the_finer_levels_does_not_change_level_every_frame() {
        let mut s = state_at(Vec3::ZERO);
        s.bias = -2.0;
        // The two levels of one model: the finest ends at 10, at 40 with the bias.
        s.tag_skinned(0).lod = Some(MeshLod::new(lods(), 0).unwrap());
        s.tag_skinned(1).lod = Some(MeshLod::new(lods(), 1).unwrap());
        let mut had = [false, false];
        let mut frame = |s: &mut LodState, x: f32, reach: f32| {
            s.fine_reach = reach;
            let fine = s.fine_models([(at(x), had[0]), (at(x), had[1])].into_iter());
            had = [fine[0], fine[1]];
            [0, 1].map(|mesh| s.opacity_of_skinned(mesh, &at(x), fine[mesh as usize]) > 0.0)
        };
        assert_eq!(frame(&mut s, 20.0, 20.1), [true, false]);
        // Another model takes its rank, and gives it back.
        for reach in [19.9, 20.1, 19.9, 19.9] {
            assert_eq!(frame(&mut s, 20.0, reach), [true, false]);
        }
        // Well past the margin it takes the original's distances, and inside the margin it stays with them.
        assert_eq!(frame(&mut s, 25.0, 20.0), [false, true]);
        assert_eq!(frame(&mut s, 21.0, 20.0), [false, true]);
        assert_eq!(frame(&mut s, 19.0, 20.0), [true, false]);
        // A part that is new to the list is judged with the rest of its model.
        s.fine_reach = 20.0;
        assert_eq!(
            s.fine_models([(at(21.0), true), (at(21.0), false), (at(21.5), false)].into_iter()),
            [true, true, false]
        );
    }

    #[test]
    fn a_zoomed_view_judges_models_nearer() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_skinned(3).lod = Some(MeshLod::new(lods(), 0).unwrap());
        let shown = |s: &LodState, mesh: u32, x: f32| drawn(s, mesh, at(x)) > 0.0;
        assert!(!shown(&s, 3, 12.0));
        s.zoom = 0.5;
        assert!(shown(&s, 3, 12.0));
        assert!(shown(&s, 9, 500.0), "an untagged mesh is always shown");
        assert!(!s.is_coarser(3));
        s.tag_mesh(4).lod = Some(MeshLod::new(lods(), 1).unwrap());
        assert!(s.is_coarser(4));
    }

    #[test]
    fn a_mesh_with_a_cull_distance_is_gone_past_it_and_fades_before_it() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_mesh(0).cull = Some(model(150.0));
        // The box is 1 m each way, so the distance to it is the one to the origin less 1 m.
        let places: Vec<Mat4> = [100.0, 146.0, 150.0, 152.0, 400.0].map(at).to_vec();
        let mut b = s.batch_of(0, &places).unwrap();
        let mut writes = Vec::new();
        s.update(&mut b, 10, |i, f| writes.push((i, f)));
        assert_eq!(b.runs, vec![10..13]);
        assert_eq!(b.opacity[0], 1.0);
        assert!((b.opacity[1] - 0.5).abs() < 1e-5, "{}", b.opacity[1]);
        assert!(b.opacity[2] > 0.0 && b.opacity[2] < 0.15);
        assert_eq!(&b.opacity[3..], &[0.0, 0.0]);
        // Only the fading ones are written, once.
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].0, 11);
        assert!((writes[0].1 - 0.5).abs() < 0.01);
        writes.clear();
        s.update(&mut b, 10, |i, f| writes.push((i, f)));
        assert!(writes.is_empty(), "nothing changed, nothing is written");
        // Coming back whole writes a clean slate.
        s.eye = Vec3::new(100.0, 0.0, 0.0);
        s.update(&mut b, 10, |i, f| writes.push((i, f)));
        assert!(writes.iter().all(|&(_, f)| f < 0.5));
        assert_eq!(b.runs, vec![10..14]);
    }

    #[test]
    fn a_placement_with_its_own_cull_distance_takes_it() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_mesh(0).cull = Some(model(150.0));
        let tree = at(60.0);
        s.overrides.insert(
            crate::world::matrix_key(&tree),
            PlacementCull {
                cull: Some(40.0),
                fade_length: Some(0.0),
            },
        );
        assert!(runs(&s, 0, &[tree], 0).is_empty());
        assert_eq!(runs(&s, 0, &[at(60.0 + 1e-3)], 0), vec![0..1]);
    }

    #[test]
    fn the_bias_and_the_view_option_move_the_cull_distance() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_mesh(0).cull = Some(model(100.0));
        let drawn = |s: &LodState, x: f32| !runs(s, 0, &[at(x)], 0).is_empty();
        assert!(drawn(&s, 98.0) && !drawn(&s, 102.0));
        // A bias of 2 (the Low preset, `ren_fLODBias` 4) halves it; Ultra's -0.5 keeps it 19 % farther.
        s.bias = 2.0;
        assert!(drawn(&s, 49.0) && !drawn(&s, 52.0));
        s.bias = -0.5;
        assert!(drawn(&s, 117.0) && !drawn(&s, 121.0));
        s.bias = 0.0;
        s.view_distance = 2.0;
        assert!(drawn(&s, 198.0) && !drawn(&s, 202.0));
        // A zoomed view judges models nearer: farther away.
        s.view_distance = 1.0;
        s.zoom = 0.5;
        assert!(drawn(&s, 198.0));
    }

    /// T04-184: a lower quality level never hides an enemy sooner than High does; Ultra's finer bias still keeps it longer.
    #[test]
    fn a_skinned_model_is_seen_as_far_on_the_lower_quality_levels_as_on_high() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_skinned(0).cull = Some(model(150.0));
        s.tag_mesh(0).cull = Some(model(150.0));
        // High, Medium and Low as the presets are, and the worst a player can choose.
        for (bias, view) in [(0.0, 1.0), (1.0, 0.8), (2.0, 0.6), (3.0, 0.25)] {
            s.bias = bias;
            s.view_distance = view;
            // The box reaches 1 m nearer than its middle; the last 10 m fade.
            assert_eq!(drawn(&s, 0, at(140.0)), 1.0, "{bias} {view}");
            let fading = drawn(&s, 0, at(146.0));
            assert!((fading - 0.5).abs() < 1e-3, "{bias} {view}: {fading}");
            assert_eq!(drawn(&s, 0, at(152.0)), 0.0, "{bias} {view}");
        }
        // A prop of that size on the same level is still cut sooner: that is the saving.
        assert!(runs(&s, 0, &[at(100.0)], 0).is_empty());
        // One without a cull distance of its own is never hidden for its distance.
        assert_eq!(drawn(&s, 1, at(5000.0)), 1.0);
        // The settings that see farther still do.
        s.bias = -0.5;
        s.view_distance = 1.0;
        assert!(drawn(&s, 0, at(170.0)) > 0.0);
        s.bias = 0.0;
        s.view_distance = 2.0;
        assert_eq!(drawn(&s, 0, at(280.0)), 1.0);
        s.view_distance = f32::NAN;
        assert_eq!(drawn(&s, 0, at(140.0)), 1.0);
    }

    #[test]
    fn a_big_building_is_not_cut_nearer_on_the_lower_quality_levels_a_small_prop_is() {
        let mut building = model(300.0);
        building.bounds = Aabb::new(Vec3::new(-15.0, 0.0, -15.0), Vec3::new(15.0, 30.0, 15.0));
        let mut s = state_at(Vec3::new(0.0, 0.0, 0.0));
        s.tag_mesh(0).cull = Some(building);
        s.tag_mesh(1).cull = Some(model(300.0));
        let drawn = |s: &LodState, mesh: u32, x: f32| !runs(s, mesh, &[at(x)], 0).is_empty();
        // Medium and Low as the presets are: the building keeps its 300 m, the prop goes at 300 m * option / bias.
        for (bias, view, prop_gone) in [(0.0, 1.0, 300.0), (1.0, 0.8, 175.0), (2.0, 0.6, 90.0)] {
            s.bias = bias;
            s.view_distance = view;
            // `at` is the middle of the box; the building's box reaches 15 m nearer.
            assert!(drawn(&s, 0, 300.0 + 15.0 - 20.0), "{bias} {view}");
            assert!(!drawn(&s, 0, 300.0 + 15.0 + 1.0), "{bias} {view}");
            assert!(drawn(&s, 1, prop_gone - 30.0), "{bias} {view}");
            assert!(!drawn(&s, 1, prop_gone + 30.0), "{bias} {view}");
        }
    }

    #[test]
    fn a_placement_past_its_vis_box_is_not_drawn_even_on_a_mesh_without_a_tag() {
        let boxed = VisBox {
            rotation: ss2_core::math::Quat::IDENTITY,
            center: Vec3::ZERO,
            half: Vec3::splat(1.0),
            cull: Some(50.0),
            parent: None,
        };
        let mut s = LodState {
            vis_boxes: vec![boxed],
            ..LodState::default()
        };
        // The member stands far from the box, the other two in no group; one of those shares a matrix with a member.
        let (member, free, twice) = (at(300.0), at(1.0), at(2.0));
        s.vis_members = one_group(
            [
                (member, Some(0)),
                (free, None),
                (twice, Some(0)),
                (twice, None),
            ]
            .into_iter()
            .map(|(m, g)| (crate::world::matrix_key(&m), g)),
        );
        let places = [member, free, twice];
        let mut b = s.batch_of(7, &places).unwrap();
        let seen = |s: &mut LodState, b: &mut BatchLod, x: f32| {
            let camera = Camera {
                position: Vec3::new(x, 0.0, 0.0),
                ..Camera::default()
            };
            s.begin_frame(&camera, 1.0, 1.0);
            s.update(b, 0, |_, _| {});
            b.runs.clone()
        };
        assert_eq!(seen(&mut s, &mut b, 0.0), vec![0..3]);
        assert_eq!(drawn(&s, 7, member), 1.0);
        // Beside the member, but 299 m from its box.
        assert_eq!(seen(&mut s, &mut b, 300.0), vec![1..3]);
        assert_eq!(drawn(&s, 7, member), 0.0);
        assert_eq!(drawn(&s, 7, free), 1.0);
        assert!(s.batch_of(7, &[free]).is_none());
    }

    #[test]
    fn placements_added_later_are_judged_by_their_boxes_and_can_lose_them() {
        let boxed = |at: f32| VisBox {
            rotation: ss2_core::math::Quat::IDENTITY,
            center: Vec3::new(at, 0.0, 0.0),
            half: Vec3::splat(1.0),
            cull: Some(50.0),
            parent: None,
        };
        let mut s = LodState {
            vis_boxes: vec![boxed(0.0), boxed(330.0)],
            ..LodState::default()
        };
        let (prop, door, free, twice) = (at(2.0), at(3.0), at(4.0), at(5.0));
        // Nothing is in a group before they are given.
        assert!(s.batch_of(7, &[prop, door, free, twice]).is_none());
        assert!(s.add_vis_placements(&[
            (prop, Some(0)),
            (door, Some(1)),
            (free, None),
            (twice, Some(0)),
        ]));
        // Again, the same: nothing changes (the caller does this at every rebuild).
        assert!(!s.add_vis_placements(&[(prop, Some(0)), (free, None)]));
        // A box that is not there is no group.
        assert!(!s.add_vis_placements(&[(at(9.0), Some(7))]));
        let camera = Camera {
            position: Vec3::new(300.0, 0.0, 0.0),
            ..Camera::default()
        };
        s.begin_frame(&camera, 1.0, 1.0);
        assert_eq!(drawn(&s, 7, prop), 0.0, "box 0 is 299 m away, past its 50");
        assert_eq!(drawn(&s, 7, door), 1.0, "box 1 is 29 m away");
        assert_eq!(drawn(&s, 7, free), 1.0);
        // Given another group, a placement is drawn wherever the eye is.
        assert!(s.add_vis_placements(&[(twice, Some(1))]));
        s.begin_frame(&camera, 1.0, 1.0);
        assert_eq!(drawn(&s, 7, twice), 1.0);
        assert_eq!(drawn(&s, 7, prop), 0.0);
    }

    #[test]
    fn an_effect_of_a_group_past_its_distance_is_left_out() {
        let s = LodState {
            vis_boxes: vec![VisBox {
                rotation: ss2_core::math::Quat::IDENTITY,
                center: Vec3::ZERO,
                half: Vec3::splat(1.0),
                cull: Some(50.0),
                parent: None,
            }],
            // The second names a box that is not there.
            vis_effects: BTreeMap::from([(7, 0), (8, 3)]),
            ..LodState::default()
        };
        let from = |x: f32| {
            let camera = Camera {
                position: Vec3::new(x, 0.0, 0.0),
                ..Camera::default()
            };
            s.hidden_effects(&camera, 1.0, 1.0)
        };
        assert!(from(10.0).is_empty());
        assert_eq!(from(300.0), BTreeSet::from([7]));
    }

    #[test]
    fn a_flare_of_a_group_past_its_distance_is_not_drawn() {
        let mut s = LodState {
            vis_boxes: vec![VisBox {
                rotation: ss2_core::math::Quat::IDENTITY,
                center: Vec3::ZERO,
                half: Vec3::splat(1.0),
                cull: Some(50.0),
                parent: None,
            }],
            ..LodState::default()
        };
        let (lamp, other) = (Vec3::new(3.0, 1.0, 0.0), Vec3::new(4.0, 1.0, 0.0));
        s.vis_flares = one_group([(lamp.to_array().map(f32::to_bits), Some(0))].into_iter());
        for (x, seen) in [(0.0, true), (300.0, false)] {
            let camera = Camera {
                position: Vec3::new(x, 0.0, 0.0),
                ..Camera::default()
            };
            s.begin_frame(&camera, 1.0, 1.0);
            assert_eq!((s.flare_drawn(lamp), s.flare_drawn(other)), (seen, true));
        }
    }

    #[test]
    fn a_skinned_draw_fades_with_its_distance() {
        let mut s = state_at(Vec3::ZERO);
        s.tag_skinned(3).cull = Some(model(150.0));
        assert_eq!(drawn(&s, 3, at(50.0)), 1.0);
        let faded = drawn(&s, 3, at(146.0));
        assert!((faded - 0.5).abs() < 1e-5, "{faded}");
        assert_eq!(drawn(&s, 3, at(300.0)), 0.0);
        assert_eq!(drawn(&s, 9, at(300.0)), 1.0);
    }

    #[test]
    fn the_level_and_the_cull_are_judged_from_the_same_box_distance() {
        // A long wall: its origin is far, its box is near. The finest level is drawn while the eye is within its
        // switch distance of the box.
        let mut s = state_at(Vec3::ZERO);
        level(&mut s, 0, 0);
        s.tag_mesh(0).cull = Some(MeshCull {
            bounds: Aabb::new(Vec3::new(-50.0, -1.0, -1.0), Vec3::new(50.0, 1.0, 1.0)),
            ..model(500.0)
        });
        assert_eq!(runs(&s, 0, &[at(55.0)], 0), vec![0..1]);
        assert!(runs(&s, 0, &[at(70.0)], 0).is_empty());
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
