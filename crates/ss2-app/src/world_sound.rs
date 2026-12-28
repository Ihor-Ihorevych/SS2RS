//! The sounds of what happens in a level that no sound entity and no animation event names (roadmap T06-030):
//! what a flying projectile and its burst sound like, what a pellet's hit sounds like, and what breaks.
//!
//! * A **projectile** plays two events of its **model's sound scheme**, the same names as its particle effects:
//!   `Flying` as a sound that follows it (looped when the scheme says so, as nearly all do: T06-069) and `Explosion` where it bursts, each heard as far as the projectile's
//!   parameter file says (`ss2_game::combat_fx_data::projectile_sounds`).
//! * A **pellet** plays `BulletHit` of the sound scheme of the material it meets ([`ContactAudio`]), at most
//!   [`IMPACTS_PER_FRAME`] of one frame's.
//! * A **puppet that explodes** plays `Explode` of its model's scheme and the sounds of its model's destruction
//!   configuration; a **prop phase that breaks** plays its destruction sounds and, of its model's scheme, [`DESTRUCTION_EVENT`]: all
//!   that is heard of a barrel (T06-069). The original cuts the second short on a prop that a spawner made, as it is taken away at
//!   once; here it is heard (a **stand-in**).
//! * A **thrown piece** (debris) whose model's scheme has a `Flying` event sounds as a source that follows it for as long as it is in
//!   the air (T09-908: of the shipped game's pieces the vending machine's can has one); it ends as the piece lands or is gone.
//! * A **spawn effect** plays its sound where the enemy is about to appear; one that a projectile carries
//!   (an egg, a blob of vomit) is heard bursting where the enemy appears, as its flight is not modelled.
//!
//! Presentation only: it reads the gameplay's events (`ss2_game::combat_fx`, `ss2_game::world_sounds`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, Spatial, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_format_mat::{SchemeRef, SoundScheme};
use ss2_format_mdl::{DestructionConfig, DestructionSound};
use ss2_game::combat_fx::{
    CombatFx, PROP_LAND_EVENT, ProjectileBurst, ProjectileSource, ProjectileView, Surface,
    SurfaceImpact,
};
use ss2_game::combat_fx_data::{
    self, BULLET_HIT_EVENT, EXPLOSION_EVENT, ProjectileSounds, SoundRange, TRAIL_EVENT,
};
use ss2_game::debris::Piece;
use ss2_game::projectile::ProjectileId;
use ss2_game::weapon_contact::WeaponContact;
use ss2_game::world_sounds::WorldSound;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::{SoundRng, vary_pitch};
use crate::model_sounds::{Alternative, event_alternatives, event_silence, model_scheme};
use crate::puppet_render::resolve_model_path;
use crate::weapon_loops::{ContactAudio, pick};

/// `msr_fBulletHotSpot` and `msr_fBulletFallOff` of the global parameters' material sound ranges.
const BULLET_RANGE: (f32, f32) = (1.0, 30.0);
/// `msr_fDustHotSpot` and `msr_fDustFallOff`: the range of a material's `Dust`, what a prop's landing and a
/// projectile of that effect type play.
const DUST_RANGE: (f32, f32) = (1.0, 20.0);
/// The range of [`ss2_game::world_sounds::SPAWN_SOUND`]: a simple effect's own.
const SPAWN_RANGE: SoundRange = SoundRange {
    hot_spot: 10.0,
    fall_off: 100.0,
};
/// The range of a puppet's cry when it explodes (`psr_fPuppetSounds*`).
const PUPPET_RANGE: SoundRange = SoundRange {
    hot_spot: 10.0,
    fall_off: 150.0,
};
/// The most pellet impacts heard of one frame (a shotgun's pellets land together). **Chosen.**
const IMPACTS_PER_FRAME: usize = 3;
/// The most flying loops at once: a bound, as [`BURST_VOICES`] (it was 12, and the thirteenth rocket flew without a sound however
/// near it was). **Chosen.**
const MAX_FLYING: usize = 48;
/// The most thrown pieces that sound as they fly at once (T09-908). A bound. **Chosen.**
const MAX_FLYING_PIECES: usize = 16;
/// How far a flying piece is heard: the global defaults of a projectile's flying sound (`FLYING_RANGE` of
/// `combat_fx_data`). The range of a piece's own source was not read: a **stand-in**.
const PIECE_RANGE: SoundRange = SoundRange {
    hot_spot: 1.0,
    fall_off: 30.0,
};
/// The most explosions, and the most breaking sounds, at once; a further one cuts the oldest. Only a bound: which of them are
/// heard in a big fight is the mixer's choice, by loudness (T06-069; it was 10, taken in turn, so that a row of far explosions cut
/// a near one). **Chosen.**
const BURST_VOICES: usize = 48;
/// How long a sound that is cut off fades out.
const CUT: Duration = Duration::from_millis(15);
/// The event of a puppet model's scheme played as it explodes (`DoExplode`).
const EXPLODE_EVENT: &str = "Explode";
/// The event of a prop's or a placed model's scheme played as it breaks (`ExecuteDestruction`).
pub(crate) const DESTRUCTION_EVENT: &str = "Destruction";
/// `ggp_fDestructionSoundHotSpot` and `ggp_fDestructionSoundFallOff` of the global parameters: how far that is heard.
const DESTRUCTION_RANGE: SoundRange = SoundRange {
    hot_spot: 5.0,
    fall_off: 75.0,
};

