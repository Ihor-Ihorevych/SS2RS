//! Broken scenery that moves (T09-906, RFC 0013 amendment 71): what a tree turns into as it is shot shakes at once, and
//! sways on where its model has a clip for it.
//!
//! The later phases of what breaks stand in the level's still batches (`crate::scenery_render`). One that moves is
//! drawn from the renderer's pool of animated meshes instead, behind the characters and the doors
//! ([`crate::puppet_render::PoolDraws`]), and its still instance is left out while it is there. Every model has one
//! animated build on the GPU, however many placements turn into it.
//!
//! * **When.** The shake begins with the break itself, which the presentation hears of as a [`CombatFx::Broke`]: the
//!   player's own, and in co-op the host's. What was broken before (a loaded save, a guest who joins late) comes
//!   without one, so there only the swaying clip runs.
//! * **What is shown** (the original's own order): the shake covers the swaying clip while it lasts and is gone at its
//!   end; the swaying clip has run since the break. Without one the model stands at rest again, which is where the still
//!   one stands.
//! * **How many.** At most [`MOVING_MAX`] at once, those nearest to the player; the others stand still. While more could
//!   move, the nearest are looked for again whenever he has gone [`LOOK_AGAIN`] metres. The original has no such limit
//!   (it has no batches to keep, either).

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3};
use ss2_game::combat_fx::CombatFx;
use ss2_game::debris::ModelBreak;
use ss2_render::{Renderer, SkinnedDraw, TextureHandle};
use ss2_world::scene::{
    AnimationPlayer, Breakable, LevelScene, PhaseClips, PlacementRef, SkinnedModelData,
};

use crate::level_session::{Moment, moment_of};
use crate::puppet_render::{PoolDraws, model_draws, upload_skinned_meshes};

/// How many broken things move at once.
pub(crate) const MOVING_MAX: usize = 48;
/// How far the player goes before the nearest ones are looked for again, metres.
const LOOK_AGAIN: f32 = 8.0;
/// How far a break may be from the placement it is of, metres: the network rounds places.
const SAME_PLACE: f32 = 0.1;

/// What moves of a level's broken scenery.
#[derive(Default)]
pub(crate) struct Sway {
    /// What draws each animated build, by its place in [`LevelScene::skinned_models`].
    looks: BTreeMap<u32, Vec<SkinnedDraw>>,
    /// The breaks that were seen: the phase each breakable went to last, and when.
    broke: BTreeMap<usize, (usize, f32)>,
    /// Those that move, nearest first as they were chosen.
    moving: Vec<Moving>,
    /// Where the player was then, if some had to stay still.
    left_out_from: Option<Vec3>,
    /// A break was heard since.
    heard: bool,
    /// The pool does not have `moving` yet.
    stale: bool,
}

/// One that moves.
#[derive(Debug)]
struct Moving {
    breakable: usize,
    phase: usize,
    clips: PhaseClips,
    /// Its draws in the pool: the first and how many.
    first: usize,
    parts: usize,
    /// What the renderer was given last; `None` for the rest pose too.
    posed: Option<Option<Moment>>,
}

/// How phase `phase` of `breakable` moves.
fn clips_of(breakable: &Breakable, phase: usize) -> Option<PhaseClips> {
    *breakable.moving.get(phase.checked_sub(1)?)?
}

/// The model file `breakable` shows at `phase`.
fn model_at<'a>(scene: &'a LevelScene, breakable: &Breakable, phase: usize) -> Option<&'a str> {
    let still = |m: u32| Some(scene.models.get(m as usize)?.name.as_str());
    match (phase.checked_sub(1), breakable.placement) {
        (Some(later), _) => still(*breakable.phases.get(later)?),
        (None, PlacementRef::Static(i)) => still(scene.instances.get(i)?.model),
        (None, PlacementRef::Animated(i)) => {
            let model = scene.skinned_instances.get(i)?.model;
            Some(&scene.skinned_models.get(model as usize)?.name)
        }
    }
}

