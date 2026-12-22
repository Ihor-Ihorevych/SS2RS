//! The effects a puppet's animation plays at a slot of its model (roadmap T09-014): the flash and smoke at an enemy's
//! barrel as it fires.
//!
//! **The original's rule** (the data, as [`crate::muzzle`] reads it for the player's weapons): a
//! `CSamEffectAnimEvent` names an event of the model's own particle scheme and a slot of the model; the effect plays
//! there, following the slot if the event says it is attached. The animation's sounds are events of their own
//! ([`crate::anim_sound`]).
//!
//! **The slot is often on what the model holds**: a soldier's `Barrel01` is a slot of the rifle in his hand, a
//! zombie's of its minigun. A slot the puppet's own model does not have is looked for in the models it holds.
//!
//! **Shakes** (T09-500): a `CSamShakeEffectAnimEvent` (the big spider's steps, a boss's blows) starts a camera shake
//! of its own numbers where its slot is at that moment, and the shake stays there. [`PuppetEffectsView::follow`]
//! returns them for the game to start. **Chosen here**: one whose slot is not found shakes from the puppet's place.
//!
//! It follows what is drawn (`crate::puppet_render::playing`) and plays into the level's particle system.
//! **Presentation only.** **Chosen here**: which of an event's weighted alternatives plays (a counter); an effect is
//! grown by the puppet's stretch; effects farther than [`SIGHT`] from the eye are left out.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_ans::{AnimEvent, AnimSet, Animation, EventValue};
use ss2_format_mdl::{AnimSetSource, AttachedModel, Model};
use ss2_game::combat_fx_data::{self, Weighted};
use ss2_game::shaker::ShakingParams;
use ss2_particles::{EffectHandle, ParticleSystem};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};

use crate::anim_sound::{crossed, passed};
use crate::muzzle::owner_of;
use crate::particles_view::{EffectFiles, load_file};
use crate::puppet_render::{Playing, resolve_model_path};

/// The animation event that plays an effect of the model's scheme at a slot.
const EFFECT_EVENT: &str = "CSamEffectAnimEvent";
/// The animation event that shakes the view from a slot.
const SHAKE_EVENT: &str = "CSamShakeEffectAnimEvent";
/// The most effects of the puppets at once (the oldest is dropped).
const MAX_EFFECTS: usize = 96;
/// How far from the eye an effect is still started, metres. **Chosen.**
const SIGHT: f32 = 250.0;

/// One effect or shake event of an animation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cue {
    /// Seconds from the animation's first frame.
    pub(crate) delay: f32,
    /// The name of the slot it plays at.
    pub(crate) slot: String,
    /// Where that slot is on the puppet; `None` when neither its model nor a held one has it.
    pub(crate) at: Option<SlotAt>,
    /// The scheme event's alternatives; none for a shake.
    pub(crate) effects: Vec<Weighted>,
    /// Whether it follows the slot.
    pub(crate) attached: bool,
    /// The camera shake it starts, for a shake event.
    pub(crate) shake: Option<ShakingParams>,
}

/// Where a slot is on a puppet: an offset from one of its model's attachment slots, or from the model itself.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SlotAt {
    /// The puppet model's slot it is on; `None`: the model's own origin.
    pub(crate) attachment: Option<String>,
    /// From there.
    pub(crate) local: Mat4,
}

/// Find the slot `name` on the model or on what it holds.
fn slot_at(vfs: &dyn Vfs, model: &Model, name: &str) -> Option<SlotAt> {
    if let Some(child) = model
        .children
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(name))
    {
        return Some(if child.parent_name.is_empty() {
            SlotAt {
                attachment: None,
                local: Mat4::from_rotation_translation(child.rotation, child.translation),
            }
        } else {
            SlotAt {
                attachment: Some(child.name.clone()),
                local: Mat4::IDENTITY,
            }
        });
    }
    model.children.iter().find_map(|holder| {
        let AttachedModel::External(path) = &holder.model else {
            return None;
        };
        let path = VfsPath::new(path).ok()?;
        Some(SlotAt {
            attachment: Some(holder.name.clone()),
            local: held_slot(vfs, &path, name)?,
        })
    })
}