/// What one event may play, with the sounds asked of the bank.
pub(crate) type Choices = Vec<(SoundId, Alternative)>;

/// Models' sound schemes and their events, each read once.
#[derive(Default)]
pub(crate) struct SchemeBook {
    schemes: BTreeMap<String, Option<SchemeRef<SoundScheme>>>,
    events: BTreeMap<(String, String), Choices>,
    /// The weight of each event's empty slots.
    silences: BTreeMap<(String, String), u32>,
}

impl SchemeBook {
    /// The weight of `event`'s empty slots: how often it plays nothing.
    pub(crate) fn silence(&mut self, vfs: &dyn Vfs, model: &str, event: &str) -> u32 {
        let key = (model.to_ascii_lowercase(), event.to_owned());
        if let Some(&silent) = self.silences.get(&key) {
            return silent;
        }
        let silent = self
            .schemes
            .entry(key.0.clone())
            .or_insert_with(|| read_scheme(vfs, model))
            .as_ref()
            .map_or(0, |scheme| event_silence(vfs, scheme, event));
        self.silences.insert(key, silent);
        silent
    }

    /// [`choose`] among `event`'s slots, the empty ones included: an event plays nothing as often
    /// as its empty slots weigh (T06-004).
    pub(crate) fn draw(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        model: &str,
        event: &str,
        rng: &mut SoundRng,
    ) -> Option<(SoundId, PlayParams)> {
        let silent = self.silence(vfs, model, event);
        choose_or_silence(self.choices(audio, vfs, model, event), silent, rng)
            .map(|(sound, _, params)| (sound, params))
    }

    /// [`Self::draw`] for a source whose owner keeps its voice and ends it: the sound loops when the scheme says so.
    pub(crate) fn draw_source(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        model: &str,
        event: &str,
        rng: &mut SoundRng,
    ) -> Option<(SoundId, PlayParams)> {
        let silent = self.silence(vfs, model, event);
        choose_or_silence(self.choices(audio, vfs, model, event), silent, rng).map(
            |(sound, looped, mut params)| {
                params.looped = looped;
                (sound, params)
            },
        )
    }

    /// A test says what `event` of `model` plays, instead of a file.
    #[cfg(test)]
    pub(crate) fn teach(
        &mut self,
        audio: &mut dyn Audio,
        model: &str,
        event: &str,
        alternatives: &[Alternative],
    ) {
        let key = (model.to_ascii_lowercase(), event.to_owned());
        self.silences.insert(key.clone(), 0);
        let choices = alternatives
            .iter()
            .map(|a| (audio.resources().sound(&a.path), a.clone()))
            .collect();
        self.events.insert(key, choices);
    }

    /// Whether `event` of `model` was read already ([`Self::choices`]): [`Self::draw`] then opens no file.
    pub(crate) fn is_ready(&self, model: &str, event: &str) -> bool {
        self.events
            .contains_key(&(model.to_ascii_lowercase(), event.to_owned()))
    }

