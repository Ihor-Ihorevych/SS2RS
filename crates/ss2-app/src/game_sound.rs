//! The game's sounds, played by the app (roadmap T06-024): the sound entities a level places, and the player's weapon.
//!
//! The simulation never touches a sound device. It keeps the *state* of its sound entities and a queue of the commands scripts gave them
//! (`ss2_game::entities::GameplayWorld::{static_sounds, take_static_sound_commands}`); the app drains that every frame and plays it through
//! the one [`Audio`] it owns (`ss2_audio::GameAudio` behind `dyn Audio`).
//!
//! **Static sound entities** ([`LevelSounds`], from `docs/re/worldcontent-sound-media.md` section 1 and the original's own state functions):
//! * `PlayOnce` plays the entity's sound once from the start (again, if it is already playing: the entity has one sound source, a new play
//!   replaces the old); `PlayOnceWait(fade_in, fade_out)` plays it once with its volume ramped up over the first `fade_in` seconds and down
//!   over the last `fade_out` (`min(elapsed / fade_in, remaining / fade_out, 1)` times the volume; the script waits in the simulation, which is
//!   given the sound's length by [`resolve_sound_lengths`]); `PlayLooping` plays it in a loop; `Stop` stops it; `StopLooping` lets the loop that is playing finish and then stops.
//! * An entity with **autoplay** starts by itself at a random time within its `delay` seconds of the boot, looping when its flags say (bit 0).
//!   A script command to an autoplay entity is refused by the game (it never reaches here).
//! * Each play sets the entity's volume (0 to 1) and its pitch with the random variation the original's `sndCalcPitch` gives ([`vary_pitch`]).
//! * The sound is **positional**: at the entity's place, full volume to its hot spot, silent beyond its fall-off (the mixer's linear curve: the
//!   original's is open, T06-003), panned by the listener the app sets from the camera every frame.
//! * The entity's `SndFlags` (T06-066): without bit 1 (value 2) the sound is flat (no place, no distance); with bit 2 (value 4) it comes
//!   from straight ahead inside the hot spot and turns to its real side, and its cone comes in, over the first third of the way to the
//!   fall-off; bit 3 (value 8) puts it on the music slider. A sound with a cone is re-levelled as the listener moves.
//!
//! **The weapon** ([`WeaponAudio`]): a shot plays the sounds of the weapon's Fire animation (`crate::model_sounds`) at the animation event's time
//! after the shot, one alternative by weight, with its volume and pitch. The original's weapon entity has **four sound sources it takes in turn**,
//! and a source plays one sound at a time, so a fifth sound in quick succession cuts the oldest off: the same here. The weapon is the player's own,
//! so the sound is not placed (not panned). Its "Reload" and "Boring" animations are heard the same way, from the weapon entering that state;
//! a weapon being put down drops what its hand still had to play.

use std::collections::BTreeMap;
use std::time::Duration;

use std::sync::Arc;

use ss2_audio::bank::SoundStatus;
use ss2_audio::mixer::front_blend_amount;
use ss2_audio::{GameAudio, MusicSlot};
use ss2_audio_api::{
    Audio, Bus, Listener, PlayParams, Priority, SoundId, Spatial, VoiceId, VoiceUpdate,
};
use ss2_core::math::Vec3;
use ss2_core::settings::Settings;
use ss2_game::combat_fx::{CombatFx, ProjectileView, Surface, SurfaceImpact};
use ss2_game::entities::{GameplayWorld, Speaker};
use ss2_game::entities::{StaticSoundCommand, StaticSoundSetup};
use ss2_game::music::MusicType;
use ss2_game::play::PlaySession;
use ss2_game::weapon_contact::{BEAM_EVENT, SAW_EVENT};
use ss2_game::weapon_state::{WeaponEvent, WeaponState};
use ss2_game::weapon_switch::{Hand, InventoryEvent};
use ss2_game::world_sounds::WorldSound;
use ss2_platform::system_ui::answer_input;
use ss2_render_api::Camera;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use crate::anim_sound::AnimAudio;
use crate::burning_sound::BurningAudio;
use crate::door_sound::DoorAudio;
use crate::enemy_sound::EnemyAudio;
use crate::minigun_sound::MinigunAudio;
use crate::model_sounds::{Alternative, WeaponClip, weapon_cues};
use crate::other_guns::OtherGuns;
use crate::player_sound::PlayerAudio;
use crate::puppet_loops::PuppetLoops;
use crate::puppet_render::Playing;
use crate::scenery_sound::SceneryAudio;
use crate::speech_sound::SpeechAudio;
use crate::weapon_loops::{BeamAudio, ChargeAudio, ContactAudio, SawAudio};
use crate::world_sound::{FightAudio, source_range};

/// How long a sound that is cut off by another on its source fades out.
const CUT: Duration = Duration::from_millis(15);
/// How long before the end of its round a loop that was told to stop is stopped, seconds.
const LOOP_END_MARGIN: f32 = 0.05;
/// The weapon entity's number of sound sources.
const WEAPON_SOURCES: usize = 4;

/// The ears from the camera (`ss2_game::play::PlaySession::camera`).
pub(crate) fn listener_from(camera: &Camera) -> Listener {
    Listener {
        position: camera.position,
        velocity: Vec3::ZERO,
        forward: camera.forward(),
        up: camera.up(),
    }
}

/// A small deterministic generator for the random choices of sound (start times, alternatives, pitch). Sound is not part of the simulation, so
/// this is not its random stream; it is deterministic only so that a test can predict it.
#[derive(Clone, Debug)]
pub(crate) struct SoundRng(u32);

impl SoundRng {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed | 1)
    }

    /// The next number, from 0 up to but not including 1.
    pub(crate) fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        // 24 bits fit an f32 exactly.
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// The original's random pitch (`sndCalcPitch`): `u` in `0..1` makes an offset `x` in `-variation..variation`; a negative one divides the pitch
/// by `1 - x`, the rest multiply it by `1 + x`, so an octave down and up are equally likely. No variation is the pitch itself.
pub(crate) fn vary_pitch(pitch: f32, variation: f32, u: f32) -> f32 {
    if variation <= 0.0 {
        return pitch;
    }
    let x = (2.0 * u - 1.0) * variation;
    if x < 0.0 {
        pitch / (1.0 - x)
    } else {
        pitch * (1.0 + x)
    }
}

// ---- the level's sound entities ----------------------------------------------------------------------------------------------------------

struct Emitter {
    setup: StaticSoundSetup,
    sound: SoundId,
    /// The voice of the last play (it may have ended).
    voice: Option<VoiceId>,
    /// Whether that play loops.
    looping: bool,
    /// The pitch that play was given, its random part in: it takes `length / pitch` seconds.
    pitch: f32,
    /// The clock when it started.
    started: f64,
    /// An autoplay start still to come.
    start_at: Option<f64>,
    /// A `StopLooping` still to come: the end of the loop that was playing.
    stop_at: Option<f64>,
    /// The fades of a `PlayOnceWait` that is playing: (fade in, fade out, the sound's length).
    fade: Option<(f32, f32, f32)>,
}

/// The sound entities of the level being played: registered when it loads, dropped when it ends.
pub(crate) struct LevelSounds {
    emitters: Vec<Emitter>,
    by_entity: BTreeMap<EntityId, usize>,
    /// Seconds in the level, `f64` as the frames of hours add up (T09-922).
    clock: f64,
    rng: SoundRng,
    /// Where the ears are, for the cones.
    listener: Vec3,
}

impl LevelSounds {
    /// Resolve every sound entity's sound (the bank loads them in the background) and schedule the autoplay ones.
    pub(crate) fn register(audio: &mut dyn Audio, setups: &[StaticSoundSetup]) -> Self {
        let mut rng = SoundRng::new(0x5EED_0001);
        let mut emitters = Vec::with_capacity(setups.len());
        let mut by_entity = BTreeMap::new();
        for setup in setups {
            let sound = audio.resources().sound(&setup.sound);
            let start_at = (setup.autoplay).then(|| f64::from(setup.delay * rng.next_f32()));
            by_entity.insert(setup.entity, emitters.len());
            emitters.push(Emitter {
                setup: setup.clone(),
                sound,
                voice: None,
                looping: false,
                pitch: 1.0,
                started: 0.0,
                start_at,
                stop_at: None,
                fade: None,
            });
        }
        Self {
            emitters,
            by_entity,
            clock: 0.0,
            rng,
            listener: Vec3::ZERO,
        }
    }

    /// No sound entities (there is no sound system).
    pub(crate) fn empty() -> Self {
        Self {
            emitters: Vec::new(),
            by_entity: BTreeMap::new(),
            clock: 0.0,
            rng: SoundRng::new(1),
            listener: Vec3::ZERO,
        }
    }

