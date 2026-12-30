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
//! **The effects a living puppet keeps** (T04-111, `SpawnAlliveEffects`): the model's scheme event `Alive` plays at the
//! model itself and `Alive01` to `Alive05` each at the model's attachment of that name, from the puppet's first drawn
//! frame while it lives, and they go with it ([`PuppetEffectsView::follow`] ends them when the puppet is dead, no
//! longer drawn or far away): the engine trails of dropships, saucers, hover fighters and cars, a broom, the flying
//! Kleer's wings, the Cerberus' head fire, the big spider's dust. `Alive` is stretched by the puppet's
//! `pfx_fAliveEffectStretch` ([`combat_fx_data::AliveLook`]), the others by their scheme entry's scale. **Chosen
//! here**: an attachment the model does not have plays at the model's origin; `pfx_fAliveEffectPower` is read but
//! not played by (the particle system has no power); only puppets within [`SIGHT`] start theirs and
//! [`MAX_ALIVE`] puppets keep some.
//!
//! **An effect that loops belongs to the clip that starts it** (T09-905): it begins when the clip has come to the event
//! and ends when that clip is over, whatever else its owner plays meanwhile: the exhaust smoke of the rocket launcher's
//! shot, the engine smoke of the Transformer's flight. So it follows from the clips that run
//! ([`crate::puppet_render::running`]) and not from the moment the event is passed: it is there too when a saved game or
//! a co-op guest comes into the middle of the clip, and gone with a puppet that dies, breaks or is taken away. **Chosen
//! here**: one per event of a clip, also where a looping clip would start one more a round (no shipped one does).
//!
//! **The static models' clips do the same** (T09-905): the power collectors of ChiFang crackle with electricity. Their
//! effects have the size they are authored with. They come through [`PuppetEffectsView::follow`] with their model file
//! for a parameter file.
//!
//! It follows what is drawn (`crate::puppet_render::playing`) and plays into the level's particle system.
//! **Presentation only.** **Chosen here**: which of an event's weighted alternatives plays (a counter); an effect is
//! grown by the puppet's stretch; effects farther than [`SIGHT`] from the eye are left out.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::{Mat4, Vec3};
use ss2_format_ans::{AnimEvent, Animation, EventValue};
use ss2_format_mdl::{AnimSetSource, AttachedModel, Model};
use ss2_game::combat_fx_data::{self, AliveLook, ModelEffects, Weighted};
use ss2_game::level_files::anim_set;
use ss2_game::shaker::ShakingParams;
use ss2_particles::{EffectHandle, LifeType, ParticleSystem};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};

use crate::anim_sound::{LATE, crossed, in_first_pass, passed};
use crate::muzzle::owner_of;
use crate::particles_view::{EffectFiles, load_file, load_files};
use crate::puppet_render::{Playing, Running, resolve_model_path};

/// The animation event that plays an effect of the model's scheme at a slot.
pub(crate) const EFFECT_EVENT: &str = "CSamEffectAnimEvent";
/// The animation event that shakes the view from a slot.
const SHAKE_EVENT: &str = "CSamShakeEffectAnimEvent";
/// The most effects of the puppets at once (the oldest is dropped).
const MAX_EFFECTS: usize = 96;
/// How far from the eye an effect is still started, metres. **Chosen.**
const SIGHT: f32 = 250.0;

/// The most looping effects of clips at once. **Chosen.**
const MAX_KEPT: usize = 96;

/// How many puppets keep their alive effects at once. **Chosen.**
const MAX_ALIVE: usize = 40;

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
    /// Of a looping play's first pass only (`AnimEventFlags` bit 1).
    pub(crate) first_pass_only: bool,
    /// Its effect does not end by itself: it lasts as long as the clip (T09-905).
    pub(crate) lasts: bool,
}