/// The slot `name` of the held model at `path`, in that model's space (at rest: held models are drawn unposed).
fn held_slot(vfs: &dyn Vfs, path: &VfsPath, name: &str) -> Option<Mat4> {
    let held = Model::from_bytes(&vfs.read(path).ok()?).ok()?;
    let child = held
        .children
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(name))?;
    let own = Mat4::from_rotation_translation(child.rotation, child.translation);
    let loaded = load_standalone_model(vfs, path, &LoadOptions::default()).ok()?;
    let on_bone = loaded.skinned.and_then(|skinned| {
        let slot = skinned
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))?;
        let rest = skinned
            .skeleton
            .model_transforms(&skinned.skeleton.rest_pose())
            .ok()?;
        Some(*rest.get(slot.bone)? * own)
    });
    Some(on_bone.unwrap_or(own))
}

/// A model's effect events by animation name (lower case).
pub(crate) type Table = BTreeMap<String, Vec<Cue>>;

fn read(vfs: &dyn Vfs, path: &str) -> Result<Vec<u8>, String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))
}

/// Every effect event in the animations of the model file `model`.
pub(crate) fn table_of(vfs: &dyn Vfs, model: &str) -> Result<Table, String> {
    let bytes = read(vfs, model)?;
    let parsed = Model::from_bytes(&bytes).map_err(|e| format!("{model}: {e}"))?;
    let mut out = Table::new();
    let mut schemes: BTreeMap<String, Vec<Weighted>> = BTreeMap::new();
    for source in &parsed.anim_sets {
        let set = match source {
            AnimSetSource::Embedded(set) => set.clone(),
            AnimSetSource::External(path) => {
                AnimSet::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?
            }
            AnimSetSource::Unreadable(_) | AnimSetSource::None => continue,
        };
        for animation in &set.animations {
            let cues = cues_of(animation, |name| {
                schemes
                    .entry(name.to_owned())
                    .or_insert_with(|| {
                        combat_fx_data::model_effects(vfs, &bytes, name).unwrap_or_else(|e| {
                            tracing::warn!(model, error = %e, "animation effect not read");
                            Vec::new()
                        })
                    })
                    .clone()
            });
            if !cues.is_empty() {
                out.insert(animation.name.to_ascii_lowercase(), cues);
            }
        }
    }
    let mut found: BTreeMap<String, Option<SlotAt>> = BTreeMap::new();
    for cue in out.values_mut().flatten() {
        cue.at = found
            .entry(cue.slot.clone())
            .or_insert_with(|| slot_at(vfs, &parsed, &cue.slot))
            .clone();
    }
    Ok(out)
}

/// The numbers of a shake event; `None` when it has none or one is not finite.
fn shake_of(event: &AnimEvent) -> Option<ShakingParams> {
    let Some(EventValue::Struct(members)) = event.param("sseae_spShakingParams") else {
        return None;
    };
    let mut params = ShakingParams::default();
    for member in members {
        let slot = match member.name.as_str() {
            "sp_fHotSpot" => &mut params.hot_spot,
            "sp_fFallOff" => &mut params.fall_off,
            "sp_fDamping" => &mut params.damping,
            "sp_fYIntensity" => &mut params.y_intensity,
            "sp_fZIntensity" => &mut params.z_intensity,
            "sp_fBIntensity" => &mut params.b_intensity,
            "sp_fYFreq" => &mut params.y_freq,
            "sp_fZFreq" => &mut params.z_freq,
            "sp_fBFreq" => &mut params.b_freq,
            "sp_fConstIntensityPeriod" => &mut params.const_period,
            _ => continue,
        };
        match member.value {
            EventValue::Float(v) if v.is_finite() => *slot = v,
            _ => return None,
        }
    }
    Some(params)
}

/// The effect and shake events of one animation; `effects` gives a scheme event's alternatives.
fn cues_of(animation: &Animation, mut effects: impl FnMut(&str) -> Vec<Weighted>) -> Vec<Cue> {
    let mut out = Vec::new();
    for event in &animation.events {
        let frames = event.frame - animation.first_frame as f32;
        let delay = (frames * animation.seconds_per_frame).max(0.0);
        if event.class == SHAKE_EVENT {
            if let Some(shake) = shake_of(event) {
                out.push(Cue {
                    delay,
                    slot: event
                        .name_param("sseae_idLocationAttachment")
                        .unwrap_or_default()
                        .to_owned(),
                    at: None,
                    effects: Vec::new(),
                    attached: false,
                    shake: Some(shake),
                });
            }
            continue;
        }
        if event.class != EFFECT_EVENT {
            continue;
        }
        let (Some(name), Some(slot)) = (
            event.name_param("seae_idEffect"),
            event.name_param("seae_idLocationAttachment"),
        ) else {
            continue;
        };
        let alternatives = effects(name);
        if alternatives.is_empty() {
            continue;
        }
        out.push(Cue {
            delay,
            slot: slot.to_owned(),
            at: None,
            effects: alternatives,
            attached: !matches!(
                event.param("seae_bAttachedToParent"),
                Some(EventValue::Int(0))
            ),
            shake: None,
        });
    }
    out
}