    /// How many sound entities there are.
    pub(crate) fn len(&self) -> usize {
        self.emitters.len()
    }

    /// How many of them have a voice that is playing now.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.emitters
            .iter()
            .filter(|e| e.voice.is_some_and(|v| audio.is_playing(v)))
            .count()
    }

    /// Where the ears are now. Call before [`Self::update`].
    pub(crate) fn hear(&mut self, listener: Vec3) {
        self.listener = listener;
    }

    /// One frame: apply the commands scripts gave, start the autoplay sounds that are due, end the loops that were told to finish.
    /// `length_of` gives a sound's length in seconds when it is loaded (for `StopLooping`).
    pub(crate) fn update(
        &mut self,
        audio: &mut dyn Audio,
        commands: &[StaticSoundCommand],
        length_of: &dyn Fn(SoundId) -> Option<f32>,
        dt: f32,
    ) {
        self.clock += f64::from(dt.max(0.0));
        for command in commands {
            let (StaticSoundCommand::PlayOnce(entity)
            | StaticSoundCommand::PlayOnceWait(entity, ..)
            | StaticSoundCommand::PlayLooping(entity)
            | StaticSoundCommand::Stop(entity)
            | StaticSoundCommand::StopLooping(entity)) = *command;
            let Some(&i) = self.by_entity.get(&entity) else {
                continue;
            };
            match *command {
                StaticSoundCommand::PlayOnce(_) => {
                    self.start(audio, i, false);
                    // `StatePlayOnce` stops it after the file's length, whatever the pitch: a lowered one is cut.
                    // An effect entity's sound plays out.
                    let e = &mut self.emitters[i];
                    if e.pitch < 1.0 && !e.setup.of_effect {
                        e.stop_at = length_of(e.sound)
                            .filter(|l| *l > 0.0)
                            .map(|l| self.clock + f64::from(l));
                    }
                }
                StaticSoundCommand::PlayOnceWait(_, fade_in, fade_out) => {
                    self.start(audio, i, false);
                    let pitch = self.emitters[i].pitch;
                    let length = length_of(self.emitters[i].sound)
                        .map(|l| l / pitch)
                        .filter(|l| *l > 0.0);
                    // Without the length the fade-out cannot be placed: only the fade-in is done.
                    self.emitters[i].fade = Some((
                        fade_in,
                        if length.is_some() { fade_out } else { 0.0 },
                        length.unwrap_or(0.0),
                    ));
                }
                StaticSoundCommand::PlayLooping(_) => self.start(audio, i, true),
                StaticSoundCommand::Stop(_) => {
                    // Also the auto start still to come (T10-045: a load replays the stops).
                    self.emitters[i].start_at = None;
                    self.stop(audio, i);
                }
                StaticSoundCommand::StopLooping(_) => {
                    let e = &mut self.emitters[i];
                    if e.looping && e.voice.is_some_and(|v| audio.is_playing(v)) {
                        // The loop that is playing finishes, then it stops: just short of the next multiple of the
                        // time one round takes at its pitch, so that no next round is heard to start.
                        match length_of(e.sound).map(|l| l / e.pitch).filter(|l| *l > 0.0) {
                            Some(length) => {
                                let into = (self.clock - e.started).max(0.0) as f32;
                                let rest = length - into % length - LOOP_END_MARGIN;
                                e.stop_at = Some(self.clock + f64::from(rest.max(0.0)));
                            }
                            None => self.stop(audio, i),
                        }
                    }
                }
            }
        }
        for i in 0..self.emitters.len() {
            self.apply_volume(audio, i);
            if self.emitters[i].start_at.is_some_and(|t| t <= self.clock) {
                self.emitters[i].start_at = None;
                let looping = self.emitters[i].setup.loops();
                self.start(audio, i, looping);
            }
            if self.emitters[i].stop_at.is_some_and(|t| t <= self.clock) {
                self.stop(audio, i);
            }
        }
    }

    /// T09-692: a sound entity that hangs under something that moves (a lift, a machine, a prop)
    /// is heard from where it is now: `at` gives an entity's live world position, and a voice that
    /// plays is moved to it (a voice started later takes it from the setup, which follows too).
    /// A sound whose position did not change by more than a centimetre costs nothing.
    pub(crate) fn follow(&mut self, audio: &mut dyn Audio, at: &dyn Fn(EntityId) -> Option<Vec3>) {
        for e in &mut self.emitters {
            let Some(now) = at(e.setup.entity).filter(|p| p.is_finite()) else {
                continue;
            };
            if now.distance_squared(e.setup.position) < 1e-4 {
                continue;
            }
            e.setup.position = now;
            // A flat voice has no place to move.
            if let Some(voice) = e.voice.filter(|_| e.setup.flags & 2 != 0) {
                let update = VoiceUpdate {
                    position: Some(now),
                    ..VoiceUpdate::default()
                };
                // A voice that has just ended is not an error worth a line.
                let _ = audio.update_voice(voice, &update);
            }
        }
    }

    /// The volume of a playing voice at this moment, for one that changes: a `PlayOnceWait` (the entity's volume times
    /// `min(elapsed / fade_in, remaining / fade_out, 1)`) and a sound with a cone.
    fn apply_volume(&mut self, audio: &mut dyn Audio, i: usize) {
        let listener = self.listener;
        let e = &mut self.emitters[i];
        let cone = e.setup.cone.is_some() && e.setup.flags & 2 != 0;
        let Some(voice) = e.voice.filter(|_| cone || e.fade.is_some()) else {
            return;
        };
        if !audio.is_playing(voice) {
            e.fade = None;
            return;
        }
        let mut ramp = 1.0f32;
        if let Some((fade_in, fade_out, length)) = e.fade {
            let elapsed = (self.clock - e.started).max(0.0) as f32;
            if fade_in > 0.0 {
                ramp = ramp.min(elapsed / fade_in);
            }
            if fade_out > 0.0 {
                ramp = ramp.min((length - elapsed).max(0.0) / fade_out);
            }
        }
        let volume = (ramp.clamp(0.0, 1.0) * e.setup.volume).clamp(0.0, 1.0);
        let update = VoiceUpdate {
            volume: Some(heard_volume(&e.setup, listener, volume)),
            ..VoiceUpdate::default()
        };
        // A voice that has just ended is not an error worth a line.
        let _ = audio.update_voice(voice, &update);
    }

    fn start(&mut self, audio: &mut dyn Audio, i: usize, looping: bool) {
        let params = self.emitter_params(i, looping);
        let e = &mut self.emitters[i];
        e.fade = None;
        if let Some(old) = e.voice.take() {
            audio.stop(old, CUT);
        }
        e.looping = looping;
        e.pitch = params.pitch;
        e.started = self.clock;
        e.stop_at = None;
        match audio.play(e.sound, &params) {
            Ok(voice) => e.voice = Some(voice),
            Err(why) => tracing::warn!(entity = ?e.setup.entity, "sound entity not played: {why}"),
        }
    }

    fn stop(&mut self, audio: &mut dyn Audio, i: usize) {
        let e = &mut self.emitters[i];
        if let Some(voice) = e.voice.take() {
            audio.stop(voice, Duration::ZERO);
        }
        e.looping = false;
        e.stop_at = None;
        e.fade = None;
    }

    fn emitter_params(&mut self, i: usize, looping: bool) -> PlayParams {
        let u = self.rng.next_f32();
        let s = &self.emitters[i].setup;
        let mut params = PlayParams::sfx()
            .with_volume(heard_volume(s, self.listener, s.volume))
            .on_bus(if s.flags & 8 != 0 {
                Bus::Music
            } else {
                Bus::Sfx
            })
            .with_pitch(vary_pitch(s.pitch, s.pitch_random, u).clamp(0.1, 4.0))
            .with_priority(if looping {
                Priority::LOW
            } else {
                Priority::NORMAL
            });
        params.looped = looping;
        if s.flags & 2 != 0
            && s.position.is_finite()
            && let Some((min, max)) = source_range(s.hot_spot, s.fall_off)
        {
            params.spatial = Some(Spatial {
                position: s.position,
                velocity: Vec3::ZERO,
                min_distance: min,
                max_distance: max,
                front_blend: s.flags & 4 != 0,
            });
        }
        params
    }
}

/// `volume` as the cone of `s` lets it be heard at `listener`. With flag 4 the cone comes in as the direction does: not at all
/// inside the hot spot, wholly from a third of the way to the fall-off.
fn heard_volume(s: &StaticSoundSetup, listener: Vec3, volume: f32) -> f32 {
    let Some(cone) = s.cone.filter(|_| s.flags & 2 != 0) else {
        return volume;
    };
    let coned = cone.volume(s.position, listener, volume);
    if s.flags & 4 == 0 {
        return coned;
    }
    let (hot_spot, fall_off) = source_range(s.hot_spot, s.fall_off).unwrap_or_default();
    let share = front_blend_amount(s.position.distance(listener), hot_spot, fall_off);
    volume + (coned - volume) * share
}

