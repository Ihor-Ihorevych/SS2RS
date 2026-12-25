//! [`GameAudio`] (roadmap T06-017b): the real implementation of the game's [`Audio`] contract. It owns the [`AudioEngine`] (the mixer
//! thread and the output device) and the [`SoundBank`] (sounds by path), so the app can hand the game one `&mut dyn Audio`.
//!
//! * **Resolution** ([`Audio::resources`]) is the bank's: a path gives a [`SoundId`] at once, whatever became of the file.
//! * **Playing a sound that is not (yet) loaded, or never will be, is silent and not an error**: [`Audio::play`] returns a voice that is
//!   not [`playing`](Audio::is_playing) (its id is from a range the engine never hands out, so it cannot be mistaken for a real voice).
//!   Only invalid [`PlayParams`] are an error.
//! * **Music**, two ways. [`Audio::play_music`] is the generic contract: one looping voice on [`Bus::Music`]; a new track comes up over the
//!   crossfade while the old one goes down over it (the first starts at once, at its full volume). A track the bank holds decoded plays from
//!   there, one it streams ([`SoundStatus::Streamed`]) or has not finished reading as a stream of its own (`crate::music`).
//!   **The game's music is [`GameAudio::update_music`]** (T06-005, `docs/MUSIC.md`): the slots of the game's music state machine, played
//!   by `crate::music` as streamed voices on the music bus, with the fades the game computes.
//! * Everything else forwards to the engine: voices, the listener, the bus volumes, suspending on a lost focus.
//!
//! The volumes start where the engine puts them (all 1); the app sets the shipped defaults ([`DEFAULT_MASTER_VOLUME`] and friends).
//!
//! ```
//! use std::sync::Arc;
//! use ss2_audio::bank::BankConfig;
//! use ss2_audio::{EngineConfig, GameAudio, NullDevice, wav};
//! use ss2_audio_api::{Audio, PlayParams};
//! use ss2_vfs::MemoryVfs;
//!
//! let beep = wav::encode_pcm16(22_050, 1, &vec![0.25; 2_205]).unwrap();
//! let vfs = MemoryVfs::from_files([("sounds/beep.wav", &beep[..])]).unwrap();
//! let device = NullDevice::manual(48_000);
//! let engine = ss2_audio::AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
//! let mut audio = GameAudio::new(engine, Arc::new(vfs), BankConfig::default());
//!
//! let beep = audio.resources().sound("Sounds/Beep.wav");
//! audio.wait_loaded(std::time::Duration::from_secs(5));
//! let voice = audio.play(beep, &PlayParams::sfx()).unwrap();
//! assert!(audio.is_playing(voice));
//! // A sound that is not there plays nothing and says nothing.
//! let nothing = audio.resources().sound("sounds/nothing.wav");
//! audio.wait_loaded(std::time::Duration::from_secs(5));
//! let silent = audio.play(nothing, &PlayParams::sfx()).unwrap();
//! assert!(!audio.is_playing(silent));
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use ss2_audio_api::{
    Audio, AudioResources, Bus, Listener, PlayParams, Priority, SoundId, VoiceId, VoiceUpdate,
};
use ss2_core::Result;
use ss2_core::math::Vec3;
use ss2_vfs::{Vfs, VfsPath};

use crate::bank::{BankConfig, SoundBank, SoundStatus};
use crate::engine::{AudioEngine, EngineStatus};
use crate::music::{MusicPlayer, MusicSlot, MusicStats};
use crate::stream::StreamConfig;

/// The master volume the original's shipped start-up script sets (`sfx_fMasterVolume`).
pub const DEFAULT_MASTER_VOLUME: f32 = 0.3;
/// The effects volume the original's shipped start-up script sets (`snd_fEffectsVolume`).
pub const DEFAULT_EFFECTS_VOLUME: f32 = 0.85;
/// The music volume the original's shipped start-up script sets (`snd_fMusicVolume`).
pub const DEFAULT_MUSIC_VOLUME: f32 = 0.8;

/// Voice ids from here up are "played" sounds that could not be: the engine counts up from 1 and never gets near.
const REFUSED_VOICE_BASE: u64 = 1 << 62;

fn ms(duration: Duration) -> f32 {
    duration.as_secs_f32() * 1000.0
}

struct Music {
    track: SoundId,
    voice: Option<VoiceId>,
}

/// The engine and the bank as the game's [`Audio`]. See the module documentation.
pub struct GameAudio {
    engine: Arc<AudioEngine>,
    bank: SoundBank,
    music: Option<Music>,
    /// The game's dynamic music: streamed voices for the state machine's slots (T06-005).
    player: Option<MusicPlayer>,
    refused: u64,
    /// The voices started and where each is, for [`GameAudio::sounding`].
    placed: BTreeMap<VoiceId, (SoundId, Option<Vec3>)>,
}

