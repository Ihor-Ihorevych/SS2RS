//! The scenery that breaks (T09-163, RFC 0013 amendment 21): a placement of
//! [`LevelScene::breakables`] is drawn as the model of the phase the game says it is at.
//!
//! A baked static placement and each later phase's model are instances of the level's own batches,
//! tagged with their breakable and phase; the batches are sent with only the instances of the
//! current phases. An animated placement keeps its place in the skinned pool and is shrunk to
//! nothing once broken. A phase that shakes or sways is drawn by `crate::scenery_sway` while it does.

use std::collections::BTreeSet;

use ss2_core::math::{Mat4, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_render::{LayeredBatch, RefractionBatch, Renderer, WaterBatch, WorldBatch};
use ss2_world::scene::{LevelScene, PlacementRef};

use crate::level_session::WorldUpload;
use crate::scenery_sway::Sway;

/// Which breakable an instance belongs to and which of its phases it is; `None` for the rest of
/// the level.
pub(crate) type Tag = Option<(usize, usize)>;

/// A batch the instances of which come and go.
pub(crate) trait Instanced {
    fn instances(&mut self) -> &mut Vec<Mat4>;
}

impl Instanced for WorldBatch {
    fn instances(&mut self) -> &mut Vec<Mat4> {
        &mut self.instances
    }
}

impl Instanced for LayeredBatch {
    fn instances(&mut self) -> &mut Vec<Mat4> {
        &mut self.instances
    }
}

impl Instanced for WaterBatch {
    fn instances(&mut self) -> &mut Vec<Mat4> {
        &mut self.instances
    }
}

impl Instanced for RefractionBatch {
    fn instances(&mut self) -> &mut Vec<Mat4> {
        &mut self.instances
    }
}

/// A list of batches and, for those that hold breakables, every instance they could show.
#[derive(Default)]
struct Switched(Vec<(usize, Vec<(Mat4, Tag)>)>);

impl Switched {
    /// `tags[i]` are those of the instances of `batches[i]`.
    fn new<B: Instanced>(batches: &mut [B], tags: &[Vec<Tag>]) -> Self {
        let switched = batches
            .iter_mut()
            .zip(tags)
            .enumerate()
            .filter(|(_, (_, tags))| tags.iter().any(Option::is_some))
            .map(|(i, (b, tags))| {
                let all = b.instances().iter().copied().zip(tags.iter().copied());
                (i, all.collect())
            })
            .collect();
        Self(switched)
    }

    /// Leave in `batches` what is there while breakable `b` is at phase `phases[b]`. The first batch that this changes.
    fn show<B: Instanced>(&self, batches: &mut [B], phases: &[usize]) -> Option<usize> {
        let mut first = None;
        for (i, all) in &self.0 {
            if let Some(batch) = batches.get_mut(*i) {
                let now = shown(all, phases);
                if *batch.instances() != now {
                    *batch.instances() = now;
                    first = first.or(Some(*i));
                }
            }
        }
        first
    }
}

/// The instances of `all` there are at `phases`.
fn shown(all: &[(Mat4, Tag)], phases: &[usize]) -> Vec<Mat4> {
    all.iter()
        .filter(|(_, tag)| tag.is_none_or(|(b, phase)| phases.get(b) == Some(&phase)))
        .map(|(m, _)| *m)
        .collect()
}

/// An animated breakable placement's draws in the skinned pool.
struct Animated {
    breakable: usize,
    instance: usize,
    first: usize,
    count: usize,
    transform: Mat4,
}

/// What [`crate::level_session::upload`] keeps to show scenery breaking.
#[derive(Default)]
pub(crate) struct SceneryDraws {
    revision: u64,
    phases: Vec<usize>,
    world: Switched,
    layered: Switched,
    layered_batches: Vec<LayeredBatch>,
    water: Switched,
    water_batches: Vec<WaterBatch>,
    /// The glass that breaks (T04-078).
    refraction: Switched,
    refraction_batches: Vec<RefractionBatch>,
    animated: Vec<Animated>,
    /// The animated placements of the scene that are broken.
    pub(crate) hidden: BTreeSet<usize>,
    /// The broken ones that move (T09-906).
    pub(crate) sway: Sway,
}

/// The phase of a breakable that has no still instance: none is tagged with it.
pub(crate) const NOT_STILL: usize = usize::MAX;

impl SceneryDraws {
    /// The phase of every breakable that the still batches show.
    pub(crate) fn still(&self) -> Vec<usize> {
        let phases = self.phases.iter().enumerate();
        phases
            .map(
                |(i, &phase)| {
                    if self.sway.moves(i) { NOT_STILL } else { phase }
                },
            )
            .collect()
    }

    /// What of the level that breaks is shown, in words.
    #[cfg(test)]
    pub(crate) fn fingerprint(&self, out: &mut dyn std::fmt::Write) -> std::fmt::Result {
        write!(out, "{:?}", (self.revision, &self.phases, &self.hidden))?;
        write!(out, "{:?}", self.layered_batches)?;
        write!(out, "{:?}", self.water_batches)?;
        write!(out, "{:?}", self.refraction_batches)
    }

    /// Take the batches of a level just built (all instances of every phase, tagged) and leave in
    /// them what the unbroken level shows.
    pub(crate) fn new(
        scene: &LevelScene,
        world: (&mut [WorldBatch], &[Vec<Tag>]),
        layered: (&mut [LayeredBatch], &[Vec<Tag>]),
        water: (&mut [WaterBatch], &[Vec<Tag>]),
        refraction: (&mut [RefractionBatch], &[Vec<Tag>]),
    ) -> Self {
        let mut out = Self {
            phases: vec![0; scene.breakables.len()],
            world: Switched::new(world.0, world.1),
            layered: Switched::new(layered.0, layered.1),
            water: Switched::new(water.0, water.1),
            refraction: Switched::new(refraction.0, refraction.1),
            ..Self::default()
        };
        out.world.show(world.0, &out.phases);
        out.layered.show(layered.0, &out.phases);
        out.water.show(water.0, &out.phases);
        out.refraction.show(refraction.0, &out.phases);
        if !out.layered.0.is_empty() {
            out.layered_batches = layered.0.to_vec();
        }
        if !out.water.0.is_empty() {
            out.water_batches = water.0.to_vec();
        }
        if !out.refraction.0.is_empty() {
            out.refraction_batches = refraction.0.to_vec();
        }
        // The skinned pool holds one draw per part of each animated placement, in order.
        let mut first = 0;
        let counts: Vec<(usize, usize)> = scene
            .skinned_instances
            .iter()
            .map(|inst| {
                let model = scene.skinned_models.get(inst.model as usize);
                let count = model.map_or(0, |m| m.parts.len());
                first += count;
                (first - count, count)
            })
            .collect();
        for (breakable, b) in scene.breakables.iter().enumerate() {
            let PlacementRef::Animated(instance) = b.placement else {
                continue;
            };
            if let (Some(&(first, count)), Some(inst)) =
                (counts.get(instance), scene.skinned_instances.get(instance))
            {
                out.animated.push(Animated {
                    breakable,
                    instance,
                    first,
                    count,
                    transform: inst.transform.matrix(),
                });
            }
        }
        out
    }
}

/// Show the scenery whole, as [`crate::level_session::upload`] left it: for another game in the same level (T02-049).
///
/// # Errors
/// The renderer refused the batches.
pub(crate) fn mend(renderer: &mut Renderer, upload: &mut WorldUpload) -> Result<(), String> {
    let scenery = &mut upload.scenery;
    scenery.revision = 0;
    scenery.phases.fill(0);
    scenery.hidden.clear();
    scenery.sway.begin_again();
    for a in &scenery.animated {
        for d in upload.base_skinned.iter_mut().skip(a.first).take(a.count) {
            d.transform = a.transform;
        }
    }
    scenery
        .world
        .show(&mut upload.static_batches, &scenery.phases);
    send_layers(renderer, upload, true)
}

/// Send the breakables' batches of the passes of their own, those the level has, as the current phases say; with `all`
/// those too that this does not change.
fn send_layers(renderer: &mut Renderer, upload: &mut WorldUpload, all: bool) -> Result<(), String> {
    let scenery = &mut upload.scenery;
    let phases = scenery.still();
    let layered = scenery.layered.show(&mut scenery.layered_batches, &phases);
    if !scenery.layered.0.is_empty() && (all || layered.is_some()) {
        renderer
            .set_layered(scenery.layered_batches.clone())
            .map_err(|e| e.to_string())?;
        // The ground a mover carries stands where it was baked again (T04-154).
        upload.movers.resent();
    }
    let water = scenery.water.show(&mut scenery.water_batches, &phases);
    if !scenery.water.0.is_empty() && (all || water.is_some()) {
        renderer
            .set_water(scenery.water_batches.clone())
            .map_err(|e| e.to_string())?;
        // The water a mover carries stands where it was baked again.
        upload.movers.resent();
    }
    let glass = scenery
        .refraction
        .show(&mut scenery.refraction_batches, &phases);
    if !scenery.refraction.0.is_empty() && (all || glass.is_some()) {
        renderer
            .set_refraction(scenery.refraction_batches.clone())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Show the scenery as broken as `world` says. Nothing is done while nothing has changed. The world's own batches are
/// sent by [`crate::level_session::pose_attachments`], once in the frame and from the first that changed (T03-109: they
/// were sent here, all of them, and by it again).
///
/// What moves of it is chosen for a player at `eye` at `time` seconds of the animation clock (T09-906). It is in the pool
/// of animated meshes only when that is gathered again ([`Sway::is_stale`]), so call this before.
///
/// # Errors
/// The renderer refused the batches or a transform.
pub(crate) fn show(
    renderer: &mut Renderer,
    scene: &LevelScene,
    upload: &mut WorldUpload,
    world: &GameplayWorld,
    eye: Vec3,
    time: f32,
) -> Result<(), String> {
    let scenery = &mut upload.scenery;
    let broken = (world.scenery_revision() != scenery.revision).then(|| {
        scenery.revision = world.scenery_revision();
        let mut phases = vec![0; scenery.phases.len()];
        for (breakable, phase) in world.broken_scenery() {
            if let Some(p) = phases.get_mut(breakable) {
                *p = phase;
            }
        }
        phases
    });
    show_phases(renderer, scene, upload, broken, eye, time)
}

/// [`show`] with the breakables at `phases`; `None`: at those of the last call.
pub(crate) fn show_phases(
    renderer: &mut Renderer,
    scene: &LevelScene,
    upload: &mut WorldUpload,
    phases: Option<Vec<usize>>,
    eye: Vec3,
    time: f32,
) -> Result<(), String> {
    let scenery = &mut upload.scenery;
    let broken = phases.is_some();
    if let Some(phases) = phases {
        scenery.phases = phases;
    }
    let moves = (scenery.sway).choose(scene, &scenery.phases, broken, eye, time);
    if broken || moves {
        switch(renderer, upload)?;
    }
    Ok(())
}

/// Show every breakable at the phase that `upload.scenery.phases` has for it.
fn switch(renderer: &mut Renderer, upload: &mut WorldUpload) -> Result<(), String> {
    let scenery = &mut upload.scenery;
    scenery.hidden.clear();
    for a in &scenery.animated {
        let broken = scenery.phases.get(a.breakable).is_some_and(|&p| p > 0);
        let matrix = if broken {
            scenery.hidden.insert(a.instance);
            Mat4::from_scale(Vec3::ZERO)
        } else {
            a.transform
        };
        for draw in a.first..a.first + a.count {
            // The pool is sent again from `base_skinned` when the level is begun again.
            if let Some(d) = upload.base_skinned.get_mut(draw) {
                d.transform = matrix;
            }
            if draw < renderer.skinned_count() {
                renderer
                    .set_skinned_transform(draw, matrix)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let still = scenery.still();
    let first = scenery.world.show(&mut upload.static_batches, &still);
    if let Some(first) = first {
        upload.changed_from(first);
    }
    send_layers(renderer, upload, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_phase_of_a_breakable_is_shown() {
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let all = [
            (at(0.0), None),
            (at(1.0), Some((0, 0))),
            (at(2.0), Some((0, 1))),
            (at(3.0), Some((1, 0))),
        ];
        assert_eq!(shown(&all, &[0, 0]), [at(0.0), at(1.0), at(3.0)]);
        assert_eq!(shown(&all, &[1, 0]), [at(0.0), at(2.0), at(3.0)]);
        // Past its last phase nothing of it is left.
        assert_eq!(shown(&all, &[2, 1]), [at(0.0)]);
    }

    /// T03-109: a break sent the level's whole list, and [`crate::level_session::pose_attachments`] sent it again in the
    /// same frame, with the items'.
    #[test]
    fn what_breaks_is_sent_once_and_from_the_first_batch_that_changes() {
        use ss2_render::Renderer;
        use ss2_world::scene::Breakable;

        let _gpu = crate::test_frames::gpu_guard();
        let Ok(mut renderer) = Renderer::new_offscreen((160, 90)) else {
            return;
        };
        let mut room = LevelScene::test_room();
        room.breakables = vec![Breakable {
            placement: PlacementRef::Static(3),
            phases: Vec::new(),
            moving: Vec::new(),
        }];
        let mut upload = crate::level_session::upload(&mut renderer, &room).unwrap();
        let camera = crate::level_session::start_camera(&room);
        let pose = |renderer: &mut Renderer, upload: &mut WorldUpload| {
            let items = std::sync::Arc::default();
            crate::level_session::pose_attachments(renderer, &room, upload, &items, vec![], 0.0)
                .unwrap();
            let sky = crate::level_session::SKY;
            let picture = renderer.render_world_to_image(&camera, None, sky);
            (picture.unwrap().pixels, renderer.world_serial())
        };
        let (whole, serial) = pose(&mut renderer, &mut upload);
        upload.scenery.phases = vec![1];
        switch(&mut renderer, &mut upload).unwrap();
        assert_eq!(renderer.world_serial(), serial, "nothing sent yet");
        let (broken, after) = pose(&mut renderer, &mut upload);
        assert!(broken != whole, "the pillar is gone");
        assert_eq!(after, serial, "not the whole list");
        // The same picture as of the whole list sent anew.
        renderer.set_world(upload.static_batches.clone()).unwrap();
        assert!(pose(&mut renderer, &mut upload).0 == broken);
        // And nothing is to be sent while what is shown stays the same.
        let first = upload.scenery.world.show(&mut upload.static_batches, &[1]);
        assert_eq!(first, None);
        let first = upload.scenery.world.show(&mut upload.static_batches, &[0]);
        assert!(first.is_some());
    }

    /// T02-049: the world of a level that was played in is drawn as after its upload once another game begins in it, and
    /// not as a pure upload would by accident: what broke, what was moved and what was hidden are all looked at.
    #[test]
    fn a_played_world_begins_again_as_it_was_uploaded() {
        use ss2_render::{RenderError, Renderer};
        use ss2_world::scene::Breakable;
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(renderer) => renderer,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut room = LevelScene::test_room();
        // The far pillar goes altogether when it breaks.
        room.breakables = vec![Breakable {
            placement: PlacementRef::Static(3),
            phases: Vec::new(),
            moving: Vec::new(),
        }];
        let mut upload = crate::level_session::upload(&mut renderer, &room).unwrap();
        let camera = crate::level_session::start_camera(&room);
        let picture = |renderer: &mut Renderer| {
            renderer
                .render_world_to_image(&camera, None, crate::level_session::SKY)
                .unwrap()
                .pixels
        };
        let words = |upload: &WorldUpload| {
            let mut out = String::new();
            upload.fingerprint(&mut out).unwrap();
            out
        };
        let (new, told) = (picture(&mut renderer), words(&upload));
        // It breaks, an animated thing is moved, a flare goes out.
        upload.scenery.revision = 7;
        upload.scenery.phases = vec![1];
        let phases = upload.scenery.phases.clone();
        upload
            .scenery
            .world
            .show(&mut upload.static_batches, &phases);
        renderer.set_world(upload.static_batches.clone()).unwrap();
        renderer.set_skinned(Vec::new()).unwrap();
        upload.flares_shown.clear();
        assert_ne!(picture(&mut renderer), new, "the pillar is gone");
        assert_ne!(words(&upload), told);
        let textures = renderer.texture_memory();
        upload.begin_again(&mut renderer, &room).unwrap();
        assert_eq!(words(&upload), told);
        assert!(picture(&mut renderer) == new, "drawn as uploaded");
        assert_eq!(renderer.skinned_count(), upload.base_skinned.len());
        assert_eq!(renderer.texture_memory(), textures, "nothing is sent twice");
    }
}