    /// Whether the model file `model` has a sound scheme that is there: one inside the file, or a file that
    /// exists (some of the players' models name one that was never shipped).
    pub(crate) fn speaks(&mut self, vfs: &dyn Vfs, model: &str) -> bool {
        let scheme = self
            .schemes
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| read_scheme(vfs, model));
        match scheme {
            Some(SchemeRef::Embedded(_)) => true,
            Some(SchemeRef::External(path)) => {
                VfsPath::new(path).is_ok_and(|path| vfs.exists(&path))
            }
            Some(SchemeRef::None) | None => false,
        }
    }

    /// Whether the sound scheme of the model file `model` has a sound for `event`; asks the bank for nothing.
    pub(crate) fn has(&mut self, vfs: &dyn Vfs, model: &str, event: &str) -> bool {
        self.schemes
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| read_scheme(vfs, model))
            .as_ref()
            .is_some_and(|scheme| !event_alternatives(vfs, scheme, event).is_empty())
    }

    /// The alternatives of `event` in the sound scheme of the model file `model`.
    pub(crate) fn choices(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        model: &str,
        event: &str,
    ) -> &Choices {
        let key = (model.to_ascii_lowercase(), event.to_owned());
        if !self.events.contains_key(&key) {
            // Asked for ahead, all of it is there: `draw` wants the empty slots too.
            self.silence(vfs, model, event);
            let scheme = self
                .schemes
                .entry(key.0.clone())
                .or_insert_with(|| read_scheme(vfs, model));
            let resolved = scheme.as_ref().map_or_else(Vec::new, |scheme| {
                event_alternatives(vfs, scheme, event)
                    .into_iter()
                    .map(|a| (audio.resources().sound(&a.path), a))
                    .collect()
            });
            self.events.insert(key.clone(), resolved);
        }
        &self.events[&key]
    }
}

fn read_scheme(vfs: &dyn Vfs, model: &str) -> Option<SchemeRef<SoundScheme>> {
    let bytes = vfs.read(&VfsPath::new(model).ok()?).ok()?;
    model_scheme(&bytes)
        .map_err(|why| tracing::warn!("sound scheme of {model}: {why}"))
        .ok()
}

/// One of `choices` by weight as what to play, with the alternative's volume and varied pitch.
pub(crate) fn choose(choices: &Choices, rng: &mut SoundRng) -> Option<(SoundId, PlayParams)> {
    choose_or_silence(choices, 0, rng).map(|(sound, _, params)| (sound, params))
}

/// [`choose`] with `silent` as the weight of playing nothing, and whether the scheme says that the sound loops (how to play it
/// does not: most who ask do not end what they start).
fn choose_or_silence(
    choices: &Choices,
    silent: u32,
    rng: &mut SoundRng,
) -> Option<(SoundId, bool, PlayParams)> {
    let roll = rng.next_f32();
    let u = rng.next_f32();
    let voiced: u32 = choices.iter().map(|(_, a)| a.weight).sum();
    let at = roll * (voiced + silent) as f32;
    if at >= voiced as f32 {
        return None;
    }
    let (sound, alt) = pick(choices, at / voiced as f32)?;
    Some((*sound, alt.looped, alt.params(u)))
}

/// What a burst raises of the surface it met: its projectile's `surface_event` of the level's material
/// (`samSpawnEffectForMaterial` spawns the sound with the particles). The only event a projectile names is
/// `Dust`; a hit on a puppet or a model raises none, as for the particles.
fn dust_of(burst: &ProjectileBurst, surface_event: &str) -> Option<WeaponContact> {
    let contact = burst.contact.filter(|c| c.collider.is_none())?;
    (surface_event == PROP_LAND_EVENT).then_some(WeaponContact {
        event: PROP_LAND_EVENT,
        impact: SurfaceImpact {
            surface: Surface::World(contact.material),
            point: contact.point,
            normal: contact.normal,
            direction: burst.direction,
        },
    })
}

/// The distances a source's hot spot and fall-off stand for: full volume to the first, silent from the second. The
/// original's source keeps its fall-off past its hot spot, so a fall-off at or below it is a hard edge at the hot spot
/// (by 1% here, a stand-in for the original's small constant). `None` when both are zero: the sound is not placed.
pub(crate) fn source_range(hot_spot: f32, fall_off: f32) -> Option<(f32, f32)> {
    if !(hot_spot > 0.0 || fall_off > 0.0) {
        return None;
    }
    let min = hot_spot.max(0.01);
    Some((min, fall_off.max(min * 1.01)))
}