/// Tell the simulation how long each static sound entity's sound is, from the sound files' headers (T09-081): what `PlayOnceWait` waits for and
/// `PlayOnce` ends after. Reads each distinct file once through `vfs`; a file that cannot be read or has no known length leaves the entity at
/// "unknown" (the simulation then ends the wait at once). No audio device is involved. Returns how many entities were given a length.
pub(crate) fn resolve_sound_lengths(session: &mut PlaySession, vfs: &dyn Vfs) -> usize {
    let setups: Vec<(EntityId, String)> = session
        .gameplay()
        .static_sounds()
        .iter()
        .map(|s| (s.entity, s.sound.clone()))
        .collect();
    let mut by_path: BTreeMap<String, Option<f32>> = BTreeMap::new();
    let mut given = 0;
    for (entity, path) in setups {
        let length = *by_path.entry(path.clone()).or_insert_with(|| {
            let bytes = ss2_vfs::VfsPath::new(&path)
                .ok()
                .and_then(|p| vfs.read(&p).ok())?;
            let info = ss2_audio::decode::probe(&bytes).ok()?;
            let frames = info.frames?;
            (info.rate > 0).then(|| frames as f32 / info.rate as f32)
        });
        if let Some(length) = length {
            session
                .gameplay_mut()
                .set_static_sound_length(entity, length);
            given += 1;
        }
    }
    given
}

// ---- the player's weapon -----------------------------------------------------------------------------------------------------------------

struct ResolvedCue {
    delay: f32,
    /// The length of the animation it is in.
    length: f32,
    alternatives: Vec<(SoundId, Alternative)>,
}

struct Delayed {
    hand: usize,
    /// The animation it is in: another one that starts ends it.
    clip: WeaponClip,
    left: f32,
    /// How long until it comes again, for the idle animation, which goes round.
    again: Option<f32>,
    sound: SoundId,
    params: PlayParams,
}

/// The sounds of the player's weapons: loaded from each weapon's model the first time it is wanted.
pub(crate) struct WeaponAudio {
    weapons: BTreeMap<(u16, WeaponClip), Vec<ResolvedCue>>,
    /// The sources of the right hand's weapon, then of the left's (each its own entity, T09-037).
    sources: [Option<VoiceId>; 2 * WEAPON_SOURCES],
    next_source: [usize; 2],
    delayed: Vec<Delayed>,
    rng: SoundRng,
    /// The sniper's zoom sound (T09-015m).
    zoom: ZoomSound,
}

/// The sniper's "Zoom" sound: started once when the zoom has run to its end and cut when the zoom goes
/// (`CSniperWeaponEntity::OnStep`); the sounds are the "Zoom" event of the rifle's model scheme, read the first time.
#[derive(Default)]
struct ZoomSound {
    /// The alternatives of the event, once read (an empty list when the scheme has none).
    sounds: Option<Vec<(SoundId, Alternative)>>,
    full: bool,
    voice: Option<VoiceId>,
}

impl WeaponAudio {
    /// Another game in the same level (T02-049): what was read is kept, nothing sounds.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            weapons: self.weapons,
            zoom: ZoomSound {
                sounds: self.zoom.sounds,
                ..ZoomSound::default()
            },
            ..Self::new()
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            weapons: BTreeMap::new(),
            sources: [None; 2 * WEAPON_SOURCES],
            next_source: [0; 2],
            delayed: Vec::new(),
            rng: SoundRng::new(0xA11CE_u32),
            zoom: ZoomSound::default(),
        }
    }

    /// The sniper's zoom is at its end (`full`) or is not: the rising edge starts the zoom sound, the falling one cuts it.
    pub(crate) fn sniper_zoom(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, full: bool) {
        if full == self.zoom.full {
            return;
        }
        self.zoom.full = full;
        if !full {
            if let Some(voice) = self.zoom.voice.take() {
                audio.stop(voice, CUT);
            }
            return;
        }
        self.prepare_zoom(audio, vfs);
        let sounds = self.zoom.sounds.get_or_insert_default();
        let total: u32 = sounds.iter().map(|(_, a)| a.weight).sum();
        let mut roll = self.rng.next_f32() * total as f32;
        let Some(mut chosen) = sounds.first() else {
            return;
        };
        for alt in sounds.iter() {
            chosen = alt;
            if roll < alt.1.weight as f32 {
                break;
            }
            roll -= alt.1.weight as f32;
        }
        let (sound, alt) = chosen;
        let u = self.rng.next_f32();
        let mut params = alt.params(u).with_priority(Priority::HIGH);
        // T06-069: the scheme loops it, for as long as the zoom is held.
        params.looped = alt.looped;
        match audio.play(*sound, &params) {
            Ok(voice) => self.zoom.voice = Some(voice),
            Err(why) => tracing::warn!("sniper zoom sound not played: {why}"),
        }
    }

    /// The sound of the sniper's zoom, asked of the bank.
    fn prepare_zoom(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        self.zoom.sounds.get_or_insert_with(|| {
            crate::model_sounds::weapon_scheme_sound(vfs, ss2_game::sniper_zoom::SNIPER, "Zoom")
                .into_iter()
                .map(|alt| (audio.resources().sound(&alt.path), alt))
                .collect()
        });
    }

    /// Load `weapon`'s animation sounds and ask the bank for them, so they are ready by the first shot (call when the weapon comes up).
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, weapon: u16) {
        if self.weapons.contains_key(&(weapon, WeaponClip::Fire)) {
            return;
        }
        if weapon == ss2_game::sniper_zoom::SNIPER {
            self.prepare_zoom(audio, vfs);
        }
        for which in [
            WeaponClip::Fire,
            WeaponClip::Reload,
            WeaponClip::Boring,
            WeaponClip::Idle,
        ] {
            let cues = weapon_cues(vfs, weapon, which)
                .into_iter()
                .map(|cue| ResolvedCue {
                    delay: cue.delay,
                    length: cue.length,
                    alternatives: cue
                        .alternatives
                        .into_iter()
                        .map(|alt| (audio.resources().sound(&alt.path), alt))
                        .collect(),
                })
                .collect();
            self.weapons.insert((weapon, which), cues);
        }
    }

    /// Something happened to the weapons: what an animation other than "Fire" sounds like.
    pub(crate) fn observe(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        let (hand, weapon, to) = match event {
            InventoryEvent::Weapon {
                weapon,
                event: WeaponEvent::StateChanged { to, .. },
            } => (Hand::Right, *weapon, *to),
            InventoryEvent::Left {
                weapon,
                event: WeaponEvent::StateChanged { to, .. },
            } => (Hand::Left, *weapon, *to),
            _ => return,
        };
        let hand = usize::from(hand == Hand::Left);
        // T06-069: the bored and the idle animation end with their state, and what was still to come in them.
        self.delayed
            .retain(|d| d.hand != hand || !matches!(d.clip, WeaponClip::Boring | WeaponClip::Idle));
        let which = match to {
            WeaponState::Reload => WeaponClip::Reload,
            WeaponState::Boring => WeaponClip::Boring,
            WeaponState::Idle => WeaponClip::Idle,
            WeaponState::PuttingDown => {
                self.delayed.retain(|d| d.hand != hand);
                return;
            }
            _ => return,
        };
        self.prepare(audio, vfs, weapon);
        self.cue(audio, hand, (weapon, which), 0.0);
    }

    /// Play the cues of one animation from `hand`, now or when their time comes. The animation is stretched to last `recoil`
    /// seconds, as it is drawn (0: its own length).
    fn cue(&mut self, audio: &mut dyn Audio, hand: usize, key: (u16, WeaponClip), recoil: f32) {
        let n = self.weapons.get(&key).map_or(0, Vec::len);
        for c in 0..n {
            let Some((sound, params, delay)) = self.pick(key, c) else {
                continue;
            };
            let length = self.weapons[&key][c].length;
            let left = delay * crate::viewmodel::fire_stretch(length, recoil);
            let again = Some(length).filter(|l| key.1 == WeaponClip::Idle && *l > 0.0);
            if left <= 0.0 && again.is_none() {
                self.play_on_next_source(audio, hand, sound, &params);
            } else {
                self.delayed.push(Delayed {
                    hand,
                    clip: key.1,
                    left,
                    again,
                    sound,
                    params,
                });
            }
        }
    }

    /// `count` shots of `weapon` were just fired from the right hand.
    #[cfg(test)]
    pub(crate) fn fired(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, weapon: u16, count: u32) {
        self.fired_from(audio, vfs, Hand::Right, weapon, count, 0.0);
    }

    /// `count` shots of the `weapon` in `hand` were just fired, with a recoil of `recoil` seconds.
    pub(crate) fn fired_from(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        hand: Hand,
        weapon: u16,
        count: u32,
        recoil: f32,
    ) {
        let hand = usize::from(hand == Hand::Left);
        self.prepare(audio, vfs, weapon);
        // More shots in one frame than the weapon has sources would cut each other off at once.
        for _ in 0..(count.max(1) as usize).min(WEAPON_SOURCES) {
            self.cue(audio, hand, (weapon, WeaponClip::Fire), recoil);
        }
    }

    /// The shot of `weapon` that another player fired at `position` (T08-043): the fire cues that have no delay, in the world.
    pub(crate) fn fired_at(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        weapon: u16,
        position: Vec3,
    ) {
        self.prepare(audio, vfs, weapon);
        let key = (weapon, WeaponClip::Fire);
        for c in 0..self.weapons.get(&key).map_or(0, Vec::len) {
            if let Some((sound, params, delay)) = self.pick(key, c)
                && delay <= 0.0
                && let Err(why) = audio.play(sound, &params.at(position))
            {
                tracing::warn!("a player's weapon sound not played: {why}");
            }
        }
    }

    /// Play the cues whose time has come; those of the idle animation only while its holder `lives`.
    pub(crate) fn update(&mut self, audio: &mut dyn Audio, dt: f32, lives: bool) {
        let mut due = Vec::new();
        self.delayed.retain_mut(|d| {
            d.left -= dt;
            if d.left > 0.0 {
                return true;
            }
            if lives || d.again.is_none() {
                due.push((d.hand, d.sound, d.params));
            }
            d.left += d.again.unwrap_or(0.0);
            d.again.is_some()
        });
        for (hand, sound, params) in due {
            self.play_on_next_source(audio, hand, sound, &params);
        }
    }

    /// One alternative of cue `c` of `key` by weight, as what to play.
    fn pick(&mut self, key: (u16, WeaponClip), c: usize) -> Option<(SoundId, PlayParams, f32)> {
        let cue = self.weapons.get(&key)?.get(c)?;
        let total: u32 = cue.alternatives.iter().map(|(_, a)| a.weight).sum();
        let mut roll = self.rng.next_f32() * total as f32;
        let mut chosen = cue.alternatives.first()?;
        for alt in &cue.alternatives {
            chosen = alt;
            if roll < alt.1.weight as f32 {
                break;
            }
            roll -= alt.1.weight as f32;
        }
        let (sound, alt) = chosen;
        let u = self.rng.next_f32();
        let params = alt.params(u).with_priority(Priority::HIGH);
        Some((*sound, params, cue.delay))
    }

    fn play_on_next_source(
        &mut self,
        audio: &mut dyn Audio,
        hand: usize,
        sound: SoundId,
        params: &PlayParams,
    ) {
        let next = self.next_source[hand];
        self.next_source[hand] = (next + 1) % WEAPON_SOURCES;
        let slot = hand * WEAPON_SOURCES + next;
        if let Some(old) = self.sources[slot].take() {
            audio.stop(old, CUT);
        }
        match audio.play(sound, params) {
            Ok(voice) => self.sources[slot] = Some(voice),
            Err(why) => tracing::warn!("weapon sound not played: {why}"),
        }
    }

    /// How many of the weapon's sources hold a voice that is playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.sources
            .iter()
            .flatten()
            .filter(|v| audio.is_playing(**v))
            .count()
    }
}

