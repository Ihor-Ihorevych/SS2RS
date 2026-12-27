//! What sits in the slots of a weapon in view (T09-890): the rocket and the grenade launcher's little displays with the
//! haze over them, the grenade that waits in the launcher's tube, and the Serious Bomb's lighter flame and sparks. Each is a
//! model of its own on a bone of the weapon's.
//!
//! **The original's rule** (read in the decompiled game module and the data). A slot says itself whether it is seen when the
//! weapon is taken in hand. From then on the clips decide: the events `CShowPlayerWeaponAttachmentAnimEvent` and
//! `CHidePlayerWeaponAttachmentAnimEvent` show and hide a slot of the weapon in the player's view by its name, and it stays
//! so until another event changes it. The launchers' `Fire` clips count their display down with them, one picture a frame,
//! and take the grenade out of the tube and put the next one in; their `Activate`, `Idle` and `Boring` clips put the display
//! back to its first picture. The bomb's `Fire` clip lights the lighter and lets the fuse spark.
//!
//! Which slots are seen is worked out from the time, as the pose is ([`Slots::after`]): what was seen as a clip began, and
//! every event of the clip up to now.
//!
//! **Chosen here:** a clip that runs backwards (the weapon goes down) changes nothing; the retail clips that do only have
//! events that put the display back to where it is already.

use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_format_ans::Animation;
use ss2_render::{Renderer, SkinnedDraw, TextureHandle};
use ss2_render_api::Aabb;
use ss2_render_api::scene_data::MaterialData;
use ss2_vfs::Vfs;
use ss2_world::scene::{Attachment, SkinnedModelData};

use crate::level_session::{alpha_cutoff, model_part_uvs, pass_looks, shade_look};
use crate::mover_render::create_one_bone_mesh;

/// The clip's event that shows a slot, and the member that names the slot.
const SHOW: (&str, &str) = (
    "CShowPlayerWeaponAttachmentAnimEvent",
    "spwaae_idAttachment",
);
/// The clip's event that hides one.
const HIDE: (&str, &str) = (
    "CHidePlayerWeaponAttachmentAnimEvent",
    "hpwaae_idAttachment",
);

/// A slot shown or hidden by a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Change {
    /// Seconds after the clip's start, at the clip's own speed.
    at: f32,
    /// The slot, an index into the model's attachments.
    slot: usize,
    show: bool,
}

/// What `clip` does to `slots` (the model's attachments), in the order it does it.
fn changes_of(clip: &Animation, slots: &[Attachment]) -> Vec<Change> {
    let mut changes: Vec<Change> = clip
        .events
        .iter()
        .filter_map(|event| {
            let show = event.class == SHOW.0;
            if !show && event.class != HIDE.0 {
                return None;
            }
            let name = event.name_param(if show { SHOW.1 } else { HIDE.1 })?;
            let slot = slots.iter().position(|s| s.name == name)?;
            let at = (event.frame - clip.first_frame as f32) * clip.seconds_per_frame;
            Some(Change {
                at: at.max(0.0),
                slot,
                show,
            })
        })
        .collect();
    // The files do not keep them in order; two of one frame stay as the file has them.
    changes.sort_by(|a, b| a.at.total_cmp(&b.at));
    changes
}

/// What every clip of `skinned`, read from the model at `model_path`, does to its slots, in the order of its clips.
///
/// # Errors
/// The model or its animation sets cannot be read.
pub(crate) fn clip_changes(
    vfs: &dyn Vfs,
    model_path: &str,
    skinned: &SkinnedModelData,
) -> Result<Vec<Vec<Change>>, String> {
    if skinned.attachments.iter().all(|slot| slot.model.is_none()) {
        return Ok(Vec::new());
    }
    let clips = crate::muzzle::animations(vfs, model_path)?;
    Ok(skinned
        .animations
        .iter()
        .map(|bound| {
            clips
                .iter()
                .find(|clip| clip.name == bound.name)
                .map_or_else(Vec::new, |clip| changes_of(clip, &skinned.attachments))
        })
        .collect())
}

/// One model in a slot, on the graphics card.
#[derive(Clone)]
struct Held {
    slot: usize,
    bone: usize,
    /// Its place on the bone.
    local: Mat4,
    draws: Vec<SkinnedDraw>,
}

/// The slots of one weapon in view.
#[derive(Clone, Default)]
pub(crate) struct Slots {
    held: Vec<Held>,
    /// What each clip of the model changes ([`clip_changes`]).
    clips: Vec<Vec<Change>>,
    /// Whether each slot was seen when the clip that plays began.
    seen: Vec<bool>,
}

