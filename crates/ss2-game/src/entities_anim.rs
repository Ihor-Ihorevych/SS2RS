//! Script animation commands on static models, characters and cameras (roadmap T09-080):
//! `PlayAnim`, `PlayAnimStay`, `PlayAnimLoop`, `PlayAnimNLoops`, `PlayAnimWait`, `StopAnim` and
//! `StopAllAnims` on `CStaticModelEntity`, `PlayAnim`, `PlayAnimLoop`, `PlayAnimWait` and `StopAnim`
//! on the legged and aircraft characters, `PlayAnimWait`, `Stop`, `EnableUserBreak` and
//! `DisableUserBreak` on `SCameraEntity`.
//!
//! Read from `Sam2Game.dll`'s `CStaticModelEntity`, `CPuppetEntity` and `CCameraEntity` and
//! `Engine.dll`'s animation length function (the decompiled tree was consulted, nothing copied),
//! checked against `docs/re/door-mover-rules.md` section 8 (the latent-slot rules the movers
//! already follow). The animation **lengths** are data the app gives the world at level load
//! ([`GameplayWorld::resolve_animation_lengths`], `crate::model_clips`), never read mid-tick; a
//! static model embedded in the world file gets its clips as the level spawns.
//!
//! A target known only as the script runs (`GetLastSpawned`, `GetRiderOnSeat`) needs nothing of
//! its own in the retail data: it is a character, whose clips are kept by parameter file for the
//! placed ones, the spawners' templates and the mounts alike, or a camera, and no spawner copies a
//! static model (T09-108's census of the shipped levels).
//!
//! ## What a command does
//!
//! A script names a clip of the model **directly** (no animation scheme: the scheme is only used by
//! the behaviours' ids and the entity's initial animation, `crate::model_clips`). A clip lasts
//! `(last frame - first frame + 1) / fps`; a clip the model does not have lasts 0 s.
//!
//! * **Static model.** `PlayAnim` plays once and `PlayAnimStay` once holding the last frame,
//!   `PlayAnimLoop` loops, each starting a fresh state and replacing a clip of the same name; none
//!   waits and none touches the entity's pending think. `PlayAnimWait(id, fade, offset)`
//!   plays once and is latent: the wait lasts `length - offset - 0.2` s (the engine's own fixed
//!   0.2 s trim, whatever the fade argument), scheduled as the entity's one pending think, so a
//!   later `PlayAnim` does not cancel it and a later `PlayAnimWait` replaces it (the script that
//!   waited first is ended by the new `BeginLatent`). `PlayAnimNLoops(id, n)` loops and is
//!   latent as well: the pending think is the end of its own clip `n` lengths later (it ends the
//!   latent slot and removes the clip); a count of -1 loops for ever and does not wait. `StopAnim(id)` removes one clip, `StopAllAnims` all of them; neither touches the
//!   think.
//! * **Character.** A character that is gone (`alive` false) ignores every command. `PlayAnim` and `PlayAnimLoop` play on the macro layer (one clip at a time: the
//!   layer is cleared first); `PlayAnimWait(id, blend, offset)` plays once and waits `length -
//!   offset - L` s, `L` being the puppet's own default animation lerp time (`.ep`
//!   `pbp_fDefaultAnimationLerpTime`, 0.2 s when absent or negative), and only when that is
//!   positive. `StopAnim` clears the layer. A character has **one latent slot** for its clips,
//!   swings and patrols (`entities_patrol`): the command that takes it ends the earlier wait, and
//!   what ends later of the earlier command ends nothing (T09-863). **Stand-in:** a patrol goes on
//!   under a clip or a swing, while the original's brain leaves it for them.
//! * **Camera.** `PlayAnimWait(id)` (the camera's own animation name when omitted) enters the
//!   playing state, one step later looks the clip up in the camera's own animation set and
//!   schedules the end that length later; the end returns the camera to idle, raises the event
//!   `AnimationFinished` (sent to the camera) and ends the latent slot. `Stop` on a playing camera
//!   does the same at once. `EnableUserBreak` and `DisableUserBreak` set a flag. **Not here:**
//!   switching the view to the camera, the letterbox and the skip (T09-024).
//!
//! ## Where this differs from the original (and why)
//!
//! A `PlayAnimWait` whose wait would be 0 or less (a missing clip, a clip shorter than the trim,
//! a character that is gone) begins no latent slot, as in the original: the script goes on at
//! once and an earlier waiter keeps waiting; such waits are counted. The differences:
//!
//! * A model whose clips were never resolved (the entity was not named by a script the static
//!   walk could follow, or its model cannot be read) waits the 3 s placeholder the movers use;
//!   counted ([`GameplayWorld::animation_report`]).
//! * A wait on an entity destroyed meanwhile still ends on time: its think outlives it here. What
//!   the original does then was not read; this is our choice, as a wait must always end.
//! * `AttackMelee` with nothing to swing still takes the slot and ends at once; the original
//!   probably begins none.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::crew::{KEPT, has_helpers, in_order};
use ss2_format_ans::Animation;
use ss2_format_mdl::AnimSetSource;
use ss2_sim::{EntityId, Record, SpawnReport, ThinkQueue, Transform, due_tick_after};
use ss2_vfs::Vfs;

use super::{GameplayWorld, MemberKey, TRIGGER_TICK_HZ};
use crate::camera_shot::{CameraDefaults, CameraShot, sample_camera};
use crate::combat_fx_data::SoundRange;
use crate::macros::{ActionOutcome, MacroValue};
use crate::model_clips::{ModelClips, SetCache};
use crate::triggers::GameEvent;

/// `SetNextThink`'s "next step" delay.
const THINK_HOP: f32 = 0.00001;
/// The fixed 0.2 s a static model's `PlayAnimWait` takes off its wait.
const WAIT_TRIM: f32 = 0.2;
/// The puppet's default animation lerp time when its parameters give none.
const DEFAULT_LERP: f32 = 0.2;
/// The wait of an animation whose model's clips are not known (the movers' placeholder).
pub const UNRESOLVED_ANIM_SECONDS: f32 = crate::mechanisms::DEFAULT_MOVER_ANIM_LEN;

/// The end of a static model's or a character's wait (or of an `NLoops` clip).
const THINK_END: u32 = 1;
/// A camera entered the playing state: look its clip up.
const THINK_CAMERA_START: u32 = 2;
/// A camera's clip is over.
const THINK_CAMERA_END: u32 = 3;

/// The event a camera raises when it leaves the playing state.
const EVENT_CAMERA_FINISHED: &str = "AnimationFinished";
/// The event a user break raises (`UserBreak1`/`UserBreak2`; the original raises two events, only
/// this one is named in the scripts' data).
const EVENT_CAMERA_USER_BREAK: &str = "UserBreak";

const STATIC_MODEL_CLASS: &str = "CStaticModelEntity";
const CAMERA_CLASS: &str = "SCameraEntity";

/// How a script-started clip plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MacroAnimMode {
    /// `PlayAnim`: once.
    Once,
    /// `PlayAnimStay`: once, holding the last frame.
    Stay,
    /// `PlayAnimLoop` and `PlayAnimNLoops`: looping.
    Loop,
}

/// One clip a script started on a static model or a character.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MacroAnimation {
    /// The clip's name, as the script gave it (the model's own spelling when known).
    pub clip: String,
    /// How it plays.
    pub mode: MacroAnimMode,
    /// `PlayAnimNLoops`' count.
    pub loops: Option<f32>,
    /// `PlayAnimWait`'s start offset, seconds into the clip.
    pub offset: f32,
    /// The clip's length when the model's clips are known (`None`: unknown or not a clip of it).
    pub seconds: Option<f32>,
    /// The macro clock tick it started at.
    pub started_tick: u64,
    /// How fast it plays: 1 at its own pace (every script clip); a ride's gun clip goes faster to
    /// fit its shot period (T09-233, [`crate::rides::GunPass::speed`]).
    pub speed: f32,
}

/// A camera's state (`CameraState`: 1 idle, 2 playing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CameraState {
    /// Not playing.
    Idle,
    /// Playing its animation.
    Playing,
}