impl Cue {
    /// Whether it starts now: the span `from`..`mark` of pass `pass` of the animation crossed it.
    fn due(&self, from: f32, mark: f32, pass: u32) -> bool {
        crossed(self.delay, from, mark)
            && (!self.first_pass_only || in_first_pass(self.delay, from, mark, pass))
    }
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
pub(crate) fn held_slot(vfs: &dyn Vfs, path: &VfsPath, name: &str) -> Option<Mat4> {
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

/// One of the effects a living puppet keeps.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AliveCue {
    /// Where on the puppet it plays.
    pub(crate) at: SlotAt,
    /// The scheme event's alternatives.
    pub(crate) effects: Vec<Weighted>,
    /// Whether it is the event `Alive` (its stretch is the parameter file's) and not a numbered one.
    pub(crate) own_stretch: bool,
}

/// What a puppet model keeps playing while it lives.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AliveSet {
    /// How big `Alive` is.
    pub(crate) look: AliveLook,
    /// The effects, `Alive` first.
    pub(crate) cues: Vec<AliveCue>,
}

/// The alive effects of the model file `model`; `look` is its parameter file's.
pub(crate) fn alive_of(vfs: &dyn Vfs, model: &PuppetModel, look: AliveLook) -> AliveSet {
    let origin = SlotAt {
        attachment: None,
        local: Mat4::IDENTITY,
    };
    let mut cues = Vec::new();
    for name in combat_fx_data::ALIVE_EVENTS {
        let effects = match &model.effects {
            Ok(scheme) => scheme.event(vfs, name),
            Err(_) => Vec::new(),
        };
        if effects.is_empty() {
            continue;
        }
        let own_stretch = name == combat_fx_data::ALIVE_EVENTS[0];
        let at = if own_stretch {
            origin.clone()
        } else {
            slot_at(vfs, &model.model, name).unwrap_or_else(|| origin.clone())
        };
        cues.push(AliveCue {
            at,
            effects,
            own_stretch,
        });
    }
    AliveSet { look, cues }
}

/// A puppet's model file, read once for all this layer takes from it.
pub(crate) struct PuppetModel {
    path: String,
    model: Model,
    /// Its particle scheme, or why it has none.
    effects: Result<ModelEffects, String>,
}

impl PuppetModel {
    /// Read the model file `path`.
    pub(crate) fn read(vfs: &dyn Vfs, path: &str) -> Result<Self, String> {
        let bytes = read(vfs, path)?;
        Ok(Self {
            path: path.to_owned(),
            model: Model::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?,
            effects: ModelEffects::read(&bytes),
        })
    }
}

/// A model's effect events by animation name (lower case).
pub(crate) type Table = BTreeMap<String, Vec<Cue>>;

fn read(vfs: &dyn Vfs, path: &str) -> Result<Vec<u8>, String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))
}