/// A voice that sounds now ([`GameAudio::sounding`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Sounding {
    /// The voice.
    pub voice: VoiceId,
    /// The file of its sound.
    pub path: String,
    /// Where it sounds from; `None` for a voice without a place (the interface, the player's own).
    pub position: Option<Vec3>,
}

impl GameAudio {
    /// Take over `engine` and load sounds for it from `vfs`.
    pub fn new(engine: AudioEngine, vfs: Arc<dyn Vfs>, config: BankConfig) -> Self {
        let engine = Arc::new(engine);
        let player = MusicPlayer::new(Arc::clone(&vfs), StreamConfig::default())
            .map_err(|e| tracing::warn!("audio: the music player did not start: {e}"))
            .ok();
        let bank = SoundBank::new(vfs, engine.clone(), config);
        Self {
            engine,
            bank,
            music: None,
            player,
            refused: 0,
            placed: BTreeMap::new(),
        }
    }

    /// The sound voices that play now, oldest first, with their files and places. The music is not among them.
    #[must_use]
    pub fn sounding(&self) -> Vec<Sounding> {
        self.placed
            .iter()
            .filter(|(voice, _)| self.engine.is_playing(**voice))
            .map(|(&voice, &(sound, position))| Sounding {
                voice,
                path: self.bank.path_of(sound).unwrap_or_default(),
                position,
            })
            .collect()
    }

    /// The engine, for its status and for tools.
    pub fn engine(&self) -> &AudioEngine {
        &self.engine
    }

    /// The bank, to ask what became of a sound.
    pub fn bank(&self) -> &SoundBank {
        &self.bank
    }

    /// What the engine is doing (device, mix-ahead, underruns).
    pub fn status(&self) -> EngineStatus {
        self.engine.status()
    }

    /// The output devices that can be chosen ([`AudioEngine::output_devices`]).
    pub fn output_devices(&self) -> Vec<String> {
        self.engine.output_devices()
    }

    /// Play on the device named `device`, `None` the default ([`AudioEngine::set_output_device`]).
    pub fn set_output_device(&mut self, device: Option<String>) {
        self.engine.set_output_device(device);
    }

    /// Wait until every sound asked for so far has loaded (or failed); `false` when `timeout` ran out first. A level calls this after
    /// resolving its sounds, so the first sound of the level is not lost to a file still being read.
    pub fn wait_loaded(&self, timeout: Duration) -> bool {
        self.bank.wait_idle(timeout)
    }

    /// A level ended: every voice fades out over `fade`, the level's sounds are dropped (the engine forgets the samples) and the music is
    /// forgotten with them. Ids resolved before this are dead afterwards.
    pub fn end_level(&mut self, fade: Duration) {
        self.engine.stop_all(ms(fade));
        self.bank.clear();
        self.music = None;
        if let Some(player) = &mut self.player {
            player.stop_all(&self.engine, ms(fade));
        }
    }

    /// The same level begins again (T02-049): every voice fades out over `fade` and the music is forgotten, as at
    /// [`Self::end_level`], but the sounds that were read stay, and the ids resolved before go on standing for them.
    pub fn stop_level(&mut self, fade: Duration) {
        self.engine.stop_all(ms(fade));
        self.music = None;
        if let Some(player) = &mut self.player {
            player.stop_all(&self.engine, ms(fade));
        }
    }

    /// The listener is in the `SfxEnvironment` `preset` (0 for none, `ss2_game::sound_environment`): the effects and speech take its reverb.
    pub fn set_environment(&mut self, preset: u8) {
        self.engine.set_environment(preset);
    }

    /// How far speech lowers the effects: 0.9 (the default) or 0.6 (the original's low voice setting), see `Mixer::set_voice_attenuation`.
    pub fn set_voice_attenuation(&mut self, attenuation: f32) {
        self.engine.set_voice_attenuation(attenuation);
    }

    /// The most sounds mixed at once, 25 by default (the original's sound count option), see `Mixer::set_max_voices`.
    pub fn set_max_voices(&mut self, requested: usize) {
        self.engine.set_max_voices(requested);
    }

    /// Bring the dynamic music in step with the game's slots (`ss2_game::music::MusicView`, mapped by the app): streamed voices on the
    /// music bus, started, held, resumed and set to their volume as the slots say (`crate::music`). Returns the slots whose track (one
    /// that does not loop) has played to its end.
    pub fn update_music(&mut self, slots: &[MusicSlot]) -> Vec<usize> {
        match &mut self.player {
            Some(player) => player.update(&self.engine, slots),
            None => Vec::new(),
        }
    }

