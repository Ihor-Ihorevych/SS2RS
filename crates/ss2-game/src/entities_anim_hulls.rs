//! The hulls of a static model that an animation moves (T09-277): the leaves of a door a script
//! opens with `PlayAnimStay("Open")`.
//!
//! **What the original does** (read in the decompiled engine and checked against the data): a
//! static model entity collides with the primitive hulls of its mechanism, made from the model's
//! template, and with `en_bMoveHulls` (1 on the retail doors) each part's body follows the bone of
//! its name while a clip plays. An opened door therefore leaves the doorway free.
//!
//! **What this module does.** A detached placement ([`super::GameplayWorld::register_mover_parts`])
//! of a model whose template hangs a hull on a bone that a clip moves collides with those hulls,
//! posed by the last clip a script started on it, instead of the boxes of its bind-pose mesh.
//! **Stand-ins**: no blend between clips, and a body in the way of a closing leaf is not pushed.
//!
//! Sim-safe: no clock of its own, no hash maps.

use std::collections::BTreeSet;
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat};
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId};
use ss2_physics::spatial::Layers;
use ss2_render_api::skinning::SkeletonData;
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::scene::{LevelScene, SkeletalAnimation};

use super::{GameplayWorld, MacroAnimMode, TRIGGER_TICK_HZ};
use crate::prop_hulls::{DEFAULT_MECHANISM, PropMechanism, TemplateHull};

/// What a skinned placement is animated with.
#[derive(Debug)]
pub(super) struct Rig {
    pub(super) skeleton: SkeletonData,
    pub(super) animations: Vec<SkeletalAnimation>,
}

/// The template hulls of a model, each with the bone that moves it.
#[derive(Debug)]
pub(super) struct BoneHulls {
    rig: Arc<Rig>,
    hulls: Vec<(Option<usize>, TemplateHull)>,
}

impl BoneHulls {
    /// The hulls of the model at `path` with the skeleton and clips of `rig`; `None` when the
    /// model has no template hull on a bone that any clip moves (it collides as before).
    pub(super) fn read(vfs: &dyn Vfs, path: &str, rig: &Arc<Rig>) -> Option<Self> {
        let read = |p: &str| VfsPath::new(p).ok().and_then(|p| vfs.read(&p).ok());
        let mechanism = PropMechanism::read(&read(path)?, DEFAULT_MECHANISM, &read).ok()?;
        let hulls: Vec<(Option<usize>, TemplateHull)> = mechanism
            .hulls
            .into_iter()
            .map(|h| (rig.skeleton.index_of_name(&h.part), h))
            .collect();
        let rest = rig
            .skeleton
            .model_transforms(&rig.skeleton.rest_pose())
            .ok()?;
        let moves = rig.animations.iter().any(|clip| {
            // The end of a clip is where a door stands open.
            let pose = clip.local_pose_once(&rig.skeleton, clip.duration);
            let Ok(posed) = rig.skeleton.model_transforms(&pose) else {
                return false;
            };
            hulls.iter().any(|(bone, _)| {
                bone.and_then(|b| Some((posed.get(b)?, rest.get(b)?)))
                    .is_some_and(|(a, b)| !a.abs_diff_eq(*b, 1e-3))
            })
        });
        moves.then(|| Self {
            rig: Arc::clone(rig),
            hulls,
        })
    }

    /// The hulls of a placement at `matrix` showing `clip` `time` seconds after it started (the
    /// bind pose without one), as colliders numbered from `first_id`.
    pub(super) fn colliders(
        &self,
        matrix: Mat4,
        clip: Option<(&str, f32, MacroAnimMode)>,
        first_id: u64,
    ) -> Vec<DynamicCollider> {
        let skeleton = &self.rig.skeleton;
        let rest = skeleton.model_transforms(&skeleton.rest_pose()).ok();
        let posed = clip.and_then(|(name, time, mode)| {
            let clip = self
                .rig
                .animations
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(name))?;
            let time = match mode {
                MacroAnimMode::Once if time >= clip.duration => return None,
                MacroAnimMode::Loop => time.rem_euclid(clip.duration),
                _ => time,
            };
            skeleton
                .model_transforms(&clip.local_pose_once(skeleton, time))
                .ok()
        });
        let (stretch, turn, at) = matrix.to_scale_rotation_translation();
        self.hulls
            .iter()
            .enumerate()
            .map(|(i, (bone, hull))| {
                let delta = bone
                    .and_then(|b| Some((posed.as_ref()?.get(b)?, rest.as_ref()?.get(b)?)))
                    .map_or(Mat4::IDENTITY, |(now, was)| *now * was.inverse());
                let mut hull = hull.clone();
                hull.position = delta.transform_point3(hull.position);
                hull.rotation =
                    (Quat::from_mat4(&delta).normalize() * hull.rotation).normalize();
                let placed = hull.place_stretched(at, turn, stretch);
                DynamicCollider {
                    id: ColliderId(first_id + i as u64),
                    layers: Layers::PLATFORM,
                    shape: placed.shape(),
                    position: placed.position,
                    material: PhysMaterialId(0),
                }
            })
            .collect()
    }
}

/// Which of the `candidates` (static model serials a script plays clips on) are placements whose
/// hulls a clip moves: the app sets them apart from the static collision before
/// [`GameplayWorld::register_mover_parts`].
#[must_use]
pub fn animated_hull_serials(
    vfs: &dyn Vfs,
    scene: &LevelScene,
    candidates: &BTreeSet<u32>,
) -> BTreeSet<u32> {
    let mut known: std::collections::BTreeMap<u32, bool> = std::collections::BTreeMap::new();
    scene
        .skinned_instances
        .iter()
        .filter_map(|inst| {
            let serial = inst.entity.filter(|s| candidates.contains(s))?;
            let moves = *known.entry(inst.model).or_insert_with(|| {
                scene
                    .skinned_models
                    .get(inst.model as usize)
                    .is_some_and(|m| {
                        let rig = Arc::new(Rig {
                            skeleton: m.skeleton.clone(),
                            animations: m.animations.clone(),
                        });
                        BoneHulls::read(vfs, &m.name, &rig).is_some()
                    })
            });
            moves.then_some(serial)
        })
        .collect()
}

impl GameplayWorld {
    /// Read the moving hulls of the detached skinned placements from their model files. Part of
    /// [`Self::resolve_macro_files`].
    pub(super) fn resolve_part_hulls(&mut self, vfs: &dyn Vfs) {
        let mut read: std::collections::BTreeMap<String, Option<Arc<BoneHulls>>> =
            std::collections::BTreeMap::new();
        for part in &mut self.mover_parts.parts {
            let Some(rig) = part.rig.as_ref().filter(|_| !part.boxes.is_empty()) else {
                continue;
            };
            part.hulls = read
                .entry(part.model.clone())
                .or_insert_with(|| BoneHulls::read(vfs, &part.model, rig).map(Arc::new))
                .clone();
        }
    }

    /// The clip the last script command left on the static model `entity`, and how far into it
    /// the macro clock is.
    pub(super) fn part_clip(&self, entity: EntityId) -> Option<(&str, f32, MacroAnimMode)> {
        let clip = self.macro_animations(entity).last()?;
        let ticks = self.anims.clock.saturating_sub(clip.started_tick);
        let time = ticks as f32 / TRIGGER_TICK_HZ as f32 * clip.speed + clip.offset;
        Some((&clip.clip, time, clip.mode))
    }
}

#[cfg(test)]
#[path = "entities_anim_hulls_tests.rs"]
mod tests;