impl Slots {
    /// Upload what the slots of `skinned` hold. A slot that is hidden and that no clip shows is left out (the muzzle's
    /// flare, which a shot draws in its own way, [`crate::muzzle`]).
    ///
    /// # Errors
    /// A mesh cannot be uploaded.
    pub(crate) fn upload(
        renderer: &mut Renderer,
        skinned: &SkinnedModelData,
        clips: Vec<Vec<Change>>,
        materials: &[MaterialData],
        textures: &[TextureHandle],
    ) -> Result<Self, String> {
        let one_bone: Arc<[Mat4]> = [Mat4::IDENTITY].into();
        let texture = |t: u32| textures.get(t as usize).copied();
        let mut held = Vec::new();
        for (i, slot) in skinned.attachments.iter().enumerate() {
            let Some(model) = &slot.model else { continue };
            if !is_ever_seen(i, slot, &clips) {
                continue;
            }
            let mut draws = Vec::with_capacity(model.parts.len());
            for part in &model.parts {
                let Some(material) = materials.get(part.material as usize) else {
                    continue;
                };
                let uvs = model_part_uvs(material, part);
                let mesh = create_one_bone_mesh(renderer, part, uvs)
                    .map_err(|e| format!("slot {}: {e}", slot.name))?;
                draws.push(SkinnedDraw {
                    mesh,
                    texture: material.base_texture.and_then(texture),
                    tint: material.base_color,
                    alpha_cutoff: alpha_cutoff(material),
                    transform: Mat4::IDENTITY,
                    palette: Arc::clone(&one_bone),
                    bounds: part
                        .mesh
                        .bounds()
                        .unwrap_or_else(|| Aabb::new(Default::default(), Default::default())),
                    lightmap: None,
                    shade: shade_look(material, uvs, texture),
                    passes: pass_looks(material, uvs, texture),
                    // As the weapon itself, it is drawn without it.
                    refraction: None,
                });
            }
            held.push(Held {
                slot: i,
                bone: slot.bone,
                local: slot.local_matrix(),
                draws,
            });
        }
        Ok(Self {
            held,
            clips,
            seen: skinned.attachments.iter().map(|s| !s.hidden).collect(),
        })
    }

    /// Which slots are seen `since` seconds into clip `clip` (at its own speed), `length` seconds long, when `before` were as
    /// it began: every event up to then has been. In a clip that goes round (`length` passed) all of them have been, and
    /// those of this round again.
    fn after(&self, mut before: Vec<bool>, clip: usize, since: f32, length: f32) -> Vec<bool> {
        let Some(changes) = self.clips.get(clip) else {
            return before;
        };
        let mut apply = |until: f32| {
            for change in changes.iter().take_while(|c| c.at <= until) {
                if let Some(seen) = before.get_mut(change.slot) {
                    *seen = change.show;
                }
            }
        };
        if since >= length {
            apply(f32::INFINITY);
            if length > 0.0 {
                apply(since % length);
            }
        } else {
            apply(since);
        }
        before
    }

    /// Which slots are seen with `played` behind the weapon since the clip that plays began: each clip, how far into it the
    /// weapon is and how long it is, the clip that began first in front.
    pub(crate) fn seen(&self, played: &[(usize, f32, f32)]) -> Vec<bool> {
        played
            .iter()
            .fold(self.seen.clone(), |seen, &(clip, since, length)| {
                self.after(seen, clip, since, length)
            })
    }

    /// A new clip begins with `seen`.
    pub(crate) fn begin(&mut self, seen: Vec<bool>) {
        self.seen = seen;
    }

    /// What draws the slots that are `seen`, on the weapon at `weapon` posed by `palette`.
    pub(crate) fn draws(&self, seen: &[bool], weapon: Mat4, palette: &[Mat4]) -> Vec<SkinnedDraw> {
        let mut out = Vec::new();
        for held in &self.held {
            let Some(bone) = palette.get(held.bone) else {
                continue;
            };
            if !seen.get(held.slot).copied().unwrap_or(false) {
                continue;
            }
            let transform = weapon * *bone * held.local;
            out.extend(held.draws.iter().map(|draw| SkinnedDraw {
                transform,
                ..draw.clone()
            }));
        }
        out
    }
}

/// Whether slot `i` of the model is seen at some time: from the start, or shown by one of `clips`.
fn is_ever_seen(i: usize, slot: &Attachment, clips: &[Vec<Change>]) -> bool {
    !slot.hidden || clips.iter().flatten().any(|c| c.slot == i && c.show)
}

#[cfg(test)]
#[path = "weapon_slots_tests.rs"]
mod tests;