/// The world's current camera (see [`GameplayWorld::current_camera`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurrentCamera {
    /// The camera entity.
    pub entity: EntityId,
    /// The macro tick its clip started at: `GameplayWorld::macro_tick_seconds` of it is the
    /// clip's time 0.
    pub started_tick: u64,
    /// Whether the clip it plays is one of its animations (else it shows nothing: the clip
    /// "can't be found" in the original and the camera plays out its wait).
    pub clip_known: bool,
    /// Whether a user break stops it (`EnableUserBreak`).
    pub user_break: bool,
}

/// What [`GameplayWorld::resolve_animation_lengths`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AnimationLengths {
    /// Static models some script starts an animation on.
    pub targeted: usize,
    /// Of those, models whose clips were read.
    pub resolved: usize,
    /// Of those, models that could not be read (no path in the record, or the file does not read).
    pub unreadable: usize,
}

/// One animation command a script issues (a census row, [`GameplayWorld::animation_census`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationUse {
    /// The command (`PlayAnimWait`, ...).
    pub command: String,
    /// What the target is: `"static model"`, `"character"`, `"camera"` or `"other"`.
    pub kind: &'static str,
    /// The model file of a static model, the parameter file of a character, empty for a camera.
    pub model: String,
    /// The clip the script names, when it is a literal.
    pub clip: Option<String>,
    /// Whether the target's model clips are known.
    pub models_known: bool,
    /// The clip's length when the model has it.
    pub seconds: Option<f32>,
}

/// How the animation commands fared so far (a diagnostic for the data-gated campaign count).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AnimationReport {
    /// Waits and plays whose clip length came from the model.
    pub known: usize,
    /// Plays of a clip the (resolved) model does not have.
    pub missing_clip: usize,
    /// Plays on an entity whose model's clips were never resolved (the 3 s placeholder).
    pub unresolved: usize,
    /// Waits with nothing to wait for (too short, no clip, gone): the script went straight on.
    pub instant_waits: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Camera {
    /// `SCameraProperties.1`: the animation played when a script names none.
    default_clip: String,
    /// The camera's own clips and their lengths, when its animation set was read.
    clips: Option<Vec<(String, f32)>>,
    state: CameraState,
    /// The clip the current play asked for.
    asked: String,
    user_break: bool,
    /// The camera's own animations (T09-107), sampled by [`GameplayWorld::camera_shot`].
    animations: Arc<[Animation]>,
    /// What the shot falls back to and how the path is composed.
    defaults: CameraDefaults,
    /// The macro tick the current play started its clip at (`MovingStarted`), and which of
    /// `animations` it plays.
    started_tick: u64,
    playing_clip: Option<usize>,
    /// `en_bLastCameraInterrupted`: a user break cut the last play short.
    interrupted: bool,
}

/// The state of the animation commands in one [`GameplayWorld`].
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct MacroAnims {
    pub(super) clock: u64,
    thinks: ThinkQueue,
    /// Slots ended by commands since the runtime last asked.
    ended: Vec<EntityId>,
    /// Every static model entity and the model file its record names.
    static_models: BTreeMap<EntityId, Option<String>>,
    /// Each static model's authored animation term, played on boot.
    static_auto_start: BTreeMap<EntityId, String>,
    /// How far each one's animation sounds are heard (`ep_fSoundHotSpot`, `ep_fSoundFallOff`).
    static_ranges: BTreeMap<EntityId, SoundRange>,
    static_clips: BTreeMap<EntityId, Arc<ModelClips>>,
    /// Each character kind's model clips and default lerp time, by parameter file.
    pub(super) puppet_clips: BTreeMap<String, (Arc<ModelClips>, f32)>,
    /// How each character kind's upper body bends, by parameter file (T09-871); read again with the files, not saved.
    #[serde(skip)]
    pub(super) puppet_spines: BTreeMap<String, Arc<crate::spine_look::LookParams>>,
    playing: BTreeMap<EntityId, Vec<MacroAnimation>>,
    /// `en_idLatentAnim`: the clip the pending think removes when it fires.
    latent_clip: BTreeMap<EntityId, String>,
    cameras: BTreeMap<EntityId, Camera>,
    /// The world's current camera (`CWorldInfoEntity`'s handle): set when a camera starts playing,
    /// cleared when that camera stops.
    current_camera: Option<EntityId>,
    report: AnimationReport,
    /// What the last [`GameplayWorld::resolve_animation_lengths`] did.
    lengths: AnimationLengths,
    /// T08-077: the entities whose clips changed since the level's authored loops started (what a co-op host tells).
    touched: BTreeSet<EntityId>,
    /// T08-077, replica: the host's clips each entity was last given (name and host start tick).
    #[serde(skip)]
    replica_told: BTreeMap<EntityId, Vec<(String, u32)>>,
    /// T08-077, replica: the part of a tick its clock is ahead.
    #[serde(skip)]
    replica_part: f32,
    /// T08-174, replica: the clips of entities that are not here yet, each with the clock when they were told.
    #[serde(skip)]
    pub(super) replica_waiting: Vec<(u64, super::NetClips)>,
}

impl MacroAnims {
    /// Another command took character `id`'s one latent slot over (T09-863): the end of its clip
    /// ends no wait any more.
    pub(super) fn forget_wait(&mut self, id: EntityId) {
        self.thinks.clear(id);
        self.ended.retain(|&e| e != id);
    }
}

/// How long a play lasts, as far as the world knows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Length {
    /// The model's own length.
    Known(f32),
    /// The model has no such clip (0 s).
    Missing,
    /// Nothing is known about the model's clips.
    Unresolved,
}

impl MacroAnims {
    /// Take the model clips of the freshly spawned level over the ones a save carried: a save
    /// holds the clips' lists but not the skeletons that pose the hulls of a body that follows its
    /// bones ([`ModelClips::bone_rig`]), which are read with the model. Without them such a puppet
    /// stops following its bones after a load.
    pub(super) fn adopt_clips(&mut self, fresh: &Self) {
        for (params, clips) in &fresh.puppet_clips {
            self.puppet_clips.insert(params.clone(), clips.clone());
        }
        self.puppet_spines.clone_from(&fresh.puppet_spines);
        for (id, clips) in &fresh.static_clips {
            self.static_clips.insert(*id, Arc::clone(clips));
        }
    }
}

