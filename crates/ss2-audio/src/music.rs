//! The music player (roadmap T06-005): plays what the game's music state machine asks for, through streamed voices on the music bus.
//!
//! The state machine is the game's (`ss2_game::music::WorldMusic`: which of the six slots is current, the fade times, when a track starts
//! over, when it is held). This side does what it is told and nothing else: each frame it is given, for every slot, **which track was
//! last started** (and a generation number that changes whenever the track starts from its beginning), whether the slot is **held**,
//! and **how loud** it is (0 to 1, before the music bus). It
//!
//! * starts a stream voice ([`StreamHub`]) when a slot's generation changes (cutting off the voice the slot had, over a few
//!   milliseconds so that nothing clicks);
//! * holds and releases the voice when the slot is paused or resumed (a held voice takes nothing from its stream, so a track picks
//!   up exactly where it was);
//! * sets the voice's volume to the slot's gain every frame (the mixer ramps it across each block);
//! * says which slots' tracks played to their end (a track that does not loop), so the game can move on;
//! * notices a looped track whose stream failed (T06-091): it is started once more, and when that fails too it is logged once and
//!   counted in [`MusicStats::lost`] (the slot stays silent until the game starts another track in it).
//!
//! Several slots have a voice at once (the crossfade is two voices, each fading by its own gain, the outgoing one still playing until
//! the game holds it); each costs its stream's queue of half a second of decoded audio (172 KiB for stereo) and nothing else while it is
//! held. Nothing here waits for a file or a decoder: [`StreamHub::open`] returns at once.

use std::sync::Arc;

use ss2_audio_api::{Bus, PlayParams, Priority, VoiceId, VoiceUpdate};
use ss2_core::Result;
use ss2_vfs::{Vfs, VfsPath};

use crate::engine::AudioEngine;
use crate::stream::{StreamConfig, StreamHandle, StreamHub};

/// How long a track that is cut off by a restart of its own slot fades out, in milliseconds (the original cuts it; this is the mixer's
/// declick).
const RESTART_FADE_MS: f32 = 10.0;

/// What one slot should be doing (the game's `MusicSlotView`, as this crate sees it).
#[derive(Clone, Debug, PartialEq)]
pub struct MusicSlot {
    /// The track last started (a game-data path), `None` when the slot has nothing.
    pub path: Option<String>,
    /// Changes whenever the track starts from its beginning.
    pub generation: u32,
    /// The track is held where it is.
    pub paused: bool,
    /// The volume, 0 to 1.
    pub gain: f32,
    /// The track loops.
    pub looped: bool,
}

impl Default for MusicSlot {
    fn default() -> Self {
        Self {
            path: None,
            generation: 0,
            paused: false,
            gain: 0.0,
            looped: true,
        }
    }
}

/// What the player is holding, for a log line or a test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MusicStats {
    /// Slots that have a stream.
    pub streams: usize,
    /// Of those, how many are held.
    pub held: usize,
    /// Bytes of decoded audio all the streams hold (queues and mixer windows).
    pub buffered_bytes: u64,
    /// Frames decoded since the streams started.
    pub decoded_frames: u64,
    /// Blocks in which the mixer found a stream dry, in all streams still alive.
    pub underruns: u64,
    /// Slots whose looped track is gone for good (its stream failed, and so did the second try).
    pub lost: usize,
}

struct Playing {
    voice: VoiceId,
    handle: StreamHandle,
    gain: f32,
    paused: bool,
    looped: bool,
    ended_reported: bool,
    /// The track's path, to start it again.
    path: String,
    /// The second try has been made (T06-091).
    retried: bool,
    /// The looped track's voice is gone and the second try is too: the slot is silent.
    lost: bool,
}

#[derive(Default)]
struct SlotState {
    generation: u32,
    playing: Option<Playing>,
}

/// The music player. See the module documentation.
pub struct MusicPlayer {
    hub: StreamHub,
    vfs: Arc<dyn Vfs>,
    slots: Vec<SlotState>,
}

impl MusicPlayer {
    /// A player that reads tracks from `vfs`. Starts the stream worker.
    ///
    /// # Errors
    /// The worker thread cannot start.
    pub fn new(vfs: Arc<dyn Vfs>, config: StreamConfig) -> Result<Self> {
        Ok(Self {
            hub: StreamHub::new(config)?,
            vfs,
            slots: Vec::new(),
        })
    }

    /// Read tracks from `vfs` from now on (the old tracks go on playing until they are stopped).
    pub fn set_vfs(&mut self, vfs: Arc<dyn Vfs>) {
        self.vfs = vfs;
    }

