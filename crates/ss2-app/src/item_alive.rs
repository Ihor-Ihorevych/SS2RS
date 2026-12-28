//! An item whose model plays a clip as long as it lies there (roadmap T09-902): Klodovik beats his wings and looks about
//! where he waits to be picked up.
//!
//! **Read from the original:** an item plays the clip that the term `Alive` of the animation scheme of the model in its
//! holder stands for, looping, as a puppet does ([`crate::puppet_render`], T09-900). Of all items of the campaign only
//! Klodovik, as the weapon and as its ammunition, has one: his idle clip of 16 seconds.
//!
//! **How it is drawn:** an item whose model has such a clip is not one of the still batches ([`super::rebuild`]) but is
//! drawn from the renderer's pool of animated meshes ([`PoolDraws`]), behind the characters and the doors. The turning and
//! bobbing of its holder (`OSCILLATION`) move the whole draw, as they move a still item. Every model has one
//! animated build on the GPU, however many items show it; an item whose model has no such clip is drawn as before and costs
//! nothing here.
//!
//! **When the pool is gathered anew:** when an item of such a model comes or goes ([`ItemModelCache::alive_stale`]), which
//! is also how it vanishes when it is picked up and returns when it is made again; it then starts its clip afresh. The
//! clip's time is the animation clock of the game (seconds), not a count of frames.
//!
//! Drawing only: nothing in a save or on the network; a co-op guest has the same items and so sees the same.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_render::{Renderer, SkinnedDraw, TextureHandle};
use ss2_render_api::scene_data::MaterialData;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_world::load::StandaloneModel;
use ss2_world::scene::{AnimationPlayer, SkinnedModelData};

use super::{ItemModel, ItemModelCache};
use crate::level_session::{Moment, moment_of};
use crate::puppet_render::{Life, PoolDraws, model_draws, upload_skinned_meshes};

/// The animated build of an item's model: what plays and what draws it.
pub(super) struct AliveBuild {
    skinned: SkinnedModelData,
    /// What draws one of it, still to be placed.
    draws: Vec<SkinnedDraw>,
    life: Life,
}

impl AliveBuild {
    /// Put the animated build of `skinned` on the GPU. `None` (with a logged reason) when the renderer refuses it: the item
    /// is drawn still then.
    pub(super) fn upload(
        renderer: &mut Renderer,
        model_path: &str,
        skinned: SkinnedModelData,
        life: Life,
        materials: &[MaterialData],
        textures: &[TextureHandle],
    ) -> Option<Self> {
        let (meshes, coarser) = match upload_skinned_meshes(renderer, &skinned) {
            Ok(meshes) => meshes,
            Err(e) => {
                tracing::warn!(model = model_path, error = %e, "T09-902: an item that moves was refused");
                return None;
            }
        };
        let draws = model_draws(&skinned, (&meshes, &coarser), materials, textures);
        Some(Self {
            skinned,
            draws,
            life,
        })
    }
}

impl AliveBuild {
    /// What item `entity` plays, from the moment `born` of the animation clock: always the same clip, looping.
    fn playing(&self, entity: EntityId, born: f64) -> Option<AnimationPlayer> {
        let clip = self.life.pick(entity)?;
        Some(AnimationPlayer::looping(clip, born as f32))
    }
}

/// Where `model` is drawn for an item that stands at `stands`, `elapsed` seconds after it was made: its holder's clip
/// carries it round, else it is where its slot is. Nowhere (a point) for one whose vis group is not drawn.
fn placement(model: &ItemModel, stands: Mat4, elapsed: f64, hidden: bool) -> Mat4 {
    if hidden {
        return Mat4::from_scale(Vec3::ZERO);
    }
    let slot = model
        .motion
        .as_ref()
        .map_or(model.local_offset, |m| m.at(elapsed));
    stands * slot
}

/// The moment of its clip that `player` shows at `time` seconds of the animation clock; one value for the rest pose.
/// Time is the only thing it depends on, so a faster or a slower frame rate shows the same.
fn moment_at(build: &AliveBuild, player: Option<AnimationPlayer>, time: f32) -> Moment {
    player.map_or((u32::MAX, 0), |p| moment_of(&build.skinned, &p, time))
}

/// What the item model at `model_path`, built as `built`, plays as long as it lies in the world: `None` when it has no
/// such clip, and it is then drawn as a still one.
pub(super) fn life_of(vfs: &dyn Vfs, model_path: &str, built: &StandaloneModel) -> Option<Life> {
    let skinned = built.skinned.as_ref()?;
    animated(Life::read(vfs, model_path, skinned))
}

/// The choice between an animated item and a still one: `life` if it has a clip to play.
fn animated(life: Life) -> Option<Life> {
    life.has_clip().then_some(life)
}

/// One item that is drawn from the pool.
#[derive(Debug)]
struct Entry {
    entity: EntityId,
    /// Its wrapper model and which of the models that shows is the animated one.
    model_path: String,
    model: usize,
    /// Its draws in the pool: the first and how many.
    first: usize,
    parts: usize,
    /// What the renderer was given last: the pose, and where it stands.
    posed: Option<Moment>,
    placed: Option<Mat4>,
}

/// The items drawn from the pool, in the order of the world's items.
#[derive(Debug, Default)]
pub(super) struct AliveItems {
    entries: Vec<Entry>,
}