// ---- the dynamic music ---------------------------------------------------------------------------------------------------------------------

/// What the game's music state machine wants, as the audio crate's slots.
fn music_slots(view: &ss2_game::music::MusicView) -> Vec<MusicSlot> {
    view.slots
        .iter()
        .map(|s| MusicSlot {
            path: s.sound.clone(),
            generation: s.generation,
            paused: s.paused,
            gain: s.gain,
            looped: s.looped,
        })
        .collect()
}

/// Once a frame: play the music state machine's slots (`ss2_audio::MusicPlayer`) and tell it which tracks ended.
fn update_music(audio: &mut GameAudio, session: &mut PlaySession) {
    let slots = music_slots(&session.gameplay().music_view());
    for index in audio.update_music(&slots) {
        if let Some(kind) = MusicType::ALL.get(index) {
            session.gameplay_mut().music_track_finished(*kind);
        }
    }
}

/// With no sound system a track that plays once is over at once (the music state machine goes on).
fn finish_silent_tracks(session: &mut PlaySession) {
    let view = session.gameplay().music_view();
    for (kind, slot) in MusicType::ALL.iter().zip(&view.slots) {
        if slot.sound.is_some() && !slot.looped {
            session.gameplay_mut().music_track_finished(*kind);
        }
    }
}

// ---- what the app holds -------------------------------------------------------------------------------------------------------------------

/// How long a level's sounds fade out when it ends.
const LEVEL_END_FADE: Duration = Duration::from_millis(100);
/// How often the music's state is logged while it plays, in seconds.
const MUSIC_LOG_EVERY: f32 = 10.0;

/// The loops of the weapon in the left hand: the saw's, the minigun's, the beam's and the charge's sources, one set
/// for that hand ([`LevelAudio`] has the right hand's).
#[derive(Default)]
struct LeftHandAudio {
    saw: SawAudio,
    minigun: MinigunAudio,
    beam: BeamAudio,
    charge: ChargeAudio,
}

impl LeftHandAudio {
    /// [`LevelAudio::begun_anew`] for this hand.
    fn begun_anew(self) -> Self {
        Self {
            saw: self.saw.begun_anew(),
            minigun: self.minigun.begun_anew(),
            beam: self.beam.begun_anew(),
            charge: self.charge.begun_anew(),
        }
    }

    /// An event of the left hand's machine, as an event of any hand's (`InventoryEvent::Weapon`).
    fn observe(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        self.saw.observe(audio, vfs, event);
        self.minigun.observe(audio, vfs, event);
        self.beam.observe(audio, vfs, event);
        self.charge.observe(audio, vfs, event);
    }
}

/// A level's sound state, kept with the level being played ([`AppAudio::begin_level`]).
pub(crate) struct LevelAudio {
    level: LevelSounds,
    weapons: WeaponAudio,
    /// The circular saw's engine and cutting (T09-015g, `crate::weapon_loops`).
    saw: SawAudio,
    /// The beam gun's start, loop and stop (T09-015h).
    beam: BeamAudio,
    /// A weapon being charged (T09-187).
    charge: ChargeAudio,
    /// The same four for the weapon in the left hand, each with sources of its own (T09-192): the saw, the beam
    /// and a charge held in each hand are heard at once. Only a combo weapon is ever one of them.
    left: LeftHandAudio,
    /// What the touched surfaces sound like.
    contacts: ContactAudio,
    /// The sounds the enemies' behaviours make (T09-079, `crate::enemy_sound`).
    enemies: EnemyAudio,
    /// Projectiles, bursts, pellet hits and breakage (T06-030, `crate::world_sound`).
    fight: FightAudio,
    /// The player's own voice, footsteps and pickups (T06-030, `crate::player_sound`).
    player: PlayerAudio,
    /// What the other players' bodies make of their steps, jumps and landings (T08-063).
    feels: BTreeMap<ss2_game::coop::PlayerSlot, ss2_game::seat_feel::SeatFeel>,
    /// The other players' minigun, saw and beam (T08-175, `crate::other_guns`).
    others: OtherGuns,
    /// What the level's scripts say (T06-030, `crate::speech_sound`).
    speech: SpeechAudio,
    /// The doors (T06-030, `crate::door_sound`).
    doors: DoorAudio,
    /// The fire entities' loops on the burning puppets (T09-015l, `crate::burning_sound`).
    burning: BurningAudio,
    /// What the puppets' animations sound like (T06-030, `crate::anim_sound`).
    anims: AnimAudio,
    /// The engines and other loops of the puppets (T06-034, `crate::puppet_loops`).
    puppets: PuppetLoops,
    /// The placed models that sound by themselves (T06-069, `crate::scenery_sound`).
    scenery: SceneryAudio,
    /// Where the ears are: at the player's eyes, or at the shot of a cutscene. What is left out for being out of earshot and
    /// which box's reverb is heard go by it too (T06-069).
    ears: Vec3,
    /// The minigun's spin, fire and click (T06-030, `crate::minigun_sound`).
    minigun: MinigunAudio,
}