    /// What the music player's streams hold.
    pub fn music_stats(&self) -> MusicStats {
        self.player
            .as_ref()
            .map(MusicPlayer::stats)
            .unwrap_or_default()
    }

    /// The music player, to look at.
    pub fn music_player(&self) -> Option<&MusicPlayer> {
        self.player.as_ref()
    }

    /// Read the file of a sound again, if it is loaded ([`SoundBank::reload`]).
    pub fn reload_sound(&self, path: &VfsPath) -> bool {
        self.bank.reload(path)
    }

    /// Load sounds from `vfs` from now on (another game folder was chosen); the sounds and voices of the old one are dropped.
    pub fn set_vfs(&mut self, vfs: Arc<dyn Vfs>) {
        self.end_level(Duration::ZERO);
        if let Some(player) = &mut self.player {
            player.set_vfs(Arc::clone(&vfs));
        }
        self.bank.set_vfs(vfs);
    }

    fn refused_voice(&mut self) -> VoiceId {
        self.refused += 1;
        VoiceId(REFUSED_VOICE_BASE + self.refused)
    }
}

impl Audio for GameAudio {
    fn resources(&mut self) -> &mut dyn AudioResources {
        &mut self.bank
    }

    fn play(&mut self, sound: SoundId, params: &PlayParams) -> Result<VoiceId> {
        params.validate()?;
        // The engine refuses a sound it has not been given (still loading, failed, streamed, dropped): silent, not an error.
        match self.engine.play(sound, params) {
            Ok(voice) => {
                let engine = &self.engine;
                self.placed.retain(|v, _| engine.is_playing(*v));
                let position = params.spatial.map(|s| s.position);
                self.placed.insert(voice, (sound, position));
                Ok(voice)
            }
            Err(_) => Ok(self.refused_voice()),
        }
    }

    fn stop(&mut self, voice: VoiceId, fade: Duration) {
        if voice.0 < REFUSED_VOICE_BASE {
            self.engine.stop(voice, ms(fade));
        }
    }

    fn is_playing(&self, voice: VoiceId) -> bool {
        voice.0 < REFUSED_VOICE_BASE && self.engine.is_playing(voice)
    }

    fn update_voice(&mut self, voice: VoiceId, update: &VoiceUpdate) -> Result<()> {
        update.validate()?;
        if voice.0 < REFUSED_VOICE_BASE {
            self.engine.update_voice(voice, update)?;
            // A new place counts only for a voice that had one.
            if let (Some(to), Some((_, Some(at)))) = (update.position, self.placed.get_mut(&voice))
            {
                *at = to;
            }
        }
        Ok(())
    }

    fn set_listener(&mut self, listener: &Listener) -> Result<()> {
        self.engine.set_listener(listener)
    }

    fn play_music(&mut self, track: SoundId, crossfade: Duration) {
        if self.music.as_ref().is_some_and(|m| m.track == track) {
            return;
        }
        let mut rise = 0.0;
        if let Some(old) = self.music.take().and_then(|m| m.voice) {
            rise = ms(crossfade);
            self.engine.stop(old, rise);
        }
        let voice = match self.bank.status(track) {
            Some(SoundStatus::Ready { .. }) => {
                let params = PlayParams::sfx()
                    .on_bus(Bus::Music)
                    .with_priority(Priority::CRITICAL)
                    .looped();
                self.engine.play_faded(track, &params, rise).ok()
            }
            Some(SoundStatus::Streamed { .. } | SoundStatus::Pending) => {
                let path = self.bank.path_of(track);
                let player = self.player.as_ref();
                player
                    .zip(path)
                    .and_then(|(p, path)| p.start_track(&self.engine, &path, rise))
            }
            Some(SoundStatus::Failed(_)) | None => None,
        };
        self.music = Some(Music { track, voice });
    }

    fn stop_music(&mut self, fade: Duration) {
        if let Some(voice) = self.music.take().and_then(|m| m.voice) {
            self.engine.stop(voice, ms(fade));
        }
    }

    fn current_music(&self) -> Option<SoundId> {
        self.music.as_ref().map(|m| m.track)
    }

    fn set_bus_volume(&mut self, bus: Bus, volume: f32) {
        self.engine.set_bus_volume(bus, volume);
    }

    fn bus_volume(&self, bus: Bus) -> f32 {
        self.engine.bus_volume(bus)
    }

    fn set_suspended(&mut self, suspended: bool) {
        self.engine.set_suspended(suspended);
    }
}

#[cfg(test)]
#[path = "game_audio_tests.rs"]
mod tests;