/// A running effect that follows a puppet's slot.
struct Attached {
    handle: EffectHandle,
    puppet: EntityId,
    at: SlotAt,
}

/// Where a slot of a drawn puppet is in the world: its placement, stretch included.
pub(crate) type SlotPlace<'a> = dyn Fn(EntityId, &SlotAt) -> Option<Mat4> + 'a;

/// The animation effects of the level being played.
#[derive(Default)]
pub(crate) struct PuppetEffectsView {
    /// By parameter file.
    tables: BTreeMap<String, Table>,
    /// Each puppet's animation and how far it was followed.
    seen: BTreeMap<EntityId, (String, f32)>,
    /// Oldest first; `attached` ones are moved with their slot.
    effects: Vec<EffectHandle>,
    attached: Vec<Attached>,
    rolls: u64,
}

impl PuppetEffectsView {
    /// Read what the puppets of the parameter file `params` play, and their effect files.
    pub(crate) fn prepare(&mut self, params: &str, files: &mut EffectFiles, vfs: &dyn Vfs) {
        if self.tables.contains_key(params) {
            return;
        }
        let table = VfsPath::new(params)
            .ok()
            .and_then(|p| resolve_model_path(vfs, &p))
            .and_then(|model| {
                table_of(vfs, &model)
                    .map_err(|e| tracing::debug!(error = %e, "puppet effects not read"))
                    .ok()
            })
            .unwrap_or_default();
        for cue in table.values().flatten() {
            for w in &cue.effects {
                load_file(files, vfs, &w.effect);
            }
        }
        self.tables.insert(params.to_owned(), table);
    }

    /// Play the effect events the puppets' animations have passed since the last call, and move the attached ones
    /// with their slots. The camera shakes that start now are returned: where, and the numbers.
    pub(crate) fn follow<'a>(
        &mut self,
        playing: impl Iterator<Item = Playing<'a>>,
        place: &SlotPlace<'_>,
        eye: Vec3,
        system: &mut ParticleSystem,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) -> Vec<(Vec3, ShakingParams)> {
        let mut shakes = Vec::new();
        self.effects.retain(|h| system.instance(*h).is_some());
        self.attached
            .retain(|a| system.instance(a.handle).is_some());
        for attached in &self.attached {
            if let Some(owner) = place(attached.puppet, &attached.at).and_then(owner_of) {
                system.set_owner(attached.handle, owner);
            }
        }
        let mut seen = BTreeMap::new();
        for now in playing {
            self.prepare(now.ep_path, files, vfs);
            let before = self.seen.get(&now.id).filter(|(clip, _)| clip == now.clip);
            let (from, mark) = passed(before.map(|b| b.1), now.phase, now.looped);
            seen.insert(now.id, (now.clip.to_owned(), mark));
            if now.position.distance(eye) > SIGHT {
                continue;
            }
            let Some(cues) = self
                .tables
                .get(now.ep_path)
                .and_then(|t| t.get(&now.clip.to_ascii_lowercase()))
            else {
                continue;
            };
            for cue in cues {
                if !crossed(cue.delay, from, mark) {
                    continue;
                }
                if let Some(shake) = cue.shake {
                    let slot = cue.at.as_ref().and_then(|at| place(now.id, at));
                    let from = slot.map_or(now.position, |m| m.w_axis.truncate());
                    shakes.push((from, shake));
                    continue;
                }
                let Some(at) = &cue.at else {
                    continue;
                };
                let Some(matrix) = place(now.id, at) else {
                    continue;
                };
                let Some(owner) = owner_of(matrix) else {
                    continue;
                };
                self.rolls += 1;
                let Some(chosen) = combat_fx_data::pick(&cue.effects, self.rolls) else {
                    continue;
                };
                let Some(effect) = load_file(files, vfs, &chosen.effect) else {
                    continue;
                };
                while self.effects.len() >= MAX_EFFECTS {
                    system.remove(self.effects.remove(0));
                }
                let stretch = matrix.x_axis.truncate().length();
                let handle = system.spawn(effect, owner, stretch, self.rolls, true, true);
                self.effects.push(handle);
                if cue.attached {
                    self.attached.push(Attached {
                        handle,
                        puppet: now.id,
                        at: at.clone(),
                    });
                }
            }
        }
        self.seen = seen;
        shakes
    }
}

#[cfg(test)]
#[path = "puppet_effects_tests.rs"]
mod tests;