impl LevelAudio {
    /// The sounds of a level nobody has played in; `materials` are its physical ones.
    fn new(materials: &[String]) -> Self {
        Self {
            level: LevelSounds::empty(),
            weapons: WeaponAudio::new(),
            saw: SawAudio::default(),
            minigun: MinigunAudio::default(),
            beam: BeamAudio::default(),
            charge: ChargeAudio::default(),
            left: LeftHandAudio::default(),
            contacts: ContactAudio::new(materials.to_vec()),
            enemies: EnemyAudio::new(),
            fight: FightAudio::new(materials.to_vec()),
            player: PlayerAudio::new(materials.to_vec()),
            feels: BTreeMap::new(),
            others: OtherGuns::default(),
            speech: SpeechAudio::default(),
            doors: DoorAudio::new(),
            burning: BurningAudio::default(),
            anims: AnimAudio::new(materials.to_vec()),
            puppets: PuppetLoops::new(),
            scenery: SceneryAudio::new(),
            ears: Vec3::ZERO,
        }
    }

    /// Another game in the same level (T02-049): what was read of the game's files is kept, and with it the ids of the
    /// sounds ([`AppAudio::end_level`] with `again` keeps those in the bank); everything that sounds, waits to or was
    /// heard is gone, and the dice are those of a new level.
    fn begun_anew(self) -> Self {
        let Self {
            // The next game's own.
            level: _,
            feels: _,
            others: _,
            speech: _,
            ears: _,
            weapons,
            saw,
            minigun,
            beam,
            charge,
            left,
            contacts,
            enemies,
            fight,
            player,
            doors,
            burning,
            anims,
            puppets,
            scenery,
        } = self;
        Self {
            level: LevelSounds::empty(),
            feels: BTreeMap::new(),
            others: OtherGuns::default(),
            speech: SpeechAudio::default(),
            ears: Vec3::ZERO,
            weapons: weapons.begun_anew(),
            saw: saw.begun_anew(),
            minigun: minigun.begun_anew(),
            beam: beam.begun_anew(),
            charge: charge.begun_anew(),
            left: left.begun_anew(),
            contacts: contacts.begun_anew(),
            enemies: enemies.begun_anew(),
            fight: fight.begun_anew(),
            player: player.begun_anew(),
            doors: doors.begun_anew(),
            burning: burning.begun_anew(),
            anims: anims.begun_anew(),
            puppets: puppets.begun_anew(),
            scenery: scenery.begun_anew(),
        }
    }

    /// How many of the level's sound entities have a voice playing now.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.level.playing(audio)
    }

    /// What the saw's two sources are at and which have a voice playing.
    #[cfg(test)]
    pub(crate) fn saw(&self, audio: &dyn Audio) -> (crate::weapon_loops::SawSoundState, [bool; 2]) {
        self.saw.status(audio)
    }

    /// Which of the beam gun's sources have a voice playing: start or stop, loop.
    #[cfg(test)]
    pub(crate) fn beam_playing(&self, audio: &dyn Audio) -> [bool; 2] {
        self.beam.playing(audio)
    }

    /// How many sounds of touched surfaces are playing.
    #[cfg(test)]
    pub(crate) fn contacts_playing(&self, audio: &dyn Audio) -> usize {
        self.contacts.playing(audio)
    }

    /// How many enemy voices are playing now.
    #[cfg(test)]
    pub(crate) fn enemies_playing(&self, audio: &dyn Audio) -> usize {
        self.enemies.playing(audio)
    }
}

/// The sound of the app: the [`GameAudio`] (when there is a sound system at all) and what the app keeps it in step with: the volume settings,
/// the window's focus and whether a level is being played.
pub(crate) struct AppAudio {
    audio: Option<GameAudio>,
    focused: bool,
    suspended: bool,
    volumes: Option<[f32; 3]>,
    /// Whether the menus' music is playing.
    menu_music: bool,
    /// The voice and interface volumes of the options screen (the settings file has no room for them), and whether the mixer has them yet.
    extra: [f32; 2],
    extra_sent: bool,
    /// How far speech lowers the effects at the options screen's "Voice" setting, and whether the mixer has it yet.
    voice_attenuation: f32,
    attenuation_sent: bool,
    /// The most sounds mixed at once, the options screen's sound count, and whether the mixer has it yet.
    max_sounds: u32,
    max_sounds_sent: bool,
    /// The options screen's output device (`None`: the system's default), and whether the engine has it yet.
    output_device: Option<String>,
    output_device_sent: bool,
    /// Seconds since the music's state was last logged.
    music_log: f32,
    /// The reverb preset the mixer has been given (`SfxEnvironment`, 0 for none), from the level's `CEnvSFXEntity` boxes at the listener.
    environment: u8,
}

impl AppAudio {
    pub(crate) fn new(audio: Option<GameAudio>) -> Self {
        Self {
            audio,
            focused: true,
            suspended: false,
            volumes: None,
            menu_music: false,
            extra: [1.0, 1.0],
            extra_sent: false,
            voice_attenuation: ss2_game::settings::VOICE_ATTENUATION_HIGH,
            attenuation_sent: false,
            max_sounds: ss2_game::settings::DEFAULT_MAX_SOUNDS,
            max_sounds_sent: false,
            output_device: None,
            output_device_sent: true,
            music_log: 0.0,
            environment: 0,
        }
    }

    /// The bytes the decoded sounds of the level hold (T03-110, the memory tool).
    #[cfg(test)]
    pub(crate) fn decoded_bytes(&self) -> u64 {
        self.audio
            .as_ref()
            .map_or(0, |a| a.bank().stats().decoded_bytes)
    }

    /// The sound system, for the developer console's `play` and `sfxInfo` (T06-025).
    pub(crate) fn game_audio(&mut self) -> Option<&mut GameAudio> {
        self.audio.as_mut()
    }

    /// Whether the output (all but the interface's sounds) is held: no focus, a pause or a loading screen.
    pub(crate) fn is_suspended(&self) -> bool {
        self.suspended
    }

    /// The voice and interface volumes (0 to 1) the options screen chose; given to the mixer by the next [`Self::sync`].
    pub(crate) fn set_extra_volumes(&mut self, voice: f32, ui: f32) {
        if self.extra != [voice, ui] {
            self.extra = [voice, ui];
            self.extra_sent = false;
        }
    }

    /// How far speech lowers the effects (0.9 at the options screen's high voice setting, 0.6 at low); given to the mixer by the next [`Self::sync`].
    pub(crate) fn set_voice_attenuation(&mut self, attenuation: f32) {
        if self.voice_attenuation != attenuation {
            self.voice_attenuation = attenuation;
            self.attenuation_sent = false;
        }
    }

    /// The options screen's sound count; given to the mixer by the next [`Self::sync`].
    pub(crate) fn set_max_sounds(&mut self, max_sounds: u32) {
        if self.max_sounds != max_sounds {
            self.max_sounds = max_sounds;
            self.max_sounds_sent = false;
        }
    }

    /// The options screen's output device; given to the engine by the next [`Self::sync`].
    pub(crate) fn set_output_device(&mut self, device: Option<String>) {
        if self.output_device != device {
            self.output_device = device;
            self.output_device_sent = false;
        }
    }

    /// The output devices that can be chosen; none without a sound system.
    pub(crate) fn output_devices(&self) -> Vec<String> {
        self.audio
            .as_ref()
            .map(GameAudio::output_devices)
            .unwrap_or_default()
    }

    /// The interface bus's volume (0 to 1) the options screen chose.
    pub(crate) fn interface_volume(&self) -> f32 {
        self.extra[1]
    }

    /// No sound system: every call below does nothing.
    pub(crate) fn none() -> Self {
        Self::new(None)
    }

    /// The sound system for a story movie (`movie_screen`), if there is one. The movie plays on the interface bus, which the
    /// mixer keeps while it suspends the rest, so the level behind it stays silent.
    pub(crate) fn movie_audio(&mut self) -> Option<&mut GameAudio> {
        self.audio.as_mut()
    }

    /// The audio for a test to look at.
    #[cfg(test)]
    pub(crate) fn audio(&self) -> Option<&GameAudio> {
        self.audio.as_ref()
    }