/// The clip that is seen of `clips` at `time` for one that broke at `broke` (`None`: before anybody looked); `None` for
/// the rest pose.
fn player_at(
    model: &SkinnedModelData,
    clips: PhaseClips,
    broke: Option<f32>,
    time: f32,
) -> Option<AnimationPlayer> {
    let shaking = broke.and_then(|broke| {
        let clip = clips.shake?;
        let duration = model.animations.get(clip as usize)?.duration;
        (time - broke < duration).then(|| AnimationPlayer::once(clip, broke))
    });
    shaking.or_else(|| Some(AnimationPlayer::looping(clips.sway?, broke.unwrap_or(0.0))))
}

impl Sway {
    /// Put the animated builds that `scene`'s breakables name on the GPU. One that is refused is left out with a warning:
    /// what turns into it stands still.
    pub(crate) fn new(
        renderer: &mut Renderer,
        scene: &LevelScene,
        textures: &[TextureHandle],
    ) -> Self {
        let mut looks = BTreeMap::new();
        for clips in scene.breakables.iter().flat_map(|b| &b.moving).flatten() {
            let Some(model) = scene.skinned_models.get(clips.model as usize) else {
                continue;
            };
            looks.entry(clips.model).or_insert_with(|| {
                match upload_skinned_meshes(renderer, model) {
                    Ok((meshes, coarser)) => {
                        model_draws(model, (&meshes, &coarser), &scene.materials, textures)
                    }
                    Err(e) => {
                        tracing::warn!(model = %model.name, error = %e, "T09-906: a broken model that moves was refused");
                        Vec::new()
                    }
                }
            });
        }
        looks.retain(|_, draws| !draws.is_empty());
        Self {
            looks,
            ..Self::default()
        }
    }

    /// Everything is whole again and nobody saw a break: another game begins in the level.
    pub(crate) fn begin_again(&mut self) {
        *self = Self {
            looks: std::mem::take(&mut self.looks),
            ..Self::default()
        };
    }

    /// Whether the pool has to be gathered anew.
    pub(crate) fn is_stale(&self) -> bool {
        self.stale
    }

    /// Whether `breakable` moves now: its still instance is not drawn.
    pub(crate) fn moves(&self, breakable: usize) -> bool {
        self.moving.iter().any(|m| m.breakable == breakable)
    }

    /// Note the breaks among `events`, at `time` seconds of the animation clock.
    pub(crate) fn hear(&mut self, scene: &LevelScene, events: &[CombatFx], time: f32) {
        if self.looks.is_empty() {
            return;
        }
        for event in events {
            if let CombatFx::Broke(broke) = event
                && let Some((breakable, phase)) = broken_by(scene, broke)
            {
                self.broke.insert(breakable, (phase, time));
                self.heard = true;
            }
        }
    }

    /// Every breakable went to its phase of `phases` at `at`; `None`: nothing moves at all (`take_level_screenshot`).
    pub(crate) fn break_all(&mut self, phases: &[usize], at: Option<f32>) {
        match at {
            Some(at) => self.broke = phases.iter().map(|&p| (p, at)).enumerate().collect(),
            None => self.looks.clear(),
        }
    }

    /// When `breakable` went to `phase`, if that was seen.
    fn broke_at(&self, breakable: usize, phase: usize) -> Option<f32> {
        let &(to, at) = self.broke.get(&breakable)?;
        (to == phase).then_some(at)
    }