/// Every effect event in the animations of the model file `model`.
pub(crate) fn table_of(vfs: &dyn Vfs, model: &PuppetModel) -> Result<Table, String> {
    let mut out = Table::new();
    let mut schemes: BTreeMap<String, Vec<Weighted>> = BTreeMap::new();
    for source in &model.model.anim_sets {
        let shared;
        let set = match source {
            AnimSetSource::Embedded(set) => set,
            AnimSetSource::External(path) => {
                shared = anim_set(vfs, path).map_err(|e| format!("{path}: {e}"))?;
                &*shared
            }
            AnimSetSource::Unreadable(_) | AnimSetSource::None => continue,
        };
        for animation in &set.animations {
            let cues = cues_of(animation, |name| {
                schemes
                    .entry(name.to_owned())
                    .or_insert_with(|| match &model.effects {
                        Ok(scheme) => scheme.event(vfs, name),
                        Err(e) => {
                            tracing::warn!(model = model.path, error = %e, "animation effect not read");
                            Vec::new()
                        }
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
            .or_insert_with(|| slot_at(vfs, &model.model, &cue.slot))
            .clone();
    }
    Ok(out)
}

/// What the puppets of the parameter file `params` play as they move, and while they live.
/// `params` may be the model file of a static model, which keeps nothing alive.
fn played_by(vfs: &dyn Vfs, params: &str) -> (Table, AliveSet) {
    let path = VfsPath::new(params).ok();
    if path.as_ref().and_then(|p| p.extension()) == Some("mdl") {
        let table = PuppetModel::read(vfs, params).and_then(|model| table_of(vfs, &model));
        let table = table.map_err(|e| tracing::debug!(error = %e, "model effects not read"));
        return (table.unwrap_or_default(), AliveSet::default());
    }
    let path = path.and_then(|p| resolve_model_path(vfs, &p));
    let Some(model) = path.and_then(|path| {
        PuppetModel::read(vfs, &path)
            .map_err(|e| tracing::debug!(error = %e, "puppet effects not read"))
            .ok()
    }) else {
        return Default::default();
    };
    let table = table_of(vfs, &model)
        .map_err(|e| tracing::debug!(error = %e, "puppet effects not read"))
        .unwrap_or_default();
    let look = combat_fx_data::puppet_alive_look(vfs, params);
    (table, alive_of(vfs, &model, look))
}

/// Mark the cues of `table` whose effect does not end by itself (T09-905), and whether there are any.
pub(crate) fn find_lasting(table: &mut Table, files: &mut EffectFiles, vfs: &dyn Vfs) -> bool {
    let mut any = false;
    for cue in table.values_mut().flatten() {
        cue.lasts = cue.effects.iter().any(|w| {
            load_file(files, vfs, &w.effect)
                .is_some_and(|effect| LifeType::from_raw(effect.life_type) != LifeType::Once)
        });
        any |= cue.lasts;
    }
    any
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
                    first_pass_only: event.flags & 1 != 0,
                    lasts: false,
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
            first_pass_only: event.flags & 1 != 0,
            lasts: false,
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

/// Every clip a puppet or a static model plays now ([`crate::puppet_render::running`]).
pub(crate) type ClipsOf<'a> = dyn Fn(EntityId) -> Vec<Running<'a>> + 'a;

/// Which effect of which clip of whom: the owner, the clip's name (lower case) and the event's number in it.
type KeptKey = (EntityId, String, usize);

/// A looping effect that lasts as long as the clip that started it (T09-905).
struct Kept {
    handle: EffectHandle,
    /// How far into the clip its owner was seen last.
    since: f32,
}

/// The effects one living puppet keeps.
struct Living {
    effects: Vec<Attached>,
}

/// The animation effects of the level being played.
#[derive(Default)]
pub(crate) struct PuppetEffectsView {
    /// By parameter file.
    tables: BTreeMap<String, Table>,
    /// What each parameter file's puppets keep playing while they live.
    alive: BTreeMap<String, AliveSet>,
    /// The puppets that have theirs running.
    living: BTreeMap<EntityId, Living>,
    /// The parameter files with a clip that starts a looping effect.
    lasting: BTreeSet<String>,
    /// Those that run.
    kept: BTreeMap<KeptKey, Kept>,
    /// Each animation of each puppet or static model and how far it was followed.
    seen: BTreeMap<(EntityId, String), f32>,
    /// Oldest first; `attached` ones are moved with their slot.
    effects: Vec<EffectHandle>,
    attached: Vec<Attached>,
    rolls: u64,
}

impl PuppetEffectsView {
    /// The puppets of the same level begun anew: what was read is kept, nothing plays (T02-048).
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            tables: self.tables,
            alive: self.alive,
            lasting: self.lasting,
            ..Self::default()
        }
    }

    /// Read what the puppets of the parameter file `params` play, and their effect files.
    pub(crate) fn prepare(&mut self, params: &str, files: &mut EffectFiles, vfs: &dyn Vfs) {
        if !self.tables.contains_key(params) {
            self.prepare_all(vec![params.to_owned()], files, vfs);
        }
    }

    /// [`Self::prepare`] for the parameter files `kinds`, on the threads of the load if it is one (T02-048).
    pub(crate) fn prepare_all(
        &mut self,
        mut kinds: Vec<String>,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) {
        kinds.sort_unstable();
        kinds.dedup();
        kinds.retain(|params| !self.tables.contains_key(params));
        let mut effects = BTreeSet::new();
        let read = |params: &String| played_by(vfs, params);
        in_order(&kinds, KEPT, read, |params, (table, alive)| {
            let cues = alive.cues.iter().map(|c| &c.effects);
            let cues = cues.chain(table.values().flatten().map(|c| &c.effects));
            effects.extend(cues.flatten().map(|w| w.effect.clone()));
            self.alive.insert(params.clone(), alive);
            self.tables.insert(params.clone(), table);
        });
        load_files(files, vfs, &effects);
        for params in kinds {
            let Some(table) = self.tables.get_mut(&params) else {
                continue;
            };
            if find_lasting(table, files, vfs) {
                self.lasting.insert(params);
            }
        }
    }

    /// Whether the clips of the parameter file or static model file `params` play anything.
    pub(crate) fn plays(&self, params: &str) -> bool {
        self.tables
            .get(params)
            .is_some_and(|table| !table.is_empty())
    }

    /// Play the effect events the puppets' animations have passed since the last call, and move the attached ones
    /// with their slots; `clips` tells all that the owner of a looping effect plays. The camera shakes that start now are
    /// returned: where, and the numbers.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn follow<'a>(
        &mut self,
        playing: impl Iterator<Item = Playing<'a>>,
        place: &SlotPlace<'_>,
        clips: &ClipsOf<'_>,
        eye: Vec3,
        system: &mut ParticleSystem,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) -> Vec<(Vec3, ShakingParams)> {
        let mut shakes = Vec::new();
        self.effects.retain(|h| system.instance(*h).is_some());
        self.attached
            .retain(|a| system.instance(a.handle).is_some());
        for living in self.living.values_mut() {
            living
                .effects
                .retain(|a| system.instance(a.handle).is_some());
        }
        for attached in &self.attached {
            if let Some(owner) = place(attached.puppet, &attached.at).and_then(owner_of) {
                system.set_owner(attached.handle, owner);
            }
        }
        let mut seen = BTreeMap::new();
        let mut running = BTreeSet::new();
        let mut drawn = BTreeSet::new();
        for now in playing {
            self.prepare(now.ep_path, files, vfs);
            let key = (now.id, now.clip.to_owned());
            let before = self.seen.get(&key).copied();
            let (from, mark) = passed(before, now.phase, now.looped);
            seen.insert(key, mark);
            drawn.insert(now.id);
            self.keep_alive(&now, place, eye, system, files, vfs);
            if self.lasting.contains(now.ep_path) {
                self.keep_lasting(
                    &now,
                    &clips(now.id),
                    &mut running,
                    place,
                    system,
                    files,
                    vfs,
                );
            }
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
                if cue.lasts || !cue.due(from, mark, now.pass) {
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
        // T09-905: the clip that started it is over, or its owner is no longer drawn.
        self.kept.retain(|key, kept| {
            let on = running.contains(key);
            if !on {
                system.terminate(kept.handle);
            }
            on
        });
        // A puppet no longer drawn keeps nothing.
        let gone: Vec<EntityId> = self
            .living
            .keys()
            .filter(|id| !drawn.contains(id))
            .copied()
            .collect();
        for id in gone {
            self.end_alive(id, system);
        }
        self.seen = seen;
        shakes
    }

    /// Start or move the looping effects of the `clips` the owner `now` plays, and note them in `running` (T09-905).
    #[allow(clippy::too_many_arguments)]
    fn keep_lasting(
        &mut self,
        now: &Playing<'_>,
        clips: &[Running<'_>],
        running: &mut BTreeSet<KeptKey>,
        place: &SlotPlace<'_>,
        system: &mut ParticleSystem,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) {
        let Some(table) = self.tables.get(now.ep_path) else {
            return;
        };
        for clip in clips {
            let name = clip.clip.to_ascii_lowercase();
            let cues = table.get(&name).into_iter().flatten().enumerate();
            for (index, cue) in cues.filter(|(_, cue)| cue.lasts) {
                let key = (now.id, name.clone(), index);
                let owner = || cue.at.as_ref().and_then(|at| place(now.id, at));
                // The same clip played once more is another clip: what the last one started is over.
                let again = |kept: &Kept| !clip.looped && clip.since + LATE < kept.since;
                if self.kept.get(&key).is_some_and(again)
                    && let Some(over) = self.kept.remove(&key)
                {
                    system.terminate(over.handle);
                }
                if let Some(kept) = self.kept.get_mut(&key) {
                    kept.since = clip.since;
                    if cue.attached
                        && let Some(owner) = owner().and_then(owner_of)
                    {
                        system.set_owner(kept.handle, owner);
                    }
                    running.insert(key);
                    continue;
                }
                if clip.since < cue.delay || self.kept.len() >= MAX_KEPT {
                    continue;
                }
                let Some((matrix, owner)) = owner().and_then(|m| Some((m, owner_of(m)?))) else {
                    continue;
                };
                self.rolls += 1;
                let Some(chosen) = combat_fx_data::pick(&cue.effects, self.rolls) else {
                    continue;
                };
                let Some(effect) = load_file(files, vfs, &chosen.effect) else {
                    continue;
                };
                let stretch = matrix.x_axis.truncate().length();
                let handle = system.spawn(effect, owner, stretch, self.rolls, true, false);
                let since = clip.since;
                self.kept.insert(key.clone(), Kept { handle, since });
                running.insert(key);
            }
        }
    }

    /// Start, move or end the alive effects of the puppet `now`.
    fn keep_alive(
        &mut self,
        now: &Playing<'_>,
        place: &SlotPlace<'_>,
        eye: Vec3,
        system: &mut ParticleSystem,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) {
        let distance = now.position.distance(eye);
        if self.living.contains_key(&now.id) {
            if !now.alive || distance > SIGHT * 1.5 {
                self.end_alive(now.id, system);
            } else if let Some(living) = self.living.get(&now.id) {
                for attached in &living.effects {
                    if let Some(owner) = place(now.id, &attached.at).and_then(owner_of) {
                        system.set_owner(attached.handle, owner);
                    }
                }
            }
            return;
        }
        if !now.alive || distance > SIGHT || self.living.len() >= MAX_ALIVE {
            return;
        }
        // T09-855: a model that keeps no effects takes none of the places.
        let Some(set) = self.alive.get(now.ep_path).filter(|s| !s.cues.is_empty()) else {
            return;
        };
        let mut living = Living {
            effects: Vec::new(),
        };
        for cue in &set.cues {
            let Some(matrix) = place(now.id, &cue.at) else {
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
            let own = if cue.own_stretch {
                set.look.stretch
            } else if chosen.scale.is_finite() && chosen.scale > 0.0 {
                chosen.scale
            } else {
                1.0
            };
            let stretch = matrix.x_axis.truncate().length() * own;
            let handle = system.spawn(effect, owner, stretch, self.rolls, true, false);
            living.effects.push(Attached {
                handle,
                puppet: now.id,
                at: cue.at.clone(),
            });
        }
        self.living.insert(now.id, living);
    }

    /// The puppet `id` no longer keeps its effects: they stop emitting and go once their particles have died out.
    fn end_alive(&mut self, id: EntityId, system: &mut ParticleSystem) {
        for attached in self.living.remove(&id).map_or_else(Vec::new, |l| l.effects) {
            system.terminate(attached.handle);
        }
    }
}

#[cfg(test)]
impl PuppetEffectsView {
    /// Everything that was read of the puppets, written out (T02-048).
    pub(crate) fn fingerprint(&self, out: &mut dyn std::fmt::Write) -> std::fmt::Result {
        write!(out, "{:?}", (&self.tables, &self.alive))
    }
}

#[cfg(test)]
#[path = "puppet_effects_tests.rs"]
mod tests;