    /// Bring the voices in step with `slots` (one per slot of the game's state machine, in its order). Returns the indexes of the slots
    /// whose track, one that does not loop, has played to its end since the last call.
    pub fn update(&mut self, engine: &AudioEngine, slots: &[MusicSlot]) -> Vec<usize> {
        if self.slots.len() < slots.len() {
            self.slots.resize_with(slots.len(), SlotState::default);
        }
        let mut ended = Vec::new();
        for (index, want) in slots.iter().enumerate() {
            let state = &mut self.slots[index];
            if want.generation != state.generation {
                state.generation = want.generation;
                if let Some(old) = state.playing.take() {
                    engine.stop(old.voice, RESTART_FADE_MS);
                }
                if let Some(path) = &want.path {
                    state.playing = Self::start(&self.hub, &self.vfs, engine, path, want);
                }
            }
            let Some(p) = state.playing.as_mut() else {
                continue;
            };
            if want.paused != p.paused {
                p.paused = want.paused;
                engine.set_voice_paused(p.voice, want.paused);
            }
            let gain = want.gain.clamp(0.0, 1.0);
            if (gain - p.gain).abs() > 1e-5 {
                p.gain = gain;
                let update = VoiceUpdate {
                    volume: Some(gain),
                    ..VoiceUpdate::default()
                };
                let _ = engine.update_voice(p.voice, &update);
            }
            if !p.looped && !p.ended_reported && !engine.is_playing(p.voice) {
                p.ended_reported = true;
                ended.push(index);
            }
            if p.looped && !p.lost && !engine.is_playing(p.voice) {
                // A looped track does not end: its voice is gone because its stream failed.
                let why = p
                    .handle
                    .status()
                    .failed
                    .unwrap_or_else(|| "the voice ended".to_owned());
                if p.retried {
                    tracing::warn!(
                        "music: {} failed again ({why}); that slot is silent",
                        p.path
                    );
                    p.lost = true;
                } else {
                    tracing::warn!("music: {} failed ({why}); trying once more", p.path);
                    let path = p.path.clone();
                    match Self::start(&self.hub, &self.vfs, engine, &path, want) {
                        Some(mut again) => {
                            again.retried = true;
                            state.playing = Some(again);
                        }
                        None => {
                            p.retried = true;
                            p.lost = true;
                        }
                    }
                }
            }
        }
        ended
    }

    /// Start `path` as a looping voice on the music bus outside the slots ([`ss2_audio_api::Audio::play_music`]), coming up
    /// from silence over `fade_ms`. `None` when the path is not one of the game's or the engine has stopped; a file that cannot
    /// be read is silent.
    pub fn start_track(&self, engine: &AudioEngine, path: &str, fade_ms: f32) -> Option<VoiceId> {
        let vfs_path = VfsPath::new(path)
            .map_err(|e| tracing::warn!("music: {path} is not a game-data path: {e}"))
            .ok()?;
        let (reader, _) = self.hub.open(Arc::clone(&self.vfs), &vfs_path, true);
        let params = PlayParams::sfx()
            .on_bus(Bus::Music)
            .with_priority(Priority::CRITICAL);
        engine
            .play_stream_faded(reader, &params, fade_ms)
            .map_err(|e| tracing::warn!("music: {path} not played: {e}"))
            .ok()
    }

    fn start(
        hub: &StreamHub,
        vfs: &Arc<dyn Vfs>,
        engine: &AudioEngine,
        path: &str,
        want: &MusicSlot,
    ) -> Option<Playing> {
        let vfs_path = match VfsPath::new(path) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("music: {path} is not a game-data path: {e}");
                return None;
            }
        };
        let (reader, handle) = hub.open(Arc::clone(vfs), &vfs_path, want.looped);
        let gain = want.gain.clamp(0.0, 1.0);
        let params = PlayParams::sfx()
            .on_bus(Bus::Music)
            .with_priority(Priority::CRITICAL)
            .with_volume(gain);
        match engine.play_stream(reader, &params) {
            Ok(voice) => {
                if want.paused {
                    engine.set_voice_paused(voice, true);
                }
                tracing::info!(
                    "music: playing {path} (gain {gain:.2}, looped {}, paused {})",
                    want.looped,
                    want.paused
                );
                Some(Playing {
                    voice,
                    handle,
                    gain,
                    paused: want.paused,
                    looped: want.looped,
                    ended_reported: false,
                    path: path.to_owned(),
                    retried: false,
                    lost: false,
                })
            }
            Err(e) => {
                tracing::warn!("music: {path} not played: {e}");
                None
            }
        }
    }

    /// Stop every voice, each fading out over `fade_ms`, and forget the slots (a level ended or the chapter starts over).
    pub fn stop_all(&mut self, engine: &AudioEngine, fade_ms: f32) {
        for state in &mut self.slots {
            if let Some(p) = state.playing.take() {
                engine.stop(p.voice, fade_ms);
            }
            state.generation = 0;
        }
    }

    /// What the streams hold now.
    #[must_use]
    pub fn stats(&self) -> MusicStats {
        let mut stats = MusicStats::default();
        for p in self.slots.iter().filter_map(|s| s.playing.as_ref()) {
            let status = p.handle.status();
            stats.streams += 1;
            stats.held += usize::from(p.paused);
            stats.lost += usize::from(p.lost);
            stats.buffered_bytes += p.handle.buffered_bytes();
            stats.decoded_frames += status.decoded_frames;
            stats.underruns += status.underruns;
        }
        stats
    }

    /// The stream of a slot, to look at.
    #[must_use]
    pub fn stream(&self, slot: usize) -> Option<&StreamHandle> {
        self.slots.get(slot)?.playing.as_ref().map(|p| &p.handle)
    }

    /// The voice of a slot, to look at.
    #[must_use]
    pub fn voice(&self, slot: usize) -> Option<VoiceId> {
        self.slots.get(slot)?.playing.as_ref().map(|p| p.voice)
    }
}

#[cfg(test)]
#[path = "music_tests.rs"]
mod tests;