    /// A test makes `events` heard, as the game's own queue would.
    #[cfg(test)]
    pub(crate) fn happens(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        events: &[ss2_game::world_sounds::WorldSound],
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.world(audio, vfs, events);
            sounds.player.world(audio, vfs, events);
        }
    }

    /// A test makes an enemy say `request`, as the game's own queue would.
    #[cfg(test)]
    pub(crate) fn enemy_says(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        request: &ss2_game::action_run::SoundRequest,
    ) -> bool {
        self.audio
            .as_mut()
            .is_some_and(|audio| sounds.enemies.say(audio, vfs, request))
    }

    /// Ask for the sounds of the model at `model` breaking, by its destruction configuration (T03-099).
    pub(crate) fn prepare_break(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        model: &str,
        config: Option<&ss2_format_mdl::DestructionConfig>,
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.prepare_break(audio, vfs, model, config);
        }
    }

    /// Ask for what a hit on the model at `model`, which is of `material`, sounds like (T03-109).
    pub(crate) fn prepare_surface(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        model: &str,
        material: Option<&str>,
    ) {
        if let Some(audio) = &mut self.audio {
            let of = (model, material);
            sounds.fight.prepare_surface(audio, vfs, of);
            sounds
                .contacts
                .prepare_model(audio, vfs, of, &[SAW_EVENT, BEAM_EVENT]);
        }
    }

    /// Ask for what the puppets of the parameter file `params` sound like as they are hit and as they explode.
    pub(crate) fn prepare_kind(&mut self, sounds: &mut LevelAudio, vfs: &dyn Vfs, params: &str) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.prepare_kind(audio, vfs, params);
            sounds
                .contacts
                .prepare_puppet(audio, vfs, params, &[SAW_EVENT, BEAM_EVENT]);
        }
    }

    /// The window gained or lost focus: a lost focus silences everything (voices wait where they are and go on when it is back, T06-091).
    pub(crate) fn set_focus(&mut self, focused: bool) {
        self.focused = focused;
        // Silence now: an app in the background draws no frames, and `sync` runs in one (T03-008). Coming back is
        // left to `sync`, which knows whether a level or a menu wants to be heard.
        if !focused
            && !self.suspended
            && let Some(audio) = &mut self.audio
        {
            audio.set_suspended(true);
            self.suspended = true;
        }
    }

    /// Read a changed sound file again (T02-011b); whether the bank had it.
    pub(crate) fn reload_sound(&self, path: &ss2_vfs::VfsPath) -> bool {
        self.audio.as_ref().is_some_and(|a| a.reload_sound(path))
    }

    /// The game data folder changed: sounds come from `vfs` now.
    pub(crate) fn set_vfs(&mut self, vfs: Arc<dyn Vfs>) {
        if let Some(audio) = &mut self.audio {
            audio.set_vfs(vfs);
        }
    }

    /// Ask for the menus' sounds, so that the first click is heard (a level's end drops every sound).
    pub(crate) fn load_menu_sounds(&mut self, paths: &[&str]) {
        if let Some(audio) = &mut self.audio {
            for path in paths {
                audio.resources().sound(path);
            }
        }
    }

    /// A menu's sound, on the interface bus (heard while the level behind a pause menu is suspended).
    pub(crate) fn menu_sound(&mut self, path: &str) {
        if let Some(audio) = &mut self.audio {
            let sound = audio.resources().sound(path);
            if let Err(why) = audio.play(sound, &PlayParams::ui()) {
                tracing::warn!("menu sound not played: {why}");
            }
        }
    }

    /// Start, keep or stop the menus' music. Call once a frame; only while no level is loaded.
    pub(crate) fn menu_music(&mut self, path: &str, on: bool) {
        let Some(audio) = &mut self.audio else {
            return;
        };
        if !on && !self.menu_music {
            return;
        }
        self.menu_music = on;
        // A generation no level's slot reaches, so that either side's next track starts.
        let slot = MusicSlot {
            path: on.then(|| path.to_string()),
            generation: if on { u32::MAX - 1 } else { u32::MAX },
            paused: false,
            gain: 1.0,
            looped: true,
        };
        audio.update_music(&[slot]);
    }

    /// Once a frame: apply the master, music and effects volumes of the settings when they changed, and suspend the sound while the window
    /// is not focused or a level is held (the pause menu, a loading screen). `menu` is the main menu and the level list, which have no
    /// level behind them and sound.
    pub(crate) fn sync(&mut self, settings: &Settings, playing: bool, menu: bool) {
        let Some(audio) = &mut self.audio else {
            return;
        };
        let volumes = [
            settings.master_volume,
            settings.music_volume,
            settings.sfx_volume,
        ];
        if self.volumes != Some(volumes) {
            audio.set_bus_volume(Bus::Master, volumes[0]);
            audio.set_bus_volume(Bus::Music, volumes[1]);
            audio.set_bus_volume(Bus::Sfx, volumes[2]);
            self.volumes = Some(volumes);
        }
        if !self.attenuation_sent {
            audio.set_voice_attenuation(self.voice_attenuation);
            self.attenuation_sent = true;
        }
        if !self.output_device_sent {
            audio.set_output_device(self.output_device.clone());
            self.output_device_sent = true;
        }
        if !self.max_sounds_sent {
            audio.set_max_voices(self.max_sounds as usize);
            self.max_sounds_sent = true;
        }
        if !self.extra_sent {
            audio.set_bus_volume(Bus::Voice, self.extra[0]);
            audio.set_bus_volume(Bus::Ui, self.extra[1]);
            self.extra_sent = true;
        }
        // Out of a level there is no box to be in.
        if !playing && self.environment != 0 {
            self.environment = 0;
            audio.set_environment(0);
        }
        let suspend = !self.focused || !(playing || menu);
        if suspend != self.suspended {
            audio.set_suspended(suspend);
            self.suspended = suspend;
        }
    }

    /// Wait up to `wait` for what [`Self::begin_level`] asked for, so that the first sound of the level is not lost to a
    /// file still being read. `true` once it is loaded, or when `enough` says not to wait any more; asked every frame
    /// once the level is on the GPU (T03-095): the files are read beside that work.
    pub(crate) fn level_loaded(&mut self, wait: Duration, enough: bool) -> bool {
        let Some(audio) = &mut self.audio else {
            return true;
        };
        let loaded = audio.wait_loaded(wait);
        if loaded || enough {
            let stats = audio.bank().stats();
            tracing::info!(
                loaded,
                ready = stats.ready,
                streamed = stats.streamed,
                failed = stats.failed,
                decoded_mib = stats.decoded_bytes / (1024 * 1024),
                "level sounds loaded"
            );
        }
        loaded || enough
    }

    /// A level's gameplay entities are spawned: register its sound entities and the weapon's and start loading them
    /// ([`Self::level_loaded`] waits for them). `before` is the sound state of a game in this same level that ended with
    /// `again` ([`Self::end_level`]): what it had read is not read again (T02-049).
    pub(crate) fn begin_level(
        &mut self,
        session: &PlaySession,
        vfs: Option<&dyn Vfs>,
        weapon: Option<u16>,
        before: Option<LevelAudio>,
    ) -> LevelAudio {
        let again = before.is_some();
        let mut sounds = before.map_or_else(
            || LevelAudio::new(&ss2_world::collision::physical_materials(session.scene())),
            LevelAudio::begun_anew,
        );
        let LevelAudio {
            weapons,
            saw,
            minigun,
            beam,
            charge,
            contacts,
            enemies,
            fight,
            player,
            doors,
            burning,
            anims,
            puppets,
            scenery,
            level: _,
            left: _,
            feels: _,
            others: _,
            speech: _,
            ears: _,
        } = &mut sounds;
        let level = match &mut self.audio {
            Some(audio) => {
                if again {
                    audio.stop_level(Duration::ZERO);
                } else {
                    audio.end_level(Duration::ZERO);
                }
                audio.set_environment(0);
                self.environment = 0;
                let level = LevelSounds::register(audio, session.gameplay().static_sounds());
                if let Some(vfs) = vfs {
                    // T03-095: each of these reads files on this thread; a phone wants its touches answered meanwhile.
                    // T03-047: all of them, so that taking one up does not read its files in play.
                    for &(index, _) in ss2_game::weapon_data::WEAPON_STEMS {
                        weapons.prepare(audio, vfs, index);
                        answer_input();
                    }
                }
                if let Some(vfs) = vfs {
                    saw.prepare(audio, vfs);
                    minigun.prepare(audio, vfs);
                    contacts.prepare(audio, vfs, SAW_EVENT);
                    beam.prepare(audio, vfs);
                    contacts.prepare(audio, vfs, BEAM_EVENT);
                    charge.prepare(audio, vfs);
                    answer_input();
                }
                if let Some(vfs) = vfs {
                    enemies.prepare(audio, vfs, session.gameplay());
                    answer_input();
                    fight.prepare(audio, vfs);
                    answer_input();
                    let breakables = session
                        .gameplay()
                        .alive_props()
                        .filter_map(|p| p.model_path.clone());
                    fight.prepare_breakables(audio, vfs, breakables);
                    for model in scenery.prepare(audio, vfs, session.gameplay()) {
                        fight.prepare_destruction(audio, vfs, &model);
                    }
                    fight.prepare_carriers(
                        audio,
                        vfs,
                        session.gameplay().spawn_effect_carrier_files(),
                    );
                    let kinds = session.gameplay().puppet_kinds();
                    for (params, _) in &kinds {
                        puppets.prepare(audio, vfs, params);
                        answer_input();
                    }
                    for sound in session.gameplay().spawn_effect_sound_files() {
                        audio.resources().sound(&sound);
                    }
                    player.prepare(audio, vfs, session.gameplay().item_model_paths());
                    answer_input();
                    doors.prepare(audio, vfs, session.gameplay());
                    answer_input();
                    burning.prepare(audio, vfs);
                    anims.prepare(audio, vfs, session.gameplay());
                    answer_input();
                    anims.sync(audio, vfs, session.gameplay());
                    answer_input();
                    // T03-047: and what the spawners' kinds say and move with, not read when the first appears.
                    for (params, _) in &kinds {
                        enemies.prepare_kind(audio, vfs, params);
                        answer_input();
                        anims.prepare_kind(audio, vfs, params);
                        answer_input();
                    }
                }
                tracing::info!(sound_entities = level.len(), "level sounds registered");
                level
            }
            None => LevelSounds::empty(),
        };
        // The music's first state line comes a second into the level (what plays at spawn, and at which volumes), not ten.
        self.music_log = MUSIC_LOG_EVERY - 1.0;
        sounds.level = level;
        // A level that starts with the saw in hand has its engine running.
        if let (Some(vfs), Some(to)) = (vfs, weapon) {
            self.weapon_event(
                &mut sounds,
                vfs,
                &InventoryEvent::SwitchBroughtUp { from: None, to },
            );
        }
        sounds
    }

    /// A level ended (left, restarted, or another one is loading): its voices fade out and its sounds are dropped; not
    /// the sounds when the same level begins `again` with the state it had ([`Self::begin_level`], T02-049).
    pub(crate) fn end_level(&mut self, again: bool) {
        match &mut self.audio {
            Some(audio) if again => audio.stop_level(LEVEL_END_FADE),
            Some(audio) => audio.end_level(LEVEL_END_FADE),
            None => {}
        }
    }

    /// Once a frame while playing: the ears at the camera, the commands scripts gave the level's sound entities, the weapon's delayed sounds.
    pub(crate) fn frame(
        &mut self,
        sounds: &mut LevelAudio,
        session: &mut PlaySession,
        weapon: Option<u16>,
        vfs: Option<&dyn Vfs>,
        dt: f32,
        ears: Option<&Camera>,
    ) {
        let commands = session.gameplay_mut().take_static_sound_commands();
        // The enemies' behaviour sounds and the weapons' touches are drained even with no sound
        // system, so they never pile up.
        let said = session.gameplay_mut().drain_sound_requests();
        let broke = session.gameplay_mut().take_world_sounds();
        let touched = session.take_weapon_contacts();
        let Some(audio) = &mut self.audio else {
            finish_silent_tracks(session);
            return;
        };
        update_music(audio, session);
        self.music_log += dt;
        if self.music_log >= MUSIC_LOG_EVERY {
            self.music_log = 0.0;
            let stats = audio.music_stats();
            if stats.streams > 0 {
                let view = session.gameplay().music_view();
                let heard = view.current.map_or(0.0, |c| view.slots[c.index()].gain);
                if audio.bus_volume(Bus::Music) * audio.bus_volume(Bus::Master) <= 0.0 {
                    tracing::warn!(
                        "music: the music or master volume of the settings is 0, so the level's music cannot be heard (options screen or settings.toml)"
                    );
                }
                tracing::info!(
                    "music: {:?} at gain {heard:.2}; {} streams ({} held), {} frames decoded, {} underruns; music bus {:.2}, master {:.2}",
                    view.current,
                    stats.streams,
                    stats.held,
                    stats.decoded_frames,
                    stats.underruns,
                    audio.bus_volume(Bus::Music),
                    audio.bus_volume(Bus::Master),
                );
            }
        }
        // T09-129: while a cutscene camera plays the ears are at its shot.
        let heard = ears.copied().unwrap_or_else(|| session.ears());
        if let Err(why) = audio.set_listener(&listener_from(&heard)) {
            tracing::debug!("listener not set: {why}");
        }
        sounds.ears = heard.position;
        // The reverb of the box the ears are in (a `CEnvSFXEntity`, T09-426).
        let preset = session.gameplay().sound_environment_at(sounds.ears);
        if preset != self.environment {
            self.environment = preset;
            audio.set_environment(preset);
        }
        if let (Some(vfs), Some(weapon)) = (vfs, weapon) {
            sounds.weapons.prepare(audio, vfs, weapon);
        }
        // Lengths are needed only to end a loop at its end: ask the bank for them when a script said so.
        let lengths: BTreeMap<SoundId, f32> = if commands.iter().any(|c| {
            matches!(
                c,
                StaticSoundCommand::StopLooping(_) | StaticSoundCommand::PlayOnceWait(..)
            )
        }) {
            sounds
                .level
                .emitters
                .iter()
                .filter_map(|e| match audio.bank().status(e.sound) {
                    Some(SoundStatus::Ready { frames, rate, .. }) if rate > 0 => {
                        Some((e.sound, frames as f32 / rate as f32))
                    }
                    _ => None,
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        sounds.level.hear(heard.position);
        sounds
            .level
            .update(audio, &commands, &|s| lengths.get(&s).copied(), dt);
        sounds.level.follow(audio, &|entity| {
            let t = session.gameplay().model().world_transform(entity).ok()?;
            Some(Vec3::from_array(t.translation))
        });
        // T06-092: the weapon in a dead player's hands neither runs nor is played with.
        let lives = session.vitals().is_alive();
        sounds.saw.holder_lives(audio, lives);
        sounds.left.saw.holder_lives(audio, lives);
        sounds.weapons.update(audio, dt, lives);
        if let Some(vfs) = vfs {
            for contact in &touched {
                sounds.contacts.play(audio, vfs, contact);
            }
            let gameplay = session.gameplay();
            sounds.enemies.mark_big(gameplay);
            for request in &said {
                sounds.enemies.say(audio, vfs, request);
            }
            sounds.enemies.lines(audio, vfs, gameplay, &broke);
            sounds
                .enemies
                .follow(audio, &|id| gameplay.puppet_voice_place(id));
            sounds.enemies.sync(audio, vfs, gameplay);
            sounds.fight.world(audio, vfs, &broke);
            sounds.player.listen_at(sounds.ears);
            // T09-783: everybody cries with the voice of who they look like.
            let me = session.local_player();
            sounds.player.speak_as(
                audio,
                vfs,
                session
                    .seated()
                    .into_iter()
                    .chain([me])
                    .map(|slot| ((slot != me).then_some(slot), session.player_look(slot))),
            );
            sounds.player.world(audio, vfs, &broke);
            // T08-063: the other players' steps, jumps and landings, derived alike on every machine.
            let feet = other_players_feel(
                &mut sounds.feels,
                &mut sounds.player,
                audio,
                vfs,
                session,
                dt,
            );
            // T08-173: and the dust or the splash under their feet, which a host's own walkers of them make.
            if session.is_replica() {
                feet.into_iter().for_each(|fx| session.add_combat_fx(fx));
            }
            sounds.speech.frame(audio, dt);
            sounds.doors.sync(audio, vfs, session.gameplay());
            sounds.burning.sync(audio, vfs, &session.burning_puppets());
            sounds.anims.sync(audio, vfs, session.gameplay());
            sounds.anims.statics(audio, vfs, session.gameplay());
            sounds.scenery.sync(audio, vfs, session.gameplay());
            sounds
                .puppets
                .world(audio, vfs, sounds.ears, session.gameplay());
        }
    }

    /// Once a frame, with what the puppets drawn are playing and where their `foot` slots are. Gives back the splashes of their steps
    /// in water, for the particles (T07-065; none without a sound device).
    pub(crate) fn animations<'a>(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        session: &PlaySession,
        foot: &dyn Fn(EntityId, &str) -> Option<Vec3>,
        playing: impl Iterator<Item = Playing<'a>>,
    ) -> Vec<CombatFx> {
        let Some(audio) = &mut self.audio else {
            return Vec::new();
        };
        let ears = sounds.ears;
        let ground = |at| session.ground_material(at);
        let splashes = sounds.anims.hear(audio, vfs, ears, &ground, foot, playing);
        for (puppet, voice) in sounds.anims.take_spoken() {
            sounds.enemies.spoke(audio, puppet, voice);
        }
        splashes
    }

    /// A level script says `sound` as `speaker`.
    pub(crate) fn say(&mut self, sounds: &mut LevelAudio, speaker: Speaker, sound: &str) {
        if let Some(audio) = &mut self.audio {
            sounds.speech.say(audio, speaker, sound);
        }
    }

    /// The character `who` says the sound file `sound` where he stands (`SayPuppet`, T06-069): the one voice he also
    /// shouts and dies with, as loud as it is recorded. One who is not there says nothing.
    pub(crate) fn say_as(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: Option<&dyn Vfs>,
        gameplay: &GameplayWorld,
        who: EntityId,
        sound: &str,
    ) {
        let place = gameplay.puppet_voice_place(who);
        if let (Some(audio), Some(vfs), Some((position, _))) = (&mut self.audio, vfs, place) {
            let line = WorldSound::Voice {
                entity: who,
                sound: sound.to_owned(),
                position,
                volume: 1.0,
                pitch: 1.0,
                variation: 0.0,
            };
            sounds.enemies.lines(audio, vfs, gameplay, &[line]);
        }
    }

    /// A level script cleared the conversation: nobody says the rest of their lines.
    pub(crate) fn clear_speech(&mut self, sounds: &mut LevelAudio) {
        if let Some(audio) = &mut self.audio {
            sounds.speech.clear(audio);
        }
    }

    /// Whether a line of the scripts is said or about to be.
    #[cfg(test)]
    pub(crate) fn has_a_line(sounds: &LevelAudio) -> bool {
        sounds.speech.has_a_line()
    }

    /// A sound played once beside a line (a found secret's jingle).
    pub(crate) fn jingle(&mut self, sounds: &mut LevelAudio, sound: &str) {
        if let Some(audio) = &mut self.audio {
            sounds.speech.jingle(audio, sound);
        }
    }

    /// Once a frame while playing, with what the particles are drawn from: the fight's events and
    /// the projectiles in flight.
    pub(crate) fn fight(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        events: &[CombatFx],
        live: &[ProjectileView],
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.fight(audio, vfs, events, live);
        }
    }

    /// The break sounds of the projectiles' models that broke as they burst.
    pub(crate) fn projectiles_broke(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        broke: &[ss2_game::debris::ModelBreak],
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.projectiles_broke(audio, vfs, broke);
        }
    }

    /// The thrown pieces in the air sound as they fly (T09-908).
    pub(crate) fn pieces(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        pieces: &[ss2_game::debris::Piece],
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.follow_pieces(audio, vfs, pieces);
        }
    }

    /// Ask for the flying sound of the piece model `model` (T09-908).
    pub(crate) fn prepare_piece(&mut self, sounds: &mut LevelAudio, vfs: &dyn Vfs, model: &str) {
        if let Some(audio) = &mut self.audio {
            sounds.fight.prepare_piece(audio, vfs, model);
        }
    }

    /// The player has a life more, `by_score` or found (T06-069).
    pub(crate) fn extra_life(&mut self, sounds: &mut LevelAudio, by_score: bool) {
        if let Some(audio) = &mut self.audio {
            sounds.player.extra_life(audio, by_score);
        }
    }

    /// The player shivers in the cold (T09-318).
    pub(crate) fn shiver(&mut self, sounds: &mut LevelAudio, volume: f32) {
        if let Some(audio) = &mut self.audio {
            sounds.player.shiver(audio, volume);
        }
    }

    /// Something happened to the player's weapons (call for every event, before anything else is
    /// done with it): the sounds no animation event names follow it.
    pub(crate) fn weapon_event(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        event: &InventoryEvent,
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.weapons.observe(audio, vfs, event);
            sounds.saw.observe(audio, vfs, event);
            sounds.minigun.observe(audio, vfs, event);
            sounds.beam.observe(audio, vfs, event);
            sounds.charge.observe(audio, vfs, event);
            // The left hand's machine speaks of its weapon as the right's does; its sources are its own.
            if let InventoryEvent::Left { weapon, event } = *event {
                sounds
                    .left
                    .observe(audio, vfs, &InventoryEvent::Weapon { weapon, event });
            }
        }
    }

    /// Everything the weapons in hand keep playing ends: they are replaced with no events.
    pub(crate) fn drop_weapon_loops(&mut self, sounds: &mut LevelAudio) {
        self.hush_weapons(sounds);
        if let Some(audio) = &mut self.audio {
            sounds.saw.forget(audio);
            sounds.left.saw.forget(audio);
        }
    }

    /// Stop the loops a held trigger keeps: for a frame in which the player's weapons do not run (T09-853).
    pub(crate) fn hush_weapons(&mut self, sounds: &mut LevelAudio) {
        if let Some(audio) = &mut self.audio {
            sounds.saw.hush(audio);
            sounds.minigun.silence(audio);
            sounds.beam.silence_loop(audio);
            sounds.charge.silence(audio);
            sounds.left.saw.hush(audio);
            sounds.left.minigun.silence(audio);
            sounds.left.beam.silence_loop(audio);
            sounds.left.charge.silence(audio);
        }
    }

    /// The sniper's zoom has run to its end (T09-015m): its sound plays once and stops with the zoom.
    pub(crate) fn sniper_zoom(&mut self, sounds: &mut LevelAudio, vfs: &dyn Vfs, full: bool) {
        if let Some(audio) = &mut self.audio {
            sounds.weapons.sniper_zoom(audio, vfs, full);
        }
    }

    /// Another player's `weapon` fired at `position` (T08-043).
    pub(crate) fn weapon_fired_at(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        weapon: u16,
        position: Vec3,
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.weapons.fired_at(audio, vfs, weapon, position);
        }
    }

    /// The trigger of the other player in `slot` is down on `weapon` (T08-175).
    pub(crate) fn other_trigger(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        slot: ss2_game::coop::PlayerSlot,
        weapon: u16,
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.others.trigger(audio, vfs, slot, weapon);
        }
    }

    /// A frame of the guns the other players hold (T08-175).
    pub(crate) fn other_guns(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        session: &PlaySession,
        spin_up: &mut dyn FnMut(u16) -> f32,
        dt: f32,
    ) {
        if let Some(audio) = &mut self.audio {
            sounds.others.frame(audio, vfs, session, spin_up, dt);
        }
    }

    /// The weapon in `hand` fired `count` shots, with a recoil of `recoil` seconds.
    pub(crate) fn weapon_fired(
        &mut self,
        sounds: &mut LevelAudio,
        vfs: &dyn Vfs,
        hand: Hand,
        weapon: u16,
        count: u32,
        recoil: f32,
    ) {
        if let Some(audio) = &mut self.audio {
            sounds
                .weapons
                .fired_from(audio, vfs, hand, weapon, count, recoil);
        }
    }
}