/// `params` placed at `position` over `range` ([`source_range`]).
pub(crate) fn placed(mut params: PlayParams, position: Vec3, range: SoundRange) -> PlayParams {
    if position.is_finite()
        && let Some((min, max)) = source_range(range.hot_spot, range.fall_off)
    {
        params.spatial = Some(Spatial {
            position,
            velocity: Vec3::ZERO,
            min_distance: min,
            max_distance: max,
            front_blend: false,
        });
    }
    params
}

/// So many voices at once: a further sound cuts the oldest of those still playing.
pub(crate) struct Voices {
    /// Oldest first.
    playing: Vec<VoiceId>,
    most: usize,
}

impl Voices {
    pub(crate) fn new(count: usize) -> Self {
        Self {
            playing: Vec::new(),
            most: count.max(1),
        }
    }

    /// Gives back the voice that started.
    pub(crate) fn play(
        &mut self,
        audio: &mut dyn Audio,
        sound: SoundId,
        params: &PlayParams,
    ) -> Option<VoiceId> {
        // What has ended, or was too quiet to be mixed, takes no place.
        self.playing.retain(|voice| audio.is_playing(*voice));
        while self.playing.len() >= self.most {
            audio.stop(self.playing.remove(0), CUT);
        }
        match audio.play(sound, params) {
            Ok(voice) => {
                self.playing.push(voice);
                Some(voice)
            }
            Err(why) => {
                tracing::warn!("sound not played: {why}");
                None
            }
        }
    }

    /// How many voices are playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.playing
            .iter()
            .filter(|v| audio.is_playing(**v))
            .count()
    }
}

/// A model's destruction sounds, with the sounds asked of the bank.
type Destruction = Vec<(SoundId, DestructionSound)>;

/// `sounds` asked of the bank.
fn destruction_sounds(audio: &mut dyn Audio, sounds: Vec<DestructionSound>) -> Destruction {
    sounds
        .into_iter()
        .map(|s| (audio.resources().sound(&s.sound), s))
        .collect()
}

/// What a thrown piece in the air sounds like (T09-908, T09-911).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PieceSound {
    /// Its flying loop.
    Voice(VoiceId),
    /// Nothing, and it is not asked again: its model has no flying sound, or none was asked for ahead, or it did not start.
    Quiet,
    /// Every voice was taken when it came: it is tried again each frame, the oldest first, until one is free.
    Waiting,
}

/// The sounds of the fights and the breakage of the level being played.
pub(crate) struct FightAudio {
    book: SchemeBook,
    /// What each projectile file sounds like; `None` until [`Self::prepare`].
    projectiles: Option<BTreeMap<ProjectileSource, ProjectileSounds>>,
    /// What each projectile that carries spawnees sounds like (`None`: unreadable).
    carriers: BTreeMap<String, Option<ProjectileSounds>>,
    /// The flying loop of each live projectile (`None`: it has none).
    flying: BTreeMap<ProjectileId, Option<VoiceId>>,
    /// The flying loop of each thrown piece that is in the air, by [`Piece::id`].
    pieces: BTreeMap<u64, PieceSound>,
    impacts: ContactAudio,
    bursts: Voices,
    breaks: Voices,
    spawns: Voices,
    destruction: BTreeMap<String, Destruction>,
    /// The model of each kind of puppet, by parameter file.
    models: BTreeMap<String, Option<String>>,
    rng: SoundRng,
}