    /// Choose what moves of the breakables of `scene`, which are at `phases` now (`changed`: since the last call), for a
    /// player at `eye`. Returns whether it is something else than before.
    pub(crate) fn choose(
        &mut self,
        scene: &LevelScene,
        phases: &[usize],
        changed: bool,
        eye: Vec3,
        time: f32,
    ) -> bool {
        let far = |from: Vec3| from.distance(eye) > LOOK_AGAIN;
        if !changed && !self.heard && !self.left_out_from.is_some_and(far) {
            return false;
        }
        self.heard = false;
        let mut could: Vec<(f32, usize, usize, PhaseClips)> = Vec::new();
        for (i, (breakable, &phase)) in scene.breakables.iter().zip(phases).enumerate() {
            let Some(clips) = clips_of(breakable, phase) else {
                continue;
            };
            let Some(model) = scene.skinned_models.get(clips.model as usize) else {
                continue;
            };
            let moves = player_at(model, clips, self.broke_at(i, phase), time).is_some();
            if moves
                && self.looks.contains_key(&clips.model)
                && let Some((at, _, _)) = scene.placement(breakable.placement)
            {
                could.push((at.translation.distance_squared(eye), i, phase, clips));
            }
        }
        could.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.left_out_from = (could.len() > MOVING_MAX).then_some(eye);
        could.truncate(MOVING_MAX);
        let was: std::collections::BTreeSet<(usize, usize)> =
            self.moving.iter().map(|m| (m.breakable, m.phase)).collect();
        if was.len() == could.len() && could.iter().all(|c| was.contains(&(c.1, c.2))) {
            return false;
        }
        self.moving = could
            .into_iter()
            .map(|(_, breakable, phase, clips)| Moving {
                breakable,
                phase,
                clips,
                first: 0,
                parts: 0,
                posed: None,
            })
            .collect();
        self.stale = true;
        true
    }

    /// Append the draws of what moves to the pool that is being gathered.
    pub(crate) fn add(&mut self, scene: &LevelScene, draws: &mut PoolDraws) {
        self.stale = false;
        for moving in &mut self.moving {
            moving.first = draws.next();
            moving.parts = 0;
            moving.posed = None;
            let placement = scene.breakables.get(moving.breakable);
            let Some((at, _, _)) = placement.and_then(|b| scene.placement(b.placement)) else {
                continue;
            };
            for draw in self.looks.get(&moving.clips.model).into_iter().flatten() {
                draws.push(SkinnedDraw {
                    transform: at.matrix(),
                    ..draw.clone()
                });
                moving.parts += 1;
            }
        }
    }

    /// Pose what moves for `time`. One whose pose is the last one's is left alone, and those at the same moment of the
    /// same clip share their pose.
    ///
    /// # Errors
    /// The renderer refused a pose.
    pub(crate) fn pose(
        &mut self,
        renderer: &mut Renderer,
        scene: &LevelScene,
        time: f32,
    ) -> Result<(), String> {
        if self.stale {
            return Ok(());
        }
        let mut made: BTreeMap<(u32, Option<Moment>), Arc<[Mat4]>> = BTreeMap::new();
        for moving in &mut self.moving {
            let Some(model) = scene.skinned_models.get(moving.clips.model as usize) else {
                continue;
            };
            let broke = self.broke.get(&moving.breakable);
            let broke = broke.filter(|b| b.0 == moving.phase).map(|b| b.1);
            let player = player_at(model, moving.clips, broke, time);
            let moment = player.map(|p| moment_of(model, &p, time));
            if moving.posed == Some(moment) {
                continue;
            }
            let palette =
                made.entry((moving.clips.model, moment))
                    .or_insert_with(|| match player {
                        Some(player) => model.palette_of(&player, time).into(),
                        None => model.palette(usize::MAX, 0.0).into(),
                    });
            for draw in moving.first..moving.first + moving.parts {
                renderer
                    .set_bone_palette_shared(draw, palette)
                    .map_err(|e| e.to_string())?;
            }
            moving.posed = Some(moment);
        }
        Ok(())
    }
}

/// Which breakable of `scene` the break `broke` is of, and the phase it went to.
fn broken_by(scene: &LevelScene, broke: &ModelBreak) -> Option<(usize, usize)> {
    scene.breakables.iter().enumerate().find_map(|(i, b)| {
        let (at, _, _) = scene.placement(b.placement)?;
        if at.translation.distance(broke.position) > SAME_PLACE {
            return None;
        }
        let from = (0..=b.phases.len()).find(|&phase| {
            model_at(scene, b, phase).is_some_and(|m| m.eq_ignore_ascii_case(&broke.model))
        })?;
        Some((i, from + 1))
    })
}

#[cfg(test)]
#[path = "scenery_sway_tests.rs"]
mod tests;