/// The steps, jumps and landings of the players other than the local one (T08-063): from what the session
/// knows of their bodies (host: the seats it runs; client: the replicated state), through the walker's own
/// stride and the player voice's own rules ([`ss2_game::seat_feel`]), heard at their place. Returns what the steps throw up.
fn other_players_feel(
    feels: &mut BTreeMap<ss2_game::coop::PlayerSlot, ss2_game::seat_feel::SeatFeel>,
    player: &mut PlayerAudio,
    audio: &mut dyn Audio,
    vfs: &dyn Vfs,
    session: &PlaySession,
    dt: f32,
) -> Vec<CombatFx> {
    let mut thrown = Vec::new();
    let local = session.local_player();
    let seated = session.seated();
    feels.retain(|slot, _| seated.contains(slot) && *slot != local);
    for slot in seated.into_iter().filter(|s| *s != local) {
        let Some(info) = session.player_info(slot) else {
            continue;
        };
        let body = ss2_game::seat_feel::SeatBody {
            feet: info.feet,
            velocity: info.velocity,
            yaw: info.yaw,
            crouched: info.crouched,
            grounded: info.grounded,
            walking: info.alive && !info.flying,
            wading: info.wading,
        };
        let heard = feels.entry(slot).or_default().frame(&body, dt);
        for at in heard.steps.into_iter().flatten() {
            if let Some(material) = session.ground_material(at) {
                player.other_step(audio, vfs, material, at);
                thrown.push(CombatFx::Step {
                    impact: SurfaceImpact {
                        surface: Surface::World(material),
                        point: at,
                        normal: Vec3::Y,
                        direction: Vec3::NEG_Y,
                    },
                    stretch: 1.0,
                });
            }
        }
        // T08-065: a step in shallow water splashes at the surface.
        for position in heard.splashes.into_iter().flatten() {
            player.world(audio, vfs, &[WorldSound::WaterStep { position }]);
            thrown.push(CombatFx::Wade {
                point: position,
                stretch: 1.0,
            });
        }
        // The cries of a jump or landing, and the dive's sounds, at the head.
        for event in heard
            .voice
            .into_iter()
            .chain(heard.water.into_iter().flatten())
        {
            player.world(
                audio,
                vfs,
                &[WorldSound::OtherPlayer {
                    slot,
                    event,
                    position: info.feet + Vec3::Y * 1.6,
                }],
            );
        }
    }
    thrown
}

#[cfg(test)]
#[path = "game_sound_tests.rs"]
mod tests;

#[path = "statistics_sound.rs"]
mod statistics_sound;