impl GameplayWorld {
    /// Remember the static models and cameras just spawned. Called by [`Self::spawn_records`].
    pub(super) fn collect_macro_anims(&mut self, records: &[Record], report: &SpawnReport) {
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            match record.class.as_str() {
                STATIC_MODEL_CLASS => {
                    let path = match record.find(&MemberKey::named("CStaticModelProperties", "1")) {
                        Some(ss2_sim::RecordValue::File(p) | ss2_sim::RecordValue::Text(p))
                            if !p.is_empty() =>
                        {
                            Some(p.clone())
                        }
                        _ => None,
                    };
                    self.anims.static_models.insert(id, path);
                    if let Some(ss2_sim::RecordValue::Text(term)) =
                        record.find(&MemberKey::named("CStaticModelProperties", "8"))
                        && !term.is_empty()
                    {
                        self.anims.static_auto_start.insert(id, term.clone());
                    }
                    let number = |n: &str, default: f32| match record
                        .find(&MemberKey::named("CStaticModelProperties", n))
                    {
                        Some(ss2_sim::RecordValue::Float(v)) if v.is_finite() => *v as f32,
                        Some(ss2_sim::RecordValue::Int(v)) => *v as f32,
                        _ => default,
                    };
                    self.anims.static_ranges.insert(
                        id,
                        SoundRange {
                            hot_spot: number("ep_fSoundHotSpot", 10.0),
                            fall_off: number("ep_fSoundFallOff", 50.0),
                        },
                    );
                }
                CAMERA_CLASS => {
                    let default_clip =
                        match record.find(&MemberKey::named("SCameraProperties", "1")) {
                            Some(ss2_sim::RecordValue::Text(t)) => t.clone(),
                            _ => String::new(),
                        };
                    let flag = |n: &str| {
                        matches!(
                            record.find(&MemberKey::named("SCameraProperties", n)),
                            Some(ss2_sim::RecordValue::Int(v)) if *v != 0
                        )
                    };
                    let number = |n: &str, default: f32| match record
                        .find(&MemberKey::named("SCameraProperties", n))
                    {
                        Some(ss2_sim::RecordValue::Float(v)) if v.is_finite() => *v as f32,
                        Some(ss2_sim::RecordValue::Int(v)) => *v as f32,
                        _ => default,
                    };
                    let defaults = CameraDefaults {
                        placement: self
                            .model
                            .world_transform(id)
                            .unwrap_or(Transform::IDENTITY),
                        relative: flag("3"),
                        use_target: flag("6"),
                        fov: number("4", 90.0),
                        aspect: number("7", 16.0 / 9.0),
                    };
                    self.anims.cameras.insert(
                        id,
                        Camera {
                            default_clip,
                            clips: None,
                            state: CameraState::Idle,
                            asked: String::new(),
                            user_break: true,
                            animations: Arc::from(Vec::new()),
                            defaults,
                            started_tick: 0,
                            playing_clip: None,
                            interrupted: false,
                        },
                    );
                }
                _ => {}
            }
        }
    }

    /// Give each camera its own animation set's clips, read from the same world bytes
    /// (`ss2_sim::wld_records::camera_anim_sets`). Called by [`Self::spawn_level`].
    pub(super) fn collect_camera_anims(
        &mut self,
        wld: &ss2_sim::wld_records::ParsedWld<'_>,
        records: &[Record],
        report: &SpawnReport,
    ) {
        let Ok(sets) = ss2_sim::wld_records::camera_anim_sets_in(wld) else {
            return;
        };
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let (Some(id), Some(set)) = (id, sets.get(&record.id)) else {
                continue;
            };
            if let Some(camera) = self.anims.cameras.get_mut(&id) {
                camera.animations = set.animations.iter().cloned().collect();
                camera.clips = Some(
                    set.animations
                        .iter()
                        .map(|a| {
                            let frames =
                                (i64::from(a.last_frame) - i64::from(a.first_frame) + 1).max(0);
                            (a.name.clone(), frames as f32 * a.seconds_per_frame)
                        })
                        .collect(),
                );
            }
        }
    }

    /// Give the static models whose model is stored in the world itself (a reference to a
    /// `CModelConfiguration` object, not a file) the clips of its animation sets, which `sets_of`
    /// reads by object id (T09-108). Such a model with no animation set has no clips; one with a
    /// set that is not embedded too is left unresolved. Called by [`Self::spawn_level`].
    pub(super) fn collect_embedded_anims(
        &mut self,
        records: &[Record],
        report: &SpawnReport,
        sets_of: impl Fn(u32) -> Option<Vec<AnimSetSource>>,
    ) {
        let mut cache: BTreeMap<u32, Option<Arc<ModelClips>>> = BTreeMap::new();
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            if record.class != STATIC_MODEL_CLASS {
                continue;
            }
            let Some(&ss2_sim::RecordValue::Ref(Some(object))) =
                record.find(&MemberKey::named("CStaticModelProperties", "1"))
            else {
                continue;
            };
            let clips = cache
                .entry(object)
                .or_insert_with(|| ModelClips::from_embedded_sets(&sets_of(object)?).map(Arc::new));
            if let Some(clips) = clips {
                self.anims.static_clips.insert(id, Arc::clone(clips));
            }
        }
    }

    /// Read model clips for static models with an authored auto-start animation or a script
    /// animation target (the static walk of scripts in `animation_targets`) through `vfs`, so that
    /// `PlayAnimWait` and `PlayAnimNLoops` last the clip's real time. Call it **after**
    /// [`Self::resolve_macro_files`] and before the scripts boot (the first update); characters'
    /// models are read by [`Self::resolve_enemy_attacks`].
    pub fn resolve_animation_lengths(&mut self, vfs: &dyn Vfs) -> AnimationLengths {
        let mut counts = AnimationLengths::default();
        let mut cache = SetCache::default();
        let mut by_path: BTreeMap<String, Option<Arc<ModelClips>>> = BTreeMap::new();
        let targets: BTreeSet<EntityId> = self
            .animation_targets()
            .into_iter()
            .filter(|t| self.anims.static_models.contains_key(t))
            .chain(self.anims.static_auto_start.keys().copied())
            .collect();
        counts.targeted = targets.len();
        if has_helpers() {
            let models: BTreeSet<&String> = targets
                .iter()
                .filter_map(|t| self.anims.static_models.get(t)?.as_ref())
                .collect();
            let models: Vec<&String> = models.into_iter().collect();
            let read = |model: &&String| {
                let _ = ModelClips::shared(vfs, model, &mut SetCache::default());
            };
            in_order(&models, KEPT, read, |_, ()| {});
        }
        for t in targets {
            // An embedded model's clips came with the level.
            if matches!(self.anims.static_models.get(&t), Some(None))
                && self.anims.static_clips.contains_key(&t)
            {
                counts.resolved += 1;
                continue;
            }
            let Some(Some(path)) = self.anims.static_models.get(&t).cloned() else {
                counts.unreadable += 1;
                continue;
            };
            let clips = by_path
                .entry(path.clone())
                .or_insert_with(|| ModelClips::shared(vfs, &path, &mut cache))
                .clone();
            match clips {
                Some(c) => {
                    self.anims.static_clips.insert(t, c);
                    counts.resolved += 1;
                }
                None => counts.unreadable += 1,
            }
        }
        self.anims.lengths = counts;
        counts
    }

    /// Start the authored loops before the chapter's scripts run. The scripts can stop or
    /// replace these clips through the same animation queue they use for their own clips.
    pub(super) fn boot_static_animations(&mut self) {
        let clips: Vec<_> = self
            .anims
            .static_auto_start
            .iter()
            .filter_map(|(&id, term)| {
                let resolution = self.anims.static_clips.get(&id)?.resolve(term);
                let mut rng = crate::tactics::MoverRng::new(id.to_u64());
                let choice =
                    crate::model_clips::pick(&resolution.alternatives, || rng.next_unit())?;
                Some((id, choice.clip.clone(), choice.seconds?))
            })
            .collect();
        for (id, clip, seconds) in clips {
            self.start_clip(
                id,
                (clip, Length::Known(seconds)),
                MacroAnimMode::Loop,
                None,
                0.0,
            );
            // T08-077: not a change to tell: a co-op replica starts this loop on its own.
            self.anims.touched.remove(&id);
        }
    }

    /// What the last [`Self::resolve_animation_lengths`] did.
    #[must_use]
    pub fn animation_lengths_report(&self) -> AnimationLengths {
        self.anims.lengths
    }

    /// Give static model `id` its model's clips (what [`Self::resolve_animation_lengths`] does for
    /// the models scripts name; also for tests and for callers that read the models themselves).
    pub fn set_static_model_clips(&mut self, id: EntityId, clips: Arc<ModelClips>) {
        self.anims.static_clips.insert(id, clips);
    }

    /// Give every character of parameter file `params_path` its model's clips and the lerp time
    /// of its parameters (what [`Self::resolve_enemy_attacks`] does).
    pub fn set_puppet_model_clips(&mut self, params_path: &str, clips: Arc<ModelClips>, lerp: f32) {
        self.anims
            .puppet_clips
            .insert(params_path.to_string(), (clips, lerp));
    }

    /// Give camera `id` its animation's clips (`(name, seconds)`; what the world bytes give at
    /// [`Self::spawn_level`]).
    pub fn set_camera_clips(&mut self, id: EntityId, clips: Vec<(String, f32)>) {
        if let Some(camera) = self.anims.cameras.get_mut(&id) {
            camera.clips = Some(clips);
        }
    }

    /// Give camera `id` its animations (the clips' lengths follow from them): what the world
    /// bytes give at [`Self::spawn_level`] ([`Self::set_camera_clips`] sets the lengths alone).
    pub fn set_camera_animations(&mut self, id: EntityId, animations: Vec<Animation>) {
        let clips: Vec<(String, f32)> = animations
            .iter()
            .map(|a| {
                let frames = (i64::from(a.last_frame) - i64::from(a.first_frame) + 1).max(0);
                (a.name.clone(), frames as f32 * a.seconds_per_frame)
            })
            .collect();
        if let Some(camera) = self.anims.cameras.get_mut(&id) {
            camera.animations = animations.into();
            camera.clips = Some(clips);
        }
    }

    /// Start camera `id` on `clip` as a script's `PlayAnimWait` does, without the script's wait
    /// (for tests and tools that drive a camera directly). `false` when `id` is no camera. The
    /// clip starts one step later, on the next [`Self::think_triggers`].
    pub fn play_camera(&mut self, id: EntityId, clip: &str) -> bool {
        if !self.anims.cameras.contains_key(&id) {
            return false;
        }
        self.camera_command(id, "PlayAnimWait", &[MacroValue::Str(clip.to_string())]);
        true
    }

    /// `EnableUserBreak`/`DisableUserBreak` of camera `id`, directly.
    pub fn set_camera_user_break(&mut self, id: EntityId, enabled: bool) {
        if let Some(camera) = self.anims.cameras.get_mut(&id) {
            camera.user_break = enabled;
        }
    }

    // ---- the clock ------------------------------------------------------------------------

    /// The runtime reached `tick`: run the thinks due by then; returns the latent slots they (and
    /// the commands since the last call) ended.
    pub(super) fn anim_advance(&mut self, tick: u64) -> Vec<EntityId> {
        self.anims.clock = tick;
        while let Some(think) = self.anims.thinks.pop_due(tick) {
            let entity = think.entity;
            match think.state {
                THINK_END => {
                    // `EndLatentAnim`: the slot ends; an `NLoops` clip is removed with it.
                    if let Some(clip) = self.anims.latent_clip.remove(&entity)
                        && let Some(list) = self.anims.playing.get_mut(&entity)
                    {
                        list.retain(|a| a.clip != clip);
                        self.anims.touched.insert(entity);
                    }
                    self.anims.ended.push(entity);
                }
                THINK_CAMERA_START => self.camera_started(entity, think.due_tick),
                THINK_CAMERA_END => self.camera_stop(entity),
                _ => {}
            }
        }
        std::mem::take(&mut self.anims.ended)
    }

    fn think_in(&mut self, entity: EntityId, seconds: f32, state: u32) {
        let due = due_tick_after(self.anims.clock, seconds, TRIGGER_TICK_HZ);
        self.anims.thinks.set(entity, due, state);
    }

    // ---- the commands ---------------------------------------------------------------------

    /// The animation commands (module docs) on `targets`; `None` when the command or the class of
    /// the targets is not one of them, so the caller tries its other routes.
    pub(super) fn macro_anim_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        let all = |f: &dyn Fn(&EntityId) -> bool| targets.iter().all(f);
        let kind = if all(&|t| self.anims.static_models.contains_key(t)) {
            matches!(
                name,
                "PlayAnim"
                    | "PlayAnimStay"
                    | "PlayAnimLoop"
                    | "PlayAnimNLoops"
                    | "PlayAnimWait"
                    | "StopAnim"
                    | "StopAllAnims"
            )
            .then_some(0)
        } else if all(&|t| self.puppets.contains_key(t)) {
            matches!(
                name,
                "PlayAnim"
                    | "PlayAnimLoop"
                    | "PlayAnimWait"
                    | "StopAnim"
                    | "PlayAnimNet"
                    | "StopAnimNet"
                    | "AttackMelee"
                    | "AttackShoot"
            )
            .then_some(1)
        } else if all(&|t| self.anims.cameras.contains_key(t)) {
            matches!(
                name,
                "PlayAnimWait" | "Stop" | "EnableUserBreak" | "DisableUserBreak"
            )
            .then_some(2)
        } else {
            None
        }?;
        // A group is split per member before this (`WorldHost::each_member`).
        let mut latent = None;
        for &t in targets {
            let began = match kind {
                0 => self.static_command(t, name, args),
                1 => self.puppet_command(t, name, args),
                _ => self.camera_command(t, name, args),
            };
            if began {
                // T09-863: this wait took the slot over, so an end that belongs to the earlier one
                // (a camera stopped, a patrol) must not end it.
                self.anims.ended.retain(|&e| e != t);
                if let Some(puppet) = self.puppets.get_mut(&t) {
                    puppet.patrol.release_script();
                }
            }
            if began && latent.is_none() {
                latent = Some(t);
            }
        }
        Some(latent.map_or(ActionOutcome::Done, ActionOutcome::Latent))
    }

    /// One static model's command; whether it began a wait.
    fn static_command(&mut self, id: EntityId, name: &str, args: &[MacroValue]) -> bool {
        let clip = args.first().and_then(MacroValue::as_str).unwrap_or("");
        match name {
            "StopAnim" => {
                self.anims.touched.insert(id);
                if let Some(list) = self.anims.playing.get_mut(&id) {
                    list.retain(|a| !a.clip.eq_ignore_ascii_case(clip));
                }
                false
            }
            "StopAllAnims" => {
                self.anims.touched.insert(id);
                self.anims.playing.remove(&id);
                false
            }
            _ => {
                let (mode, wait, loops) = match name {
                    "PlayAnim" => (MacroAnimMode::Once, false, None),
                    "PlayAnimStay" => (MacroAnimMode::Stay, false, None),
                    "PlayAnimLoop" => (MacroAnimMode::Loop, false, None),
                    "PlayAnimNLoops" => (
                        MacroAnimMode::Loop,
                        false,
                        Some(args.get(1).and_then(MacroValue::number).unwrap_or(1.0) as f32),
                    ),
                    _ => (MacroAnimMode::Once, true, None),
                };
                let offset = if wait {
                    args.get(2).and_then(MacroValue::number).unwrap_or(0.0) as f32
                } else {
                    0.0
                };
                if clip.is_empty() {
                    // No animation named: nothing plays (`PlayAnimation` tests for the invalid id).
                    return wait && self.skip_wait();
                }
                let (name, length) = self.static_length(id, clip);
                self.start_clip(id, (name, length), mode, loops, offset);
                let remaining = self.length_seconds(length) - offset;
                if wait {
                    if remaining > WAIT_TRIM {
                        self.anims.latent_clip.remove(&id);
                        self.think_in(id, remaining - WAIT_TRIM, THINK_END);
                        return true;
                    }
                    return self.skip_wait();
                }
                // `PlayAnimNLoops` is latent too, with no trim and no floor: a length of 0 still
                // takes the slot and ends one step later. A count of -1 is the original's "none".
                if let Some(n) = loops.filter(|n| *n != -1.0) {
                    let clip = self
                        .anims
                        .playing
                        .get(&id)
                        .and_then(|l| l.last())
                        .map(|a| a.clip.clone());
                    if let Some(clip) = clip {
                        self.anims.latent_clip.insert(id, clip);
                    }
                    self.think_in(id, remaining * n, THINK_END);
                    return true;
                }
                false
            }
        }
    }

    /// A `PlayAnimWait` too short to be scheduled begins no latent slot: the script goes on in
    /// the same step, and the entity's think and earlier waiter are left alone (module docs).
    fn skip_wait(&mut self) -> bool {
        self.anims.report.instant_waits += 1;
        false
    }

    /// An `AttackMelee` with nothing to wait for: ends at once, taking the latent slot.
    fn finish_wait_at_once(&mut self, id: EntityId, wait: bool) -> bool {
        if !wait {
            return false;
        }
        self.anims.report.instant_waits += 1;
        self.anims.latent_clip.remove(&id);
        self.think_in(id, 0.0, THINK_END);
        true
    }

    fn static_length(&mut self, id: EntityId, clip: &str) -> (String, Length) {
        match self.anims.static_clips.get(&id) {
            Some(clips) => match clips.clip(clip) {
                Some((name, seconds, _)) => (name.to_string(), Length::Known(seconds)),
                None => (clip.to_string(), Length::Missing),
            },
            None => (clip.to_string(), Length::Unresolved),
        }
    }

    fn length_seconds(&mut self, length: Length) -> f32 {
        match length {
            Length::Known(s) => {
                self.anims.report.known += 1;
                s
            }
            Length::Missing => {
                self.anims.report.missing_clip += 1;
                0.0
            }
            Length::Unresolved => {
                self.anims.report.unresolved += 1;
                UNRESOLVED_ANIM_SECONDS
            }
        }
    }

    /// A character plays `clip` of `seconds` once over what it plays (T09-215: the draw and
    /// throw animations of its tools, a layer of their own in the original).
    pub(super) fn play_tool_clip(&mut self, id: EntityId, clip: &str, seconds: f32) {
        self.start_clip(
            id,
            (clip.to_string(), Length::Known(seconds)),
            MacroAnimMode::Once,
            None,
            0.0,
        );
    }

    fn start_clip(
        &mut self,
        id: EntityId,
        (clip, length): (String, Length),
        mode: MacroAnimMode,
        loops: Option<f32>,
        offset: f32,
    ) {
        let started_tick = self.anims.clock;
        let seconds = match length {
            Length::Known(s) => Some(s),
            _ => None,
        };
        self.anims.touched.insert(id);
        let list = self.anims.playing.entry(id).or_default();
        list.retain(|a| a.clip != clip);
        list.push(MacroAnimation {
            clip,
            mode,
            loops,
            offset,
            seconds,
            started_tick,
            speed: 1.0,
        });
    }

    /// A ride plays `clip` of its gun (T09-233): once (lasting `seconds`) or looping, at `speed`
    /// times its own pace.
    pub(super) fn play_gun_clip(
        &mut self,
        id: EntityId,
        clip: &str,
        seconds: f32,
        speed: f32,
        looped: bool,
    ) {
        let mode = if looped {
            MacroAnimMode::Loop
        } else {
            MacroAnimMode::Once
        };
        self.start_clip(
            id,
            (clip.to_string(), Length::Known(seconds)),
            mode,
            None,
            0.0,
        );
        let speed = if speed.is_finite() && speed > 0.0 {
            speed
        } else {
            1.0
        };
        if let Some(started) = self.anims.playing.get_mut(&id).and_then(|l| l.last_mut()) {
            started.speed = speed;
        }
        // T09-020e: the clip's script events (`CSamMacroEvent`), once a play: the crossbow
        // turret's `Fire` clip sends `ArrowFired`, on which `5_7_bossarena` puts the shot arrow
        // away and draws the next. A looping clip sends them in every round (T09-271): the rounds
        // are owed ahead, up to [`LOOP_ROUNDS_AHEAD_SECONDS`] of play, and the end of the shooting
        // takes back what is left ([`Self::stop_clip`]).
        let period = if seconds > 0.0 { seconds / speed } else { 0.0 };
        let events = self
            .puppets
            .get(&id)
            .and_then(|p| p.model_params())
            .and_then(|p| self.anims.puppet_clips.get(p))
            .map_or_else(Vec::new, |(clips, _)| {
                if looped {
                    looping_moments(clips, clip, speed, period)
                } else {
                    clip_moments(clips, clip, 0.0, speed, |_| true)
                }
            });
        if !events.is_empty() {
            self.owe_clip_events(id, events);
        }
    }

    /// `id` stops playing `clip` (a ride's looping gun clip once the shooting stops).
    pub(super) fn stop_clip(&mut self, id: EntityId, clip: &str) {
        self.anims.touched.insert(id);
        if let Some(list) = self.anims.playing.get_mut(&id) {
            list.retain(|a| !a.clip.eq_ignore_ascii_case(clip));
        }
        // The rounds still owed of a looping clip are not sent (T09-271).
        self.drop_owed_clip_events(id);
    }

    /// The length of `clip` of the model of puppet `id`, at its own pace, when its clips are
    /// known.
    pub(super) fn puppet_clip_seconds(&self, id: EntityId, clip: &str) -> Option<f32> {
        let params = self.puppets.get(&id)?.model_params()?;
        let (clips, _) = self.anims.puppet_clips.get(params)?;
        clips.clip(clip).map(|(_, seconds, _)| seconds)
    }

    /// The seconds into `clip` of the model of puppet `id` at which its first event of `kind`
    /// comes, when the clip has one (T09-347: the moment a disappearing puppet vanishes).
    pub(super) fn puppet_clip_event_seconds(
        &self,
        id: EntityId,
        clip: &str,
        kind: crate::model_clips::BlastKind,
    ) -> Option<f32> {
        let params = self.puppets.get(&id)?.model_params()?;
        let (clips, _) = self.anims.puppet_clips.get(params)?;
        let (clip, _) = clips.clip_info(clip)?;
        clip.blasts
            .iter()
            .find(|e| e.kind == kind)
            .map(|e| e.seconds)
    }

    /// A script's animation `command` (`PlayAnim`, `PlayAnimStay`, `PlayAnimLoop`, `StopAnim`, ...) on static model or
    /// character `id`, directly (for tests and tools). `false` when `id` takes no such command.
    pub fn script_anim_command(&mut self, id: EntityId, command: &str, clip: &str) -> bool {
        self.macro_anim_action(&[id], command, &[MacroValue::Str(clip.to_string())])
            .is_some()
    }

    /// A new spawnee `id` plays `clip`, when its model has it, and its brain waits until the clip
    /// is over less the model's blend time (`PS_SPAWNEE_RISING`, `puppet-spawning.md` section 1).
    pub(super) fn rise_spawnee(&mut self, id: EntityId, clip: &str) {
        // The name is a term of the model's animation scheme, or a clip of its own.
        let found = self.puppets.get(&id).and_then(|p| {
            let (clips, lerp) = self.anims.puppet_clips.get(p.model_params()?)?;
            let resolved = clips.resolve(clip);
            let played = resolved.alternatives.iter().find(|a| a.seconds.is_some())?;
            let lerp = if *lerp >= 0.0 { *lerp } else { DEFAULT_LERP };
            Some((played.clip.clone(), (played.seconds? - lerp).max(0.0)))
        });
        let Some((played, seconds)) = found else {
            return;
        };
        self.start_script_clip(id, &played);
        let until = self.ai_time + seconds;
        if let Some(puppet) = self.puppets.get_mut(&id) {
            puppet.rising_until = Some(until);
        }
    }

    /// Play `clip` once on character `id`'s macro layer, as a script's `PlayAnim` does.
    pub(super) fn start_script_clip(&mut self, id: EntityId, clip: &str) {
        self.puppet_command(id, "PlayAnim", &[MacroValue::Str(clip.to_string())]);
    }

    /// One character's command; whether it began a wait.
    fn puppet_command(&mut self, id: EntityId, name: &str, args: &[MacroValue]) -> bool {
        // `PlayAnimNet`/`StopAnimNet` play and stop the same layer on every machine; on the host
        // alone they are `PlayAnim` and `StopAnim`.
        let name = match name {
            "PlayAnimNet" => "PlayAnim",
            "StopAnimNet" => "StopAnim",
            other => other,
        };
        let Some(puppet) = self.puppets.get(&id) else {
            return false;
        };
        let (alive, params) = (puppet.alive, puppet.model_params().map(str::to_owned));
        // `AttackMelee` is latent too: its script waits for the swing to end.
        let wait = matches!(name, "PlayAnimWait" | "AttackMelee");
        if !alive {
            // `this[0x1c] & 1`: a character that is gone ignores every command.
            return if name == "PlayAnimWait" {
                self.skip_wait()
            } else {
                self.finish_wait_at_once(id, wait)
            };
        }
        if name == "StopAnim" {
            self.anims.touched.insert(id);
            self.anims.playing.remove(&id);
            self.owe_clip_events(id, Vec::new());
            return false;
        }
        let clip = args.first().and_then(MacroValue::as_str).unwrap_or("");
        if name == "AttackShoot" {
            // T09-194: `AttackShoot(attack, shots, _)`. The script does not wait for the series
            // (every use in the data read so far is `async`); the third argument is not read.
            let shots = args.get(1).and_then(MacroValue::number).unwrap_or(1.0) as i32;
            if let Some(puppet) = self.puppets.get_mut(&id) {
                puppet.actions.order_shot(clip, shots);
            }
            return false;
        }
        if name == "AttackMelee" {
            return self.scripted_swing(id, clip);
        }
        let (mode, offset) = match name {
            "PlayAnimLoop" => (MacroAnimMode::Loop, 0.0),
            "PlayAnimWait" => (
                MacroAnimMode::Once,
                args.get(2).and_then(MacroValue::number).unwrap_or(0.0) as f32,
            ),
            _ => (MacroAnimMode::Once, 0.0),
        };
        let known = params
            .as_deref()
            .and_then(|p| self.anims.puppet_clips.get(p).cloned());
        let (clip_name, length) = match &known {
            Some((clips, _)) => match clips.clip(clip) {
                Some((n, s, _)) => (n.to_string(), Length::Known(s)),
                None => (clip.to_string(), Length::Missing),
            },
            None => (clip.to_string(), Length::Unresolved),
        };
        let events = known.as_ref().map_or_else(Vec::new, |(clips, _)| {
            clip_moments(clips, clip, offset, 1.0, |_| true)
        });
        self.owe_clip_events(id, events);
        // The macro layer holds one clip: the layer is cleared first.
        self.anims.touched.insert(id);
        self.anims.playing.remove(&id);
        if !clip.is_empty() {
            self.start_clip(id, (clip_name, length), mode, None, offset);
        }
        if !wait {
            return false;
        }
        let lerp = known.as_ref().map_or(
            DEFAULT_LERP,
            |(_, l)| if *l >= 0.0 { *l } else { DEFAULT_LERP },
        );
        let remaining = if clip.is_empty() {
            0.0
        } else {
            self.length_seconds(length) - offset
        };
        if lerp < remaining {
            self.anims.latent_clip.remove(&id);
            self.think_in(id, remaining - lerp, THINK_END);
            true
        } else {
            self.skip_wait()
        }
    }

    /// `AttackMelee(attack)`: the character swings its melee attack of that name, and the script
    /// goes on when the swing is over (the clip less the model's blend time). Its blows land at
    /// the clip's `Melee blast` events, like those of a swing the brain chose, on whatever is
    /// within reach; a character without a foe hurts nothing (T09-198). Its clip's macro events
    /// are sent at their times, as those of any clip a script plays (T09-020f).
    fn scripted_swing(&mut self, id: EntityId, attack: &str) -> bool {
        let swing = self.puppets.get_mut(&id).and_then(|p| {
            let record = p.brain.as_ref()?.attacks.swing_named(attack)?.clone();
            let (picked, lerp) = p.actions.swing_clip(&record.animation)?;
            p.actions.set_last_melee(attack);
            Some((record, picked, lerp, p.actions.table().cloned()))
        });
        let Some((record, picked, lerp, table)) = swing else {
            return self.finish_wait_at_once(id, true);
        };
        // T09-020f: the clip's macro events are sent as those of a clip a script plays (the
        // Transformer's `Melee` sends `WallHit`, which `6_5_bossarena`'s chapter 6 waits for).
        let events = picked
            .blasts
            .iter()
            .filter(|e| e.kind == crate::model_clips::BlastKind::Macro)
            .map(|e| {
                let places = e
                    .places
                    .iter()
                    .map(|(n, p)| (n.clone(), p.position))
                    .collect();
                (e.seconds, e.id.clone(), places)
            })
            .collect();
        self.owe_clip_events(id, events);
        self.anims.playing.remove(&id);
        let remaining = picked.seconds - lerp;
        for planned in
            crate::attack_run::planned_blows(&picked, &record, remaining.max(0.0), table.as_deref())
        {
            self.owe_blow(
                planned.at,
                super::ScriptBlow {
                    attacker: id,
                    damage: planned.damage,
                    blow: planned.blow,
                },
                planned.joints,
            );
        }
        self.start_clip(
            id,
            (picked.clip, Length::Known(picked.seconds)),
            MacroAnimMode::Once,
            None,
            0.0,
        );
        if remaining <= 0.0 {
            return self.finish_wait_at_once(id, true);
        }
        self.anims.latent_clip.remove(&id);
        self.think_in(id, remaining, THINK_END);
        true
    }

    /// One camera's command; whether it began a wait.
    fn camera_command(&mut self, id: EntityId, name: &str, args: &[MacroValue]) -> bool {
        match name {
            "EnableUserBreak" | "DisableUserBreak" => {
                if let Some(c) = self.anims.cameras.get_mut(&id) {
                    c.user_break = name == "EnableUserBreak";
                }
                false
            }
            "Stop" => {
                self.camera_stop(id);
                false
            }
            _ => {
                let Some(camera) = self.anims.cameras.get_mut(&id) else {
                    return false;
                };
                let asked = args
                    .first()
                    .and_then(MacroValue::as_str)
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| camera.default_clip.clone(), str::to_string);
                camera.asked = asked;
                camera.state = CameraState::Playing;
                camera.interrupted = false;
                camera.playing_clip = None;
                // `StartMoving`: the camera registers as the world's current one at once (a
                // camera already current is replaced).
                self.anims.current_camera = Some(id);
                self.think_in(id, THINK_HOP, THINK_CAMERA_START);
                true
            }
        }
    }

    /// `MovingStarted`: the camera's clip is looked up and its end scheduled.
    fn camera_started(&mut self, id: EntityId, due_tick: u64) {
        let Some(camera) = self.anims.cameras.get(&id) else {
            return;
        };
        if camera.state != CameraState::Playing {
            return;
        }
        let clip = camera
            .animations
            .iter()
            .position(|a| a.name == camera.asked)
            .or_else(|| {
                camera
                    .animations
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(&camera.asked))
            });
        if let Some(camera) = self.anims.cameras.get_mut(&id) {
            camera.started_tick = due_tick;
            camera.playing_clip = clip;
        }
        let Some(camera) = self.anims.cameras.get(&id) else {
            return;
        };
        let length = match &camera.clips {
            Some(clips) => clips
                .iter()
                .find(|(n, _)| *n == camera.asked)
                .or_else(|| {
                    clips
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(&camera.asked))
                })
                .map_or(Length::Missing, |(_, s)| Length::Known(*s)),
            None => Length::Unresolved,
        };
        match length {
            Length::Known(s) => {
                self.anims.report.known += 1;
                let due = due_tick_after(due_tick, s, TRIGGER_TICK_HZ);
                self.anims.thinks.set(id, due, THINK_CAMERA_END);
            }
            Length::Unresolved => {
                self.anims.report.unresolved += 1;
                let due = due_tick_after(due_tick, UNRESOLVED_ANIM_SECONDS, TRIGGER_TICK_HZ);
                self.anims.thinks.set(id, due, THINK_CAMERA_END);
            }
            Length::Missing => {
                // The original leaves the camera playing forever; the script would never resume.
                self.anims.report.missing_clip += 1;
                self.anims.report.instant_waits += 1;
                self.anims.thinks.set(id, due_tick, THINK_CAMERA_END);
            }
        }
    }

    /// `SetState(idle)` of a playing camera: back to idle, the event, the latent slot ends.
    fn camera_stop(&mut self, id: EntityId) {
        let Some(camera) = self.anims.cameras.get_mut(&id) else {
            return;
        };
        if camera.state != CameraState::Playing {
            return;
        }
        camera.state = CameraState::Idle;
        camera.playing_clip = None;
        // `UnsetCamera`: only the current camera is unset.
        if self.anims.current_camera == Some(id) {
            self.anims.current_camera = None;
        }
        self.anims.thinks.clear(id);
        self.triggers.send_after(
            GameEvent::Named {
                name: EVENT_CAMERA_FINISHED.to_string(),
                object: Some(id),
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
        self.anims.ended.push(id);
    }

    /// The value-returning `PlayAnimNet(id)` of a character: plays the clip like `PlayAnim` and
    /// answers its length in seconds (0 for a clip the model lacks, the placeholder when the
    /// model is unknown). `None` for any other call or target.
    pub(super) fn macro_anim_call(
        &mut self,
        target: EntityId,
        name: &str,
        args: &[MacroValue],
    ) -> Option<MacroValue> {
        if name != "PlayAnimNet" || !self.puppets.contains_key(&target) {
            return None;
        }
        self.puppet_command(target, "PlayAnim", args);
        let clip = args.first().and_then(MacroValue::as_str).unwrap_or("");
        let params = self.puppets.get(&target)?.model_params().map(str::to_owned);
        let seconds = match params.and_then(|p| self.anims.puppet_clips.get(&p)) {
            Some((clips, _)) => clips.clip(clip).map_or(0.0, |(_, s, _)| s),
            None => UNRESOLVED_ANIM_SECONDS,
        };
        Some(MacroValue::Float(f64::from(seconds)))
    }

    /// Every animation command the pending scripts issue on a statically named target, resolved
    /// against the model clips the world holds (a diagnostic for the data-gated campaign test;
    /// only before the scripts boot, as the programs are consumed then).
    #[must_use]
    pub fn animation_census(&self) -> Vec<AnimationUse> {
        self.animation_uses()
            .into_iter()
            .map(|(target, command, clip)| {
                let model = self
                    .anims
                    .static_models
                    .get(&target)
                    .cloned()
                    .flatten()
                    .or_else(|| {
                        self.puppets
                            .get(&target)
                            .and_then(|p| p.params_path.clone())
                    })
                    .unwrap_or_default();
                let (kind, known, seconds) = if self.anims.static_models.contains_key(&target) {
                    let found = self
                        .anims
                        .static_clips
                        .get(&target)
                        .map(|c| clip.as_deref().and_then(|n| c.clip(n)).map(|(_, s, _)| s));
                    ("static model", found.is_some(), found.flatten())
                } else if let Some(puppet) = self.puppets.get(&target) {
                    let found = puppet
                        .model_params()
                        .and_then(|p| self.anims.puppet_clips.get(p))
                        .map(|(c, _)| clip.as_deref().and_then(|n| c.clip(n)).map(|(_, s, _)| s));
                    ("character", found.is_some(), found.flatten())
                } else if let Some(camera) = self.anims.cameras.get(&target) {
                    let wanted = clip.clone().unwrap_or_else(|| camera.default_clip.clone());
                    let found = camera.clips.as_ref().map(|c| {
                        c.iter()
                            .find(|(n, _)| n.eq_ignore_ascii_case(&wanted))
                            .map(|(_, s)| *s)
                    });
                    ("camera", found.is_some(), found.flatten())
                } else {
                    ("other", false, None)
                };
                AnimationUse {
                    command,
                    kind,
                    model,
                    clip,
                    models_known: known,
                    seconds,
                }
            })
            .collect()
    }

    // ---- what the rest of the game reads ---------------------------------------------------

    /// The clips scripts have started on static model or character `id` and not stopped, oldest
    /// first (a character has at most one: the macro layer).
    #[must_use]
    pub fn macro_animations(&self, id: EntityId) -> &[MacroAnimation] {
        self.anims.playing.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The static model entities and characters that have at least one script clip playing
    /// ([`Self::macro_animations`] is not empty), in id order. A renderer that poses only what a
    /// script animates walks this instead of every entity.
    pub fn script_animated(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.anims
            .playing
            .iter()
            .filter(|(_, list)| !list.is_empty())
            .map(|(&id, _)| id)
    }

    /// The model files of the static models that may be animated in this level, by an authored auto-start animation or
    /// by a script: those whose animation sounds are to be read before play.
    #[must_use]
    pub fn animated_static_models(&self) -> BTreeSet<&str> {
        self.animation_targets()
            .into_iter()
            // `PlayAnimNet` is among the uses and not among the targets.
            .chain(self.animation_uses().into_iter().map(|(id, ..)| id))
            .chain(self.anims.static_auto_start.keys().copied())
            .filter_map(|id| self.anims.static_models.get(&id)?.as_deref())
            .collect()
    }

    /// The model file of static model entity `id` and how far its animation sounds are heard.
    #[must_use]
    pub fn static_model_sound(&self, id: EntityId) -> Option<(&str, SoundRange)> {
        let model = self.anims.static_models.get(&id)?.as_deref()?;
        Some((model, *self.anims.static_ranges.get(&id)?))
    }

    /// Every static model entity with the model files it may show: the one placed, then those its broken phases put in
    /// its place (T06-069).
    pub fn static_model_files(&self) -> impl Iterator<Item = (EntityId, Vec<&str>)> + '_ {
        self.anims.static_models.iter().map(|(&id, placed)| {
            let mut files: Vec<&str> = placed.as_deref().into_iter().collect();
            if let Some(breakable) = self.static_breakable(id) {
                files.extend(breakable.models().filter(|m| Some(*m) != placed.as_deref()));
            }
            (id, files)
        })
    }

    /// The model file static model `id` shows now: the placed one or that of its broken phase; `None` when nothing is
    /// left of it, when it was taken away, and for any other entity. One that a script hides still counts (T06-069).
    #[must_use]
    pub fn static_model_now(&self, id: EntityId) -> Option<&str> {
        let placed = self.anims.static_models.get(&id)?.as_deref();
        self.model.world_transform(id).ok()?;
        match self.static_breakable(id) {
            Some(breakable) => breakable.model(),
            None => placed,
        }
    }

    /// The static model entity whose serial in the level file is `serial` (`CEntity.1`), the link
    /// from a baked placement ([`ss2_world::scene::SkinnedInstance::entity`]) to its entity.
    #[must_use]
    pub fn static_model_by_serial(&self, serial: u32) -> Option<EntityId> {
        self.flow.static_serial.get(&serial).copied()
    }

    /// The macro clock now, in seconds: what a clip's [`MacroAnimation::started_tick`] is measured
    /// against ([`Self::macro_tick_seconds`]).
    #[must_use]
    pub fn macro_clock_seconds(&self) -> f32 {
        Self::macro_tick_seconds(self.anims.clock)
    }

    /// The blend time of a character's macro clips, seconds: its parameter file's default
    /// animation lerp time (0.2 s when it gives none or its model was not read).
    #[must_use]
    pub fn macro_blend_seconds(&self, id: EntityId) -> f32 {
        self.puppets
            .get(&id)
            .and_then(|p| p.model_params())
            .and_then(|p| self.anims.puppet_clips.get(p))
            .map_or(
                DEFAULT_LERP,
                |(_, l)| if *l >= 0.0 { *l } else { DEFAULT_LERP },
            )
    }

    /// The world's current camera while it plays a clip (module `crate::camera_shot`): the view
    /// every player sees instead of their own. `None` while no camera plays.
    #[must_use]
    pub fn current_camera(&self) -> Option<CurrentCamera> {
        let id = self.anims.current_camera?;
        let camera = self.anims.cameras.get(&id)?;
        (camera.state == CameraState::Playing).then_some(CurrentCamera {
            entity: id,
            started_tick: camera.started_tick,
            clip_known: camera.playing_clip.is_some(),
            user_break: camera.user_break,
        })
    }

    /// What camera `id` shows `elapsed` seconds into the clip it plays now (`None` when it is not
    /// playing, or the clip is not one of its animations).
    #[must_use]
    pub fn camera_shot(&self, id: EntityId, elapsed: f32) -> Option<CameraShot> {
        let camera = self.anims.cameras.get(&id)?;
        if camera.state != CameraState::Playing {
            return None;
        }
        let anim = camera.animations.get(camera.playing_clip?)?;
        Some(sample_camera(anim, elapsed, &camera.defaults))
    }

    /// The clip the current play of camera `id` asked for (T08-075: what the host tells its clients). `None`
    /// unless the camera plays.
    #[must_use]
    pub fn camera_clip_name(&self, id: EntityId) -> Option<&str> {
        let camera = self.anims.cameras.get(&id)?;
        (camera.state == CameraState::Playing).then_some(camera.asked.as_str())
    }

    /// Every camera of the level and the clip it plays when a script names none, or its first (T03-109: for a tool
    /// that plays them).
    pub fn cameras(&self) -> impl Iterator<Item = (EntityId, &str)> + '_ {
        self.anims.cameras.iter().map(|(id, camera)| {
            let own = |name: &str| camera.animations.iter().any(|a| a.name == name);
            let first = camera.animations.first().map(|a| a.name.as_str());
            let clip = match first {
                Some(first) if !own(&camera.default_clip) => first,
                _ => camera.default_clip.as_str(),
            };
            (*id, clip)
        })
    }

    /// T08-075: a client shows the host's camera: camera `id` plays `clip` from its own data, from the world's
    /// macro clock now, and becomes the current camera. No script, event or end time comes with it: the host's end
    /// message stops it ([`Self::replica_camera_stop`]). `false` (and nothing shown) when this world has no such
    /// camera or the camera has no such clip.
    pub fn replica_camera_start(&mut self, id: EntityId, clip: &str) -> bool {
        let Some(camera) = self.anims.cameras.get_mut(&id) else {
            return false;
        };
        let position = camera
            .animations
            .iter()
            .position(|a| a.name == clip)
            .or_else(|| {
                camera
                    .animations
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(clip))
            });
        let Some(position) = position else {
            return false;
        };
        // T08-081: the host retells it: the play goes on, it does not start over.
        if self.anims.current_camera == Some(id)
            && camera.state == CameraState::Playing
            && camera.asked == clip
        {
            return true;
        }
        camera.asked = clip.to_string();
        camera.state = CameraState::Playing;
        camera.interrupted = false;
        camera.playing_clip = Some(position);
        camera.started_tick = self.anims.clock;
        self.anims.current_camera = Some(id);
        true
    }

    /// T08-075: the host's camera ended: whatever camera a client shows goes idle (no event, no script step). Does
    /// nothing while none is shown.
    pub fn replica_camera_stop(&mut self) {
        let Some(id) = self.anims.current_camera.take() else {
            return;
        };
        if let Some(camera) = self.anims.cameras.get_mut(&id) {
            camera.state = CameraState::Idle;
            camera.playing_clip = None;
        }
    }

    /// `UserBreak1`/`UserBreak2` of the camera: while it plays it records that the last play was
    /// interrupted and raises the event `UserBreak` (sent to the camera); when user break is
    /// enabled (`EnableUserBreak`, on at the start) it then stops at once like `Stop`. Returns
    /// whether the camera stopped. Nothing happens while the camera is idle.
    pub fn camera_user_break(&mut self, id: EntityId) -> bool {
        let Some(camera) = self.anims.cameras.get_mut(&id) else {
            return false;
        };
        if camera.state != CameraState::Playing {
            return false;
        }
        camera.interrupted = true;
        let stop = camera.user_break;
        self.triggers.send_after(
            GameEvent::Named {
                name: EVENT_CAMERA_USER_BREAK.to_string(),
                object: Some(id),
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
        if stop {
            self.camera_stop(id);
        }
        stop
    }

    /// Whether the last play of camera `id` was cut short by a user break
    /// (`LastAnimationWasInterrupted`).
    #[must_use]
    pub fn camera_was_interrupted(&self, id: EntityId) -> bool {
        self.anims.cameras.get(&id).is_some_and(|c| c.interrupted)
    }

    /// A camera's state (`None` for any other entity).
    #[must_use]
    pub fn camera_state(&self, id: EntityId) -> Option<CameraState> {
        self.anims.cameras.get(&id).map(|c| c.state)
    }

    /// Whether camera `id` lets the player cut its cutscene short (`EnableUserBreak`; on at the
    /// start).
    #[must_use]
    pub fn camera_user_break_enabled(&self, id: EntityId) -> bool {
        self.anims.cameras.get(&id).is_some_and(|c| c.user_break)
    }

    /// How the animation commands fared so far (module docs).
    #[must_use]
    pub fn animation_report(&self) -> AnimationReport {
        self.anims.report
    }

    /// The seconds a macro-clock tick count is (`started_tick`).
    #[must_use]
    pub fn macro_tick_seconds(tick: u64) -> f32 {
        tick as f32 / TRIGGER_TICK_HZ as f32
    }
}

/// The events a looping play of `clip` owes: every round's, and once those that come in the
/// first round only (`AnimEventFlags` bit 1).
fn looping_moments(
    clips: &crate::model_clips::ModelClips,
    clip: &str,
    speed: f32,
    period: f32,
) -> Vec<super::boss::ClipMoment> {
    let every = clip_moments(clips, clip, 0.0, speed, |e| !e.first_pass_only);
    let mut moments = repeat_moments(every, period);
    moments.extend(clip_moments(clips, clip, 0.0, speed, |e| e.first_pass_only));
    moments.sort_by(|a, b| a.0.total_cmp(&b.0));
    moments
}

/// The script events (`CSamMacroEvent`) of `clip` among `clips`, each when it comes in a play
/// from `offset` seconds in at `speed` times its own pace, with where the model's attachments are
/// then (model space).
/// How far ahead the rounds of a looping clip's events are owed (seconds of play).
const LOOP_ROUNDS_AHEAD_SECONDS: f32 = 120.0;

/// `moments` of one round of a clip that loops every `period` seconds, repeated for every round
/// within [`LOOP_ROUNDS_AHEAD_SECONDS`] (at most 400): a looping clip sends its events each time
/// it comes round (T09-271). A `period` that is not positive keeps the first round only.
fn repeat_moments(
    moments: Vec<super::boss::ClipMoment>,
    period: f32,
) -> Vec<super::boss::ClipMoment> {
    if moments.is_empty() || !period.is_finite() || period <= 0.0 {
        return moments;
    }
    let rounds = ((LOOP_ROUNDS_AHEAD_SECONDS / period) as usize).clamp(1, 400);
    (0..rounds)
        .flat_map(|k| {
            let shift = period * k as f32;
            moments
                .iter()
                .map(move |(t, name, places)| (t + shift, name.clone(), places.clone()))
        })
        .collect()
}

fn clip_moments(
    clips: &crate::model_clips::ModelClips,
    clip: &str,
    offset: f32,
    speed: f32,
    keep: impl Fn(&crate::model_clips::BlastEvent) -> bool,
) -> Vec<super::boss::ClipMoment> {
    clips.clip_info(clip).map_or_else(Vec::new, |(c, _)| {
        c.blasts
            .iter()
            .filter(|e| e.kind == crate::model_clips::BlastKind::Macro && keep(e))
            .map(|e| {
                let places = e
                    .places
                    .iter()
                    .map(|(n, p)| (n.clone(), p.position))
                    .collect();
                ((e.seconds - offset).max(0.0) / speed, e.id.clone(), places)
            })
            .collect()
    })
}

impl GameplayWorld {
    /// How many parts of `puppet`'s mechanism carry hulls, how many of them hang on a bone its upper body bends,
    /// and how far the middle of a hull moves, metres, when the upper body is bent to its limit sideways and
    /// upwards (T09-871); `None` for one without a spine file or hulls on bones. What the scenario tool tells.
    #[cfg(test)]
    pub(crate) fn spine_hulls(
        &self,
        puppet: &crate::entities::PuppetRuntime,
    ) -> Option<(usize, usize, f32, f32)> {
        use crate::spine_look::Aiming;
        let params = puppet.model_params()?;
        let rig = self.anims.puppet_clips.get(params)?.0.bone_rig()?;
        let spine = self.anims.puppet_spines.get(params)?;
        let shift = |bend: (f32, f32)| {
            let parts = rig.parts(&[], Some((spine, Aiming { model: 0.0, bend })));
            puppet
                .solids
                .iter()
                .filter_map(|s| {
                    let moved = parts.iter().find(|m| m.part == s.part)?;
                    let to = moved.moved.transform_point3(s.centre);
                    Some(to.distance(s.centre) * puppet.puppet_stretch())
                })
                .fold(0.0, f32::max)
        };
        let (h, v) = (spine.limits.max_heading, spine.limits.max_pitch);
        Some((
            rig.hulled_count(),
            rig.parts_on_spine(spine),
            shift((h, 0.0)),
            shift((0.0, v)),
        ))
    }

    /// T09-450: every living puppet whose hulls follow its bones takes the pose its own clips
    /// give ([`PuppetRuntime::follow_bones`]); called once a tick after the puppets have
    /// thought.
    pub(super) fn follow_bones(&mut self, dt: f32) {
        let macro_now = self.macro_clock_seconds();
        let (puppets, anims) = (&mut self.puppets, &self.anims);
        for puppet in puppets.values_mut().filter(|p| p.present() && p.alive) {
            // Every one's: a guest is told how long it has been at it (T08-151).
            let mut clock = std::mem::take(&mut puppet.action_clock);
            clock.advance(puppet.deed().map(|(clip, play)| (clip, play.serial)), dt);
            puppet.action_clock = clock;
            if !puppet.body.is_some_and(|b| b.bones_move_hulls) {
                continue;
            }
            let Some(rig) = puppet
                .model_params()
                .and_then(|p| anims.puppet_clips.get(p))
                .and_then(|(clips, _)| clips.bone_rig())
            else {
                continue;
            };
            let scripts = anims
                .playing
                .get(&puppet.entity)
                .map_or(&[][..], Vec::as_slice);
            let spine = puppet
                .model_params()
                .and_then(|p| anims.puppet_spines.get(p));
            puppet.follow_bones(rig, spine.map(|s| &**s), scripts, macro_now);
        }
    }
}

#[path = "entities_anim_net.rs"]
pub mod net;

#[cfg(test)]
#[path = "entities_anim_tests.rs"]
mod tests;