impl FightAudio {
    /// Another game in the same level (T02-049): what was read is kept, nothing sounds.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            projectiles: self.projectiles,
            carriers: self.carriers,
            destruction: self.destruction,
            models: self.models,
            impacts: self.impacts.begun_anew(),
            ..Self::new(Vec::new())
        }
    }

    /// For a level whose static materials are `materials`.
    pub(crate) fn new(materials: Vec<String>) -> Self {
        Self {
            book: SchemeBook::default(),
            projectiles: None,
            carriers: BTreeMap::new(),
            flying: BTreeMap::new(),
            pieces: BTreeMap::new(),
            impacts: ContactAudio::with_range(materials, BULLET_RANGE),
            bursts: Voices::new(BURST_VOICES),
            breaks: Voices::new(BURST_VOICES),
            spawns: Voices::new(BURST_VOICES),
            destruction: BTreeMap::new(),
            models: BTreeMap::new(),
            rng: SoundRng::new(0xF16_0030),
        }
    }

    /// Read what the projectiles sound like and ask the bank for it and for the level's bullet
    /// hits, so they are there by the first shot.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        if self.projectiles.is_some() {
            return;
        }
        let mut table = BTreeMap::new();
        for path in combat_fx_data::projectile_files(vfs) {
            match combat_fx_data::projectile_sounds(vfs, &path) {
                Ok(sounds) => {
                    for event in [TRAIL_EVENT, EXPLOSION_EVENT] {
                        self.book.choices(audio, vfs, &sounds.model, event);
                    }
                    table.insert(ProjectileSource::of(&path), sounds);
                }
                Err(why) => tracing::warn!("no projectile sounds: {why}"),
            }
        }
        self.projectiles = Some(table);
        self.impacts.prepare(audio, vfs, BULLET_HIT_EVENT);
        self.impacts.prepare(audio, vfs, PROP_LAND_EVENT);
    }

    /// Ask the bank for what the models `models` play when they break, so it is there by then.
    pub(crate) fn prepare_breakables(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        models: impl IntoIterator<Item = String>,
    ) {
        let models: BTreeSet<String> = models.into_iter().collect();
        for model in models {
            self.destruction_of(audio, vfs, &model);
            self.prepare_destruction(audio, vfs, &model);
        }
    }

    /// Ask the bank for what the scheme of `model` has for its break.
    pub(crate) fn prepare_destruction(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        model: &str,
    ) {
        self.book.choices(audio, vfs, model, DESTRUCTION_EVENT);
    }

    /// [`Self::prepare_breakables`] for one model whose destruction configuration is read already (`None`: it has
    /// none).
    pub(crate) fn prepare_break(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        model: &str,
        config: Option<&DestructionConfig>,
    ) {
        self.destruction
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| {
                config.map_or_else(Vec::new, |c| destruction_sounds(audio, c.sounds.clone()))
            });
        self.prepare_destruction(audio, vfs, model);
    }

    /// Ask the bank for what a bullet that meets a model of a material sounds like, and the model as it lands (T03-109).
    pub(crate) fn prepare_surface(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        of: (&str, Option<&str>),
    ) {
        self.impacts
            .prepare_model(audio, vfs, of, &[BULLET_HIT_EVENT, PROP_LAND_EVENT]);
    }

    /// Ask the bank for what the puppets of the parameter file `params` sound like when a bullet meets them and when
    /// they explode, so it is there by then (T03-099).
    pub(crate) fn prepare_kind(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        self.impacts
            // T03-109: and what lands on them, a prop or a shot.
            .prepare_puppet(audio, vfs, params, &[BULLET_HIT_EVENT, PROP_LAND_EVENT]);
        if let Some(model) = self.model_of(vfs, params) {
            self.book.choices(audio, vfs, &model, EXPLODE_EVENT);
        }
    }

    /// The model of the puppets of the parameter file `params`, read once.
    fn model_of(&mut self, vfs: &dyn Vfs, params: &str) -> Option<String> {
        self.models
            .entry(params.to_ascii_lowercase())
            .or_insert_with(|| {
                VfsPath::new(params)
                    .ok()
                    .and_then(|p| resolve_model_path(vfs, &p))
            })
            .clone()
    }

    /// One frame of a fight: what happened (`events`) and which projectiles are in flight.
    pub(crate) fn fight(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        events: &[CombatFx],
        live: &[ProjectileView],
    ) {
        self.prepare(audio, vfs);
        self.follow(audio, vfs, live);
        let mut impacts = 0;
        for event in events {
            match event {
                CombatFx::Burst(burst) => {
                    let position = burst.contact.map_or(burst.position, |c| c.point);
                    self.burst(audio, vfs, burst.source, position);
                    let dust = self
                        .projectiles
                        .as_ref()
                        .and_then(|t| t.get(&burst.source))
                        .and_then(|s| dust_of(burst, &s.surface_event));
                    if let Some(contact) = dust {
                        self.impacts.play_within(audio, vfs, &contact, DUST_RANGE);
                    }
                }
                CombatFx::Impact(impact) if impacts < IMPACTS_PER_FRAME => {
                    impacts += 1;
                    self.impacts.play(
                        audio,
                        vfs,
                        &WeaponContact {
                            event: BULLET_HIT_EVENT,
                            impact: impact.clone(),
                        },
                    );
                }
                CombatFx::PropLand(land) => {
                    self.impacts.play_at_volume(
                        audio,
                        vfs,
                        &land.surface,
                        PROP_LAND_EVENT,
                        land.point,
                        DUST_RANGE,
                        land.strength,
                    );
                }
                CombatFx::Death(death) => {
                    let position = death.transform.w_axis.truncate();
                    let Some(model) = self.model_of(vfs, &death.params_path) else {
                        continue;
                    };
                    let cry = self
                        .book
                        .draw(audio, vfs, &model, EXPLODE_EVENT, &mut self.rng);
                    if let Some((sound, params)) = cry {
                        let params =
                            placed(params.with_priority(Priority::HIGH), position, PUPPET_RANGE);
                        self.bursts.play(audio, sound, &params);
                    }
                    self.broke(audio, vfs, &model, position);
                }
                CombatFx::CorpseSink(sink) => {
                    let sound = audio
                        .resources()
                        .sound(ss2_game::combat_fx_data::CORPSE_DISAPPEAR_SOUND);
                    let params = placed(PlayParams::sfx(), sink.position, PUPPET_RANGE);
                    self.spawns.play(audio, sound, &params);
                }
                // A model's break sounds come as `WorldSound::Broke`.
                CombatFx::Impact(_)
                | CombatFx::Touch { .. }
                | CombatFx::Ignite { .. }
                | CombatFx::ModelFlame { .. }
                // The water's sounds are the player's own (`player_sound`).
                | CombatFx::Wade { .. }
                // The ground's step sound is the step's own (`anim_sound`, `player_sound`).
                | CombatFx::Step { .. }
                | CombatFx::Bubbles { .. }
                | CombatFx::PuppetWater(_)
                // A prop's splash has no sound in the original (T07-064).
                | CombatFx::PropSplash { .. }
                | CombatFx::Broke(_)
                // T09-215: a flung tool makes no sound of its own (stand-in, as the debris).
                | CombatFx::ToolFlew(_)
                | CombatFx::Trail(_) => {}
            }
        }
    }

    /// What the gameplay says broke or appeared.
    pub(crate) fn world(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, events: &[WorldSound]) {
        for event in events {
            match event {
                WorldSound::Broke { model, position } => {
                    self.broke(audio, vfs, model, *position);
                    let drawn = self
                        .book
                        .draw(audio, vfs, model, DESTRUCTION_EVENT, &mut self.rng);
                    if let Some((sound, params)) = drawn {
                        let params = placed(params, *position, DESTRUCTION_RANGE);
                        self.breaks.play(audio, sound, &params);
                    }
                }
                // T09-246: the click of a shot with no shots left plays where the puppet stands.
                WorldSound::Spawned { sound, position } | WorldSound::Click { sound, position } => {
                    let range = if sound == ss2_game::world_sounds::SPAWN_SOUND {
                        SPAWN_RANGE
                    } else {
                        PUPPET_RANGE
                    };
                    let sound = audio.resources().sound(sound);
                    let params = placed(PlayParams::sfx(), *position, range);
                    self.spawns.play(audio, sound, &params);
                }
                WorldSound::Delivered {
                    projectile,
                    position,
                } => self.delivered(audio, vfs, projectile, *position),
                // A character's line is its own voice's (`enemy_sound`, T09-258).
                WorldSound::Voice { .. }
                | WorldSound::PickedUp { .. }
                | WorldSound::OtherPickup { .. }
                | WorldSound::OtherPlayer { .. }
                | WorldSound::Player { .. }
                | WorldSound::Step { .. }
                | WorldSound::WaterStep { .. }
                | WorldSound::PlayerDiving { .. } => {}
            }
        }
    }

    /// Read what the projectiles that carry spawnees sound like, so it is there by then.
    pub(crate) fn prepare_carriers(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        files: impl IntoIterator<Item = String>,
    ) {
        for file in files {
            self.carrier(audio, vfs, &file);
        }
    }

    fn carrier(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        file: &str,
    ) -> Option<&ProjectileSounds> {
        if !self.carriers.contains_key(file) {
            let sounds = combat_fx_data::projectile_sounds(vfs, file)
                .map_err(|why| tracing::warn!("no spawn projectile sounds: {why}"))
                .ok();
            if let Some(sounds) = &sounds {
                for event in [TRAIL_EVENT, EXPLOSION_EVENT] {
                    self.book.choices(audio, vfs, &sounds.model, event);
                }
                // T06-037: a comet or capsule in flight loops its `Flying` sound like any
                // projectile, wherever its file lies (`Self::follow` looks it up by source).
                if let Some(table) = &mut self.projectiles {
                    table
                        .entry(ProjectileSource::of(file))
                        .or_insert_with(|| sounds.clone());
                }
            }
            self.carriers.insert(file.to_owned(), sounds);
        }
        self.carriers.get(file)?.as_ref()
    }

    /// The burst of the projectile `file` that brought a spawnee to `position`.
    fn delivered(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, file: &str, position: Vec3) {
        let Some(sounds) = self.carrier(audio, vfs, file) else {
            return;
        };
        let (model, range) = (sounds.model.clone(), sounds.explosion);
        let choices = self.book.choices(audio, vfs, &model, EXPLOSION_EVENT);
        if let Some((sound, params)) = choose(choices, &mut self.rng) {
            self.spawns
                .play(audio, sound, &placed(params, position, range));
        }
    }

    fn burst(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        source: ProjectileSource,
        position: Vec3,
    ) {
        let Some(sounds) = self.projectiles.as_ref().and_then(|t| t.get(&source)) else {
            return;
        };
        let chosen = self
            .book
            .draw(audio, vfs, &sounds.model, EXPLOSION_EVENT, &mut self.rng);
        if let Some((sound, params)) = chosen {
            let params = placed(
                params.with_priority(Priority::HIGH),
                position,
                sounds.explosion,
            );
            self.bursts.play(audio, sound, &params);
        }
    }

    /// Start, move and stop the flying loops.
    fn follow(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, live: &[ProjectileView]) {
        let ids: BTreeSet<ProjectileId> = live.iter().map(|p| p.id).collect();
        self.flying.retain(|id, voice| {
            let there = ids.contains(id);
            if !there && let Some(voice) = voice {
                audio.stop(*voice, CUT);
            }
            there
        });
        for projectile in live {
            if let Some(voice) = self.flying.get(&projectile.id) {
                if let Some(voice) = voice {
                    let update = VoiceUpdate {
                        position: Some(projectile.position).filter(|p| p.is_finite()),
                        ..VoiceUpdate::default()
                    };
                    // A voice the mixer dropped is not an error worth a line.
                    let _ = audio.update_voice(*voice, &update);
                }
                continue;
            }
            let playing = self.flying.values().flatten().count();
            let sounds = self
                .projectiles
                .as_ref()
                .and_then(|t| t.get(&projectile.source));
            let mut started = None;
            if let Some(sounds) = sounds
                && playing < MAX_FLYING
            {
                // Looped when the scheme says so: a rocket's is, a grenade's is the one sound of its launch.
                let drawn =
                    self.book
                        .draw_source(audio, vfs, &sounds.model, TRAIL_EVENT, &mut self.rng);
                if let Some((sound, params)) = drawn {
                    let params = placed(params, projectile.position, sounds.flying);
                    started = audio
                        .play(sound, &params)
                        .map_err(|why| tracing::warn!("flying sound not played: {why}"))
                        .ok();
                }
            }
            self.flying.insert(projectile.id, started);
        }
    }

    /// Ask the bank for the `Flying` sound of the piece model `model`, so that it is there when the piece first flies.
    /// A piece of a model that was not asked for here stays quiet: nothing is read in play (T09-911).
    pub(crate) fn prepare_piece(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, model: &str) {
        self.book.choices(audio, vfs, model, TRAIL_EVENT);
    }

    /// Start, move and stop the sounds of thrown pieces (T09-908): a piece whose model's sound scheme has a `Flying`
    /// event sounds, as a source that follows it (a loop when the scheme says so), for as long as it is in the air.
    /// It ends where the piece lands or is gone (its time, the limit, a break, another game). At most
    /// [`MAX_FLYING_PIECES`] sound at once; a piece that comes when they all do waits, and gets the voice that frees
    /// as soon as it does, the oldest waiting first (`pieces` are oldest first, as the debris keeps them) (T09-911).
    pub(crate) fn follow_pieces(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, pieces: &[Piece]) {
        let in_air: BTreeSet<u64> = pieces
            .iter()
            .filter(|p| p.flying().is_some())
            .map(|p| p.id)
            .collect();
        let mut voiced = 0;
        self.pieces.retain(|id, sound| {
            let there = in_air.contains(id);
            match sound {
                PieceSound::Voice(voice) if !there => audio.stop(*voice, CUT),
                PieceSound::Voice(_) if there => voiced += 1,
                _ => {}
            }
            there
        });
        for piece in pieces.iter().filter(|p| in_air.contains(&p.id)) {
            match self.pieces.get(&piece.id) {
                Some(PieceSound::Voice(voice)) => {
                    let update = VoiceUpdate {
                        position: Some(piece.position).filter(|p| p.is_finite()),
                        ..VoiceUpdate::default()
                    };
                    // A voice the mixer dropped is not an error worth a line.
                    let _ = audio.update_voice(*voice, &update);
                    continue;
                }
                Some(PieceSound::Quiet) => continue,
                Some(PieceSound::Waiting) | None => {}
            }
            if voiced >= MAX_FLYING_PIECES {
                self.pieces.insert(piece.id, PieceSound::Waiting);
                continue;
            }
            // Only what was read at the level's load: a file is not opened in play for a sound (T09-911).
            let drawn = if self.book.is_ready(&piece.model, TRAIL_EVENT) {
                self.book
                    .draw_source(audio, vfs, &piece.model, TRAIL_EVENT, &mut self.rng)
            } else {
                None
            };
            let mut sound = PieceSound::Quiet;
            if let Some((sound_id, params)) = drawn {
                let params = placed(params, piece.position, PIECE_RANGE);
                match audio.play(sound_id, &params) {
                    Ok(voice) => {
                        voiced += 1;
                        sound = PieceSound::Voice(voice);
                    }
                    Err(why) => tracing::warn!("flying piece sound not played: {why}"),
                }
            }
            self.pieces.insert(piece.id, sound);
        }
    }

    fn destruction_of(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        model: &str,
    ) -> &Destruction {
        self.destruction
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| {
                let configs = VfsPath::new(model)
                    .and_then(|p| vfs.read(&p))
                    .and_then(|b| ss2_format_mdl::destruction_particles(&b));
                match configs {
                    Ok(configs) => configs
                        .into_iter()
                        .find(DestructionConfig::is_for_pc)
                        .map_or_else(Vec::new, |config| destruction_sounds(audio, config.sounds)),
                    Err(why) => {
                        tracing::warn!("no destruction sounds of {model}: {why}");
                        Vec::new()
                    }
                }
            })
    }

    /// The break sounds of the models that broke as projectiles burst
    /// ([`crate::combat_particles::CombatParticles::projectile_breaks`]).
    pub(crate) fn projectiles_broke(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        broke: &[ss2_game::debris::ModelBreak],
    ) {
        for at in broke {
            self.broke(audio, vfs, &at.model, at.position);
        }
    }

    /// The destruction sounds of `model`, at `position`: all of them, as the effects of one
    /// configuration start together.
    fn broke(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, model: &str, position: Vec3) {
        for (sound, s) in self.destruction_of(audio, vfs, model).clone() {
            let u = self.rng.next_f32();
            let params = PlayParams::sfx()
                .with_volume(s.volume.clamp(0.0, 1.0))
                .with_pitch(vary_pitch(s.pitch, s.variation, u).clamp(0.1, 4.0));
            let range = SoundRange {
                hot_spot: s.hot_spot,
                fall_off: s.fall_off,
            };
            self.breaks
                .play(audio, sound, &placed(params, position, range));
        }
    }

    /// Spawn sounds playing now.
    #[cfg(test)]
    pub(crate) fn spawning(&self, audio: &dyn Audio) -> usize {
        self.spawns.playing(audio)
    }

    /// The voice of the thrown piece `id`, if it has one.
    #[cfg(test)]
    pub(crate) fn piece_voice(&self, id: u64) -> Option<VoiceId> {
        match self.pieces.get(&id) {
            Some(PieceSound::Voice(voice)) => Some(*voice),
            _ => None,
        }
    }

    /// Thrown pieces that sound as they fly, playing now.
    #[cfg(test)]
    pub(crate) fn pieces_playing(&self, audio: &dyn Audio) -> usize {
        self.pieces
            .values()
            .filter(|s| matches!(s, PieceSound::Voice(v) if audio.is_playing(*v)))
            .count()
    }

    /// Explosions, breaking sounds, flying loops and pellet impacts playing now.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> [usize; 4] {
        [
            self.bursts.playing(audio),
            self.breaks.playing(audio),
            self.flying
                .values()
                .flatten()
                .filter(|v| audio.is_playing(**v))
                .count(),
            self.impacts.playing(audio),
        ]
    }
}

#[cfg(test)]
#[path = "world_sound_tests.rs"]
mod tests;