impl AliveItems {
    /// The items, for [`ItemModelCache::alive_stale`] to compare with those that there are now.
    fn of(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.entries.iter().map(|e| e.entity)
    }
}

impl ItemModelCache {
    /// Whether `path`'s models have an animated one, noted when they were loaded.
    pub(super) fn note_alive(&mut self, path: &str) {
        let any = self
            .models
            .get(path)
            .is_some_and(|models| models.iter().any(|m| m.alive.is_some()));
        if any {
            self.alive_paths.insert(path.to_owned());
        }
    }

    /// The index of the animated model among those that the item model `path` shows, if there is one: the one that is
    /// drawn from the pool.
    fn animated_model(&self, path: &str) -> Option<usize> {
        if !self.alive_paths.contains(path) {
            return None;
        }
        self.models
            .get(path)?
            .iter()
            .position(|m| m.alive.is_some())
    }

    /// Whether the pool has to be gathered anew for the items: one that is drawn from it is gone, or another has come.
    /// Costs nothing while no loaded model has an animated build.
    pub(crate) fn alive_stale(&self, world: &GameplayWorld) -> bool {
        if self.alive_paths.is_empty() {
            return false;
        }
        let items = world
            .alive_items()
            .filter(|i| {
                i.model_path
                    .as_deref()
                    .is_some_and(|p| self.animated_model(p).is_some())
            })
            .map(|i| i.entity);
        !items.eq(self.alive.of())
    }

    /// Append the draws of the items whose model plays a clip to the pool that is being gathered, as they stand `time`
    /// seconds into the level.
    pub(crate) fn add_alive(&mut self, world: &GameplayWorld, draws: &mut PoolDraws, time: f64) {
        let before: Vec<EntityId> = self.alive.of().collect();
        self.alive.entries.clear();
        if self.alive_paths.is_empty() {
            return;
        }
        for item in world.alive_items() {
            let Some(path) = item.model_path.as_deref() else {
                continue;
            };
            let Some(model) = self.animated_model(path) else {
                continue;
            };
            let Some(build) = self.models[path][model].alive.as_ref() else {
                continue;
            };
            let first = draws.next();
            for draw in &build.draws {
                draws.push(SkinnedDraw {
                    transform: item.drawn_transform(),
                    ..draw.clone()
                });
            }
            self.born.entry(item.entity).or_insert(time);
            self.alive.entries.push(Entry {
                entity: item.entity,
                model_path: path.to_owned(),
                model,
                first,
                parts: build.draws.len(),
                posed: None,
                placed: None,
            });
        }
        // One that went away and is made again starts anew.
        let now: std::collections::BTreeSet<EntityId> = self.alive.of().collect();
        for gone in before.iter().filter(|e| !now.contains(e)) {
            self.born.remove(gone);
        }
    }

    /// Pose and place the items drawn from the pool for `time` seconds into the level: the clip they play and where they
    /// stand, turning and bobbing as a still item does. Those in a vis group (`groups`) that the eye is too far from
    /// (`drawn`, as [`Self::turning`] has it) are not shown. What is as it was is not sent again.
    ///
    /// # Errors
    /// The renderer refused a pose or a place.
    pub(crate) fn pose_alive(
        &mut self,
        renderer: &mut Renderer,
        world: &GameplayWorld,
        time: f64,
        groups: &BTreeMap<EntityId, usize>,
        drawn: &[bool],
    ) -> Result<(), String> {
        if self.alive.entries.is_empty() {
            return Ok(());
        }
        let stands: BTreeMap<EntityId, Mat4> = world
            .alive_items()
            .map(|i| (i.entity, i.drawn_transform()))
            .collect();
        let mut made: BTreeMap<(String, usize, Moment), Arc<[Mat4]>> = BTreeMap::new();
        for entry in &mut self.alive.entries {
            let Some(model) = self
                .models
                .get(&entry.model_path)
                .and_then(|m| m.get(entry.model))
            else {
                continue;
            };
            let Some(build) = &model.alive else {
                continue;
            };
            let born = *self.born.entry(entry.entity).or_insert(time);
            let elapsed = time - born;
            let hidden = groups
                .get(&entry.entity)
                .is_some_and(|&g| drawn.get(g) == Some(&false));
            let at = stands
                .get(&entry.entity)
                .map(|t| placement(model, *t, elapsed, hidden));
            if let Some(at) = at
                && entry.placed != Some(at)
            {
                for draw in entry.first..entry.first + entry.parts {
                    renderer
                        .set_skinned_transform(draw, at)
                        .map_err(|e| e.to_string())?;
                }
                entry.placed = Some(at);
            }
            let player = build.playing(entry.entity, born);
            let now = time as f32;
            let moment = moment_at(build, player, now);
            if entry.posed == Some(moment) {
                continue;
            }
            let key = (entry.model_path.clone(), entry.model, moment);
            let palette = made.entry(key).or_insert_with(|| match player {
                Some(player) => build.skinned.palette_of(&player, now).into(),
                None => build.skinned.palette(usize::MAX, 0.0).into(),
            });
            for draw in entry.first..entry.first + entry.parts {
                renderer
                    .set_bone_palette_shared(draw, palette)
                    .map_err(|e| e.to_string())?;
            }
            entry.posed = Some(moment);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "item_alive_tests.rs"]
mod tests;
