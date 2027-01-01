//! The mixer core (roadmap T06-006, T06-013, T06-017): **voices, buses, culling and the sum of it all as plain sample arithmetic**, with
//! no audio device and no decoder. The mixer thread of the audio engine (T06-001) or an offline renderer ([`render_offline`]) calls
//! [`Mixer::render`] for each block; decoded samples come from [`SampleBuffer`]s registered under a [`SoundId`].
//!
//! * **Voices** play a buffer with a volume, a pitch, a bus, a priority, optional looping and an optional
//!   position. A spatial voice is attenuated by distance (linearly from `min_distance` to `max_distance`, silent beyond) and panned with an
//!   equal-power law from where it is relative to the listener; a 2D voice is centred.
//! * **Resampling.** A decoded buffer whose rate is **below the mixer's** is read with the band-limited kernel of `crate::resample`
//!   (images above the source's Nyquist frequency suppressed, but for content right at it), whatever the pitch; a buffer at the mixer's rate or above, and every stream,
//!   by linear interpolation. The voice's position is in source frames either way, so loops and ends do not depend on it.
//! * **Buses** (`Master`, `Music`, `Sfx`, `Voice`, `Ui`) have user volumes (0 to 1); `Master` scales the rest. **Ducking** lowers `Music` while any
//!   `Voice` voice is audible, with an attack and a release.
//! * **Voice management** (T06-022, the original's policy). At most `max_voices` voices are mixed, by priority, then loudness, then age. A voice
//!   past the limit, below an audibility threshold, or whose sound already adds up to `max_same_sound` is **stopped** if it is a non-looped decoded
//!   one-shot (it fades out and does not return) and virtualized otherwise (a looped or streamed voice keeps advancing, so it is in step when it
//!   comes back). **`Priority::CRITICAL` voices are never limited**, and do not count against the limit. While a speech voice plays the
//!   effects are lowered by `voice_attenuation`.
//! * **Suspend** (`set_suspended`, T06-091) fades the output (all but [`Bus::Ui`]) to silence and back. Once it is silent the voices
//!   (streams too) are **held where they are** exactly as paused ones are, and go on from the same place when the output fades
//!   back in: a pause menu, a lost focus or a phone in the background does not eat a line of speech. (The original takes its sounds
//!   off the sound list in a pause, `docs/re/main-loop.md`.) A one-shot that is *started* while the output is held and has waited
//!   [`STALE_HELD_MS`] without being heard is dropped, so that a game that goes on behind an unfocused window (co-op) does not
//!   pile its sounds up; a loop waits as long as it takes, a streamed one (the music) as well (T06-093).
//! * **Environment reverb** (`set_environment`, T09-426): while the listener is in one of a level's environment boxes the effects and speech buses
//!   (not the music or the interface) are also summed apart and fed to a small reverb (`crate::reverb`); the send level fades over half a second.
//! * **Smooth**: gains change by a ramp across each block (and stops fade out), so nothing clicks.
//!
//! **Deterministic**: voices are visited in id order, all arithmetic is `f32` (the playback cursor is `f64`), nothing reads a clock: the same calls give the
//! same samples on one machine and build (across architectures the samples may differ in the last bits: golden tests compare with a tolerance, see
//! [`crate::compare()`]). Stale voice ids are harmless: operations on a finished voice do nothing.
//!
//! * **Streamed voices** (`Mixer::play_stream_as`, T06-005) play from a queue that the decoder thread of `crate::stream` fills: the mixer takes what is there
//!   and plays silence, not moving the voice on, when the queue is dry (counted in [`MixerStats::stream_underruns`]). A voice can be held
//!   (`Mixer::set_paused`: it fades out over one block, then takes nothing and does not move) and let go again.
//!
//! Not here: decoding (`decode`), the output device and its thread (`engine`, T06-001), the full reverb track (T06-007: per-source sends, the preset parameters beyond a decay, level and darkness), the Doppler effect
//! (T06-003: the original hands its sound library a velocity, but whether that library shifts the pitch is not known; `Spatial::velocity` is carried and unused),
//! occlusion (the original has none) and `impl Audio` for the mixer (it needs sound resolution by path). The distance curve is the original's own (T06-003, `docs/re/audio.md`): 1 to the hot spot, 0 from the fall-off, a straight line between.
//! The music's rules are the game's (`ss2_game::music`); `crate::music` plays them.

use crate::speakers::{MAX_GAINS, Speakers};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ss2_audio_api::{Bus, Listener, PlayParams, Priority, SoundId, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_core::{Error, Result};

use crate::mix_block::{BlockCtx, Gains, add_frame, mix_buffer};
use crate::resample::SourceKernel;
use crate::reverb::{Reverb, ReverbParams, reverb_for_environment};
use crate::stream::StreamReader;

/// The samples of a [`SampleBuffer`], as small as they can be held without changing one of them (T06-075): the original's sound
/// files hold 16 bits a sample, and a level's sounds are what fills the memory here.
#[derive(Clone, Debug, PartialEq)]
pub enum Samples {
    /// Every sample is one of 65536 steps from -1 to just under 1.
    Steps(Arc<[i16]>),
    /// Anything else (a decoded Vorbis file, a file of more than 16 bits).
    Floats(Arc<[f32]>),
}

impl Samples {
    /// How many samples, all channels counted.
    pub fn len(&self) -> usize {
        match self {
            Self::Steps(samples) => samples.len(),
            Self::Floats(samples) => samples.len(),
        }
    }

    /// The memory they take, in bytes.
    pub fn bytes(&self) -> usize {
        match self {
            Self::Steps(samples) => size_of_val(&**samples),
            Self::Floats(samples) => size_of_val(&**samples),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Sample `i`, if there is one.
    pub fn get(&self, i: usize) -> Option<f32> {
        match self {
            Self::Steps(samples) => samples.get(i).map(|s| s.value()),
            Self::Floats(samples) => samples.get(i).copied(),
        }
    }
}

impl From<Vec<f32>> for Samples {
    fn from(samples: Vec<f32>) -> Self {
        // `as` holds at the ends and makes 0 of what is no number: neither is the same again.
        let step = |s: f32| (s * STEPS) as i16;
        if samples.iter().all(|&s| step(s).value() == s) {
            Self::Steps(samples.into_iter().map(step).collect())
        } else {
            Self::Floats(samples.into())
        }
    }
}

/// The steps from 0 to 1 in a sample of 16 bits.
const STEPS: f32 = 32_768.0;

/// One sample as it is held.
pub(crate) trait Sample: Copy + Default {
    /// What the number held is multiplied by to be the sample. A power of two: a sum of many multiplied once at the end is the
    /// same to the last bit as the sum of samples.
    const SCALE: f32;

    /// The number held.
    fn held(self) -> f32;

    /// The sample as the mixer adds it up.
    #[inline]
    fn value(self) -> f32 {
        self.held() * Self::SCALE
    }
}

impl Sample for i16 {
    const SCALE: f32 = 1.0 / STEPS;

    #[inline]
    fn held(self) -> f32 {
        f32::from(self)
    }
}

impl Sample for f32 {
    const SCALE: f32 = 1.0;

    #[inline]
    fn held(self) -> f32 {
        self
    }
}

/// Decoded audio: interleaved frames of 1 (mono) or 2 (stereo) channels.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleBuffer {
    /// Frames per second of the samples.
    pub rate: u32,
    /// 1 or 2.
    pub channels: u8,
    /// Interleaved samples; its length is a multiple of `channels`.
    pub samples: Samples,
}

impl SampleBuffer {
    /// A buffer from samples. `Err` for a rate of 0, a channel count other than 1 or 2, or a length that is not a whole number of frames.
    pub fn new(rate: u32, channels: u8, samples: Vec<f32>) -> Result<Self> {
        if rate == 0
            || !(1..=2).contains(&channels)
            || !samples.len().is_multiple_of(usize::from(channels))
        {
            return Err(Error::invalid(
                "sample buffer",
                format!(
                    "rate {rate}, {channels} channels, {} samples",
                    samples.len()
                ),
            ));
        }
        Ok(Self {
            rate,
            channels,
            samples: samples.into(),
        })
    }

    /// How many frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }
}

/// How the music bus is lowered while a voice-bus voice is audible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ducking {
    /// The gain the music bus is lowered to (0 to 1; 1 turns ducking off).
    pub music_gain: f32,
    /// How long it takes to go down, in milliseconds.
    pub attack_ms: f32,
    /// How long it takes to come back up, in milliseconds.
    pub release_ms: f32,
}

impl Default for Ducking {
    /// Music down to 90 % in 50 ms, back in 400 ms: the original lowers every other sound, the music included, to the start-up
    /// script's 0.9 while a voice sound plays (an earlier version of this mixer ducked the music to 30 %, which made the level's
    /// first seconds nearly inaudible under the speech and the ambience).
    fn default() -> Self {
        Self {
            music_gain: 0.9,
            attack_ms: 50.0,
            release_ms: 400.0,
        }
    }
}

/// The original's sound count held to what its library takes, 10 to 50.
pub(crate) fn limit_of(requested: usize) -> usize {
    requested.clamp(10, 50)
}

/// What a mixer needs to know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixerConfig {
    /// Output frames per second.
    pub sample_rate: u32,
    /// The most voices mixed at once; the others are virtualized (`Priority::CRITICAL` voices do not count).
    pub max_voices: usize,
    /// Music ducking under voice-bus voices.
    pub ducking: Ducking,
    /// How long a stop with no fade, and a suspend or resume, take to fade, in milliseconds (so nothing clicks).
    pub declick_ms: f32,
    /// The most the same sound may add up to: the sum of the loudness (volume times distance gain) of the voices playing one buffer. A
    /// voice that would take the sum past it is stopped (a looped or streamed one is virtualized instead). The original's start-up
    /// script sets 5. At least 2.
    pub max_same_sound: f32,
    /// The gain the effects get while a speech voice (voice bus, volume above [`VOICE_MIN_VOLUME`]) is playing, 0.1 to 1 (the original's
    /// start-up script sets 0.9; its options screen's low setting 0.6). The music has its own ducking.
    pub voice_attenuation: f32,
}

/// A voice-bus voice quieter than this does not lower the effects (the original's threshold for a speech sound).
pub const VOICE_MIN_VOLUME: f32 = 0.1;

/// A voice whose loudness (volume times distance gain) is below this is not worth mixing: a one-shot is stopped, the others are virtualized.
pub const AUDIBLE_THRESHOLD: f32 = 0.001;

impl Default for MixerConfig {
    /// 48 kHz, 32 voices, default ducking, a 10 ms declick.
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            max_voices: 32,
            ducking: Ducking::default(),
            declick_ms: 10.0,
            max_same_sound: 5.0,
            voice_attenuation: 0.9,
        }
    }
}

/// The most voices that may exist at once (playing, virtualized or fading out).
pub const MAX_VOICES_ALIVE: usize = 1024;

/// How long a one-shot that was started while the output is suspended, and has not been heard, waits for the output to come back
/// before it is dropped as out of date, in milliseconds (T06-091).
pub const STALE_HELD_MS: f32 = 2_000.0;

/// Counters of what the mixer did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixerStats {
    /// Voices mixed in the last block.
    pub audible: usize,
    /// Voices alive but not mixed in the last block (over the limit, or out of range).
    pub virtualized: usize,
    /// Output samples that had to be clamped to the range -1 to 1, in total.
    pub clipped_samples: u64,
    /// Output frames rendered in total.
    pub frames: u64,
    /// Blocks in which a streamed voice found its decoded audio missing (the decoder thread was late) and played silence instead.
    pub stream_underruns: u64,
    /// Voices that panicked while they were mixed and were stopped for it (T07-096); the others went on.
    pub voice_panics: u64,
}

/// What a voice is doing, for tests and tools.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceState {
    /// In the buffer, in source frames.
    pub position: f64,
    /// Not mixed in the last block.
    pub virtualized: bool,
    /// Fading out to a stop.
    pub stopping: bool,
}

/// A voice's gains: left and right of the front pair, then of the rear and the side one ([`Speakers`]).
const SILENT: Gains = [0.0; MAX_GAINS];

/// Where a voice's samples come from.
enum Source {
    /// Decoded audio held whole.
    Buffer(SampleBuffer),
    /// Decoded a piece at a time by the stream worker (`crate::stream`).
    Stream(Box<StreamReader>),
}

struct Voice {
    source: Source,
    /// The sound it plays (a streamed voice has none): the same-sound cap counts by it.
    sound: Option<SoundId>,
    params: PlayParams,
    cursor: f64,
    virtualized: bool,
    /// Frames left of a fade-out, and its length; `None` while playing normally.
    stop: Option<(u64, u64)>,
    /// Frames done of a fade-in, and its length; `None` once it is at its own level.
    rise: Option<(u64, u64)>,
    gain: Gains,
    fresh: bool,
    /// A pause was asked for: the voice fades out over its next block and then holds its place.
    pause_asked: bool,
    /// The pause is complete: the voice is not mixed and does not move.
    paused: bool,
    /// The voice policy stopped it (past the limit, too quiet, or too many of the same sound): it fades out and is gone.
    cut: bool,
    /// Frames it has been held by a suspend without ever having been mixed (T06-091).
    waited: u64,
}

/// Whether the voice stands still in this block: it was paused, or the output is held and the voice is not the interface's.
fn holds(v: &Voice, output_held: bool) -> bool {
    v.paused || (output_held && v.params.bus != Bus::Ui)
}

/// Whether the voice goes on until it is stopped. A stream starts over by itself: its voice's parameters do not say so.
fn goes_on(v: &Voice) -> bool {
    v.params.looped || matches!(&v.source, Source::Stream(stream) if stream.looped())
}

impl Voice {
    fn new(source: Source, sound: Option<SoundId>, mut params: PlayParams) -> Self {
        if let Some(s) = &mut params.spatial {
            s.front_blend |= params.front_blend;
        }
        Self {
            source,
            sound,
            params,
            cursor: 0.0,
            virtualized: false,
            stop: None,
            rise: None,
            gain: SILENT,
            fresh: true,
            pause_asked: false,
            paused: false,
            cut: false,
            waited: 0,
        }
    }
}

/// The mixer. See the module documentation.
///
/// ```
/// use ss2_audio::{Mixer, MixerConfig, SampleBuffer};
/// use ss2_audio_api::{PlayParams, SoundId};
///
/// let mut mixer = Mixer::new(MixerConfig::default()).unwrap();
/// let beep = SoundId::from_raw(1).unwrap();
/// mixer.add_sound(beep, SampleBuffer::new(48_000, 1, vec![0.5; 4_800]).unwrap());
/// let voice = mixer.play(beep, &PlayParams::sfx()).unwrap();
/// let mut block = vec![0.0f32; 2 * 480];
/// mixer.render(&mut block);
/// assert!(block.iter().any(|s| *s != 0.0) && mixer.is_playing(voice));
/// ```
pub struct Mixer {
    cfg: MixerConfig,
    sounds: BTreeMap<SoundId, SampleBuffer>,
    voices: BTreeMap<VoiceId, Voice>,
    next_voice: u64,
    bus: [f32; 5],
    listener: Listener,
    duck: f32,
    suspend: f32,
    suspended: bool,
    stats: MixerStats,
    /// The environment the listener is in (T09-426) and the reverb it asks for.
    environment: Option<ReverbParams>,
    reverb: Reverb,
    /// The send level now: it moves towards the environment's over about half a second.
    reverb_level: f32,
    /// The settings the tail runs with: the environment's, kept while the tail of one that was left rings out.
    reverb_params: Option<ReverbParams>,
    /// The effects and speech of the block, summed apart for the reverb.
    send: Vec<f32>,
    /// Reads the buffers that are below the mixer's rate.
    kernel: SourceKernel,
    /// The speakers [`render_around`](Self::render_around) pans over.
    speakers: Speakers,
    /// What `send` is for the front pair, for the rear and side ones.
    send_around: Vec<f32>,
}

/// How long the reverb's send level takes to follow a change of environment, in milliseconds.
const REVERB_FADE_MS: f32 = 500.0;

fn bus_index(bus: Bus) -> usize {
    match bus {
        Bus::Master => 0,
        Bus::Music => 1,
        Bus::Sfx => 2,
        Bus::Voice => 3,
        Bus::Ui => 4,
        // A bus added later that this mixer does not know: it plays at the master volume only.
        _ => 0,
    }
}

impl Mixer {
    /// A mixer with every bus at full volume. `Err` for a sample rate of 0 or a configuration out of range.
    pub fn new(cfg: MixerConfig) -> Result<Self> {
        let d = cfg.ducking;
        let ok = cfg.sample_rate > 0
            && cfg.max_voices > 0
            && (0.0..=1.0).contains(&d.music_gain)
            && d.attack_ms.is_finite()
            && d.attack_ms >= 0.0
            && d.release_ms.is_finite()
            && d.release_ms >= 0.0
            && cfg.declick_ms.is_finite()
            && cfg.declick_ms >= 0.0
            && cfg.max_same_sound.is_finite()
            && cfg.max_same_sound >= 2.0
            && (0.1..=1.0).contains(&cfg.voice_attenuation);
        if !ok {
            return Err(Error::invalid("mixer config", format!("{cfg:?}")));
        }
        Ok(Self {
            cfg,
            sounds: BTreeMap::new(),
            voices: BTreeMap::new(),
            next_voice: 1,
            bus: [1.0; 5],
            listener: Listener::default(),
            duck: 1.0,
            suspend: 1.0,
            suspended: false,
            stats: MixerStats::default(),
            environment: None,
            reverb: Reverb::new(cfg.sample_rate),
            reverb_level: 0.0,
            reverb_params: None,
            send: Vec::new(),
            kernel: SourceKernel::new(),
            speakers: Speakers::Stereo,
            send_around: Vec::new(),
        })
    }

    /// Register decoded audio under `sound` (replacing an earlier one; voices already playing keep the old buffer).
    pub fn add_sound(&mut self, sound: SoundId, buffer: SampleBuffer) {
        self.sounds.insert(sound, buffer);
    }

    /// Forget the audio registered under `sound` (a level's sounds at unload). Voices already playing it keep their buffer and play on;
    /// a later [`play`](Self::play) of it is refused until it is added again.
    pub fn remove_sound(&mut self, sound: SoundId) {
        self.sounds.remove(&sound);
    }

    /// Start a voice. `Err` for invalid parameters, a sound that was never added, or too many voices alive ([`MAX_VOICES_ALIVE`]).
    pub fn play(&mut self, sound: SoundId, params: &PlayParams) -> Result<VoiceId> {
        self.play_as(VoiceId(self.next_voice), sound, params)
    }

    /// Start a voice under an id the caller chose (the engine thread's handle hands ids out before the mixer thread has seen the
    /// request, so the caller can name the voice at once). `Err` as for [`play`](Self::play), and for id 0 or an id in use; ids
    /// handed out by `play` afterwards stay above it (a caller must not reuse an id of a voice that has finished).
    pub fn play_as(&mut self, id: VoiceId, sound: SoundId, params: &PlayParams) -> Result<VoiceId> {
        params.validate()?;
        let buffer = self.sounds.get(&sound).cloned().ok_or_else(|| {
            Error::invalid("play", format!("sound {} was never added", sound.raw()))
        })?;
        if self.voices.len() >= MAX_VOICES_ALIVE {
            return Err(Error::invalid("play", "too many voices".to_owned()));
        }
        if id.0 == 0 || self.voices.contains_key(&id) {
            return Err(Error::invalid(
                "play",
                format!("voice id {} is taken", id.0),
            ));
        }
        self.next_voice = self.next_voice.max(id.0.saturating_add(1));
        self.voices
            .insert(id, Voice::new(Source::Buffer(buffer), Some(sound), *params));
        Ok(id)
    }

    /// Start a voice that plays a stream (`crate::stream`) under an id the caller chose. The voice waits, silent, until the worker has
    /// opened the file, and ends when a non-looping stream is over or the file could not be read. `Err` for invalid parameters, a
    /// voice id that is 0 or taken, or too many voices alive.
    pub fn play_stream_as(
        &mut self,
        id: VoiceId,
        stream: StreamReader,
        params: &PlayParams,
    ) -> Result<VoiceId> {
        params.validate()?;
        if self.voices.len() >= MAX_VOICES_ALIVE {
            return Err(Error::invalid("play", "too many voices".to_owned()));
        }
        if id.0 == 0 || self.voices.contains_key(&id) {
            return Err(Error::invalid(
                "play",
                format!("voice id {} is taken", id.0),
            ));
        }
        self.next_voice = self.next_voice.max(id.0.saturating_add(1));
        self.voices.insert(
            id,
            Voice::new(Source::Stream(Box::new(stream)), None, *params),
        );
        Ok(id)
    }

    /// Hold a voice where it is (fading it out over one block first), or let it go on. A paused streamed voice takes nothing from its
    /// stream. Does nothing for a finished voice.
    pub fn set_paused(&mut self, voice: VoiceId, paused: bool) {
        if let Some(v) = self.voices.get_mut(&voice) {
            v.pause_asked = paused;
            if !paused {
                v.paused = false;
            }
        }
    }

    /// Whether a voice is held (the pause has completed).
    pub fn is_paused(&self, voice: VoiceId) -> bool {
        self.voices.get(&voice).is_some_and(|v| v.paused)
    }

    /// Let a voice come up from silence over `fade_ms` milliseconds, counted from its first sound (a stream's from when its file is
    /// open). Asked for before the voice's first block; nothing for a length that is not above 0, or a finished voice.
    pub fn fade_in(&mut self, voice: VoiceId, fade_ms: f32) {
        if !(fade_ms.is_finite() && fade_ms > 0.0) {
            return;
        }
        let frames = self.ms_to_frames(fade_ms).max(1);
        if let Some(v) = self.voices.get_mut(&voice) {
            v.rise = Some((0, frames));
        }
    }

    /// Stop a voice, fading out over `fade_ms` milliseconds (at least the declick time). Does nothing for a finished voice.
    pub fn stop(&mut self, voice: VoiceId, fade_ms: f32) {
        let fade = if fade_ms.is_finite() {
            fade_ms.max(self.cfg.declick_ms)
        } else {
            self.cfg.declick_ms
        };
        let frames = self.ms_to_frames(fade).max(1);
        if let Some(v) = self.voices.get_mut(&voice).filter(|v| v.stop.is_none()) {
            v.stop = Some((frames, frames));
        }
    }

    /// The voice policy stops a voice: it fades out over the declick time like a stop, and does not count against the limits meanwhile.
    fn cut(&mut self, voice: VoiceId) {
        let frames = self.ms_to_frames(self.cfg.declick_ms).max(1);
        if let Some(v) = self.voices.get_mut(&voice) {
            v.cut = true;
            if v.stop.is_none() {
                v.stop = Some((frames, frames));
            }
        }
    }

    /// Stop every voice, each fading out over `fade_ms` milliseconds (at least the declick time): a level ends.
    pub fn stop_all(&mut self, fade_ms: f32) {
        let ids: Vec<VoiceId> = self.voices.keys().copied().collect();
        for id in ids {
            self.stop(id, fade_ms);
        }
    }

    /// Stop every voice but the interface's, each fading out over `fade_ms` milliseconds (at least the declick time): a level ends,
    /// and the click of the command that ended it is not the level's (T06-091).
    pub fn stop_level(&mut self, fade_ms: f32) {
        let ids: Vec<VoiceId> = self
            .voices
            .iter()
            .filter(|(_, v)| v.params.bus != Bus::Ui)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.stop(id, fade_ms);
        }
    }

    /// Whether the voice is playing (including virtualized or fading out).
    pub fn is_playing(&self, voice: VoiceId) -> bool {
        self.voices.contains_key(&voice)
    }

    /// Change a playing voice. `Err` for invalid values (nothing changes); a finished voice is ignored.
    pub fn update_voice(&mut self, voice: VoiceId, update: &VoiceUpdate) -> Result<()> {
        update.validate()?;
        if let Some(v) = self.voices.get_mut(&voice) {
            if let Some(s) = &mut v.params.spatial {
                if let Some(p) = update.position {
                    s.position = p;
                }
                if let Some(vel) = update.velocity {
                    s.velocity = vel;
                }
            }
            if let Some(vol) = update.volume {
                v.params.volume = vol;
            }
            if let Some(p) = update.pitch {
                v.params.pitch = p;
            }
        }
        Ok(())
    }

    /// Where the voice is and what it is doing.
    pub fn voice_state(&self, voice: VoiceId) -> Option<VoiceState> {
        self.voices.get(&voice).map(|v| VoiceState {
            position: v.cursor,
            virtualized: v.virtualized,
            stopping: v.stop.is_some(),
        })
    }

    /// Set the listener; an unusable one (not finite, `forward` parallel to `up`) is refused and the previous one kept.
    pub fn set_listener(&mut self, listener: &Listener) -> Result<()> {
        if !listener.is_valid() {
            return Err(Error::invalid(
                "listener",
                "not finite, or forward and up are parallel".to_owned(),
            ));
        }
        self.listener = *listener;
        Ok(())
    }

    /// Set a bus volume, clamped to 0 to 1; NaN is ignored.
    pub fn set_bus_volume(&mut self, bus: Bus, volume: f32) {
        if !volume.is_nan() {
            self.bus[bus_index(bus)] = volume.clamp(0.0, 1.0);
        }
    }

    /// A bus volume.
    pub fn bus_volume(&self, bus: Bus) -> f32 {
        self.bus[bus_index(bus)]
    }

    /// Fade the output to silence (the app is suspended or unfocused) or back. Once it is silent the voices wait where they are and
    /// go on from there when it is back (T06-091, see the module documentation). The interface bus is left alone: a pause menu's
    /// sounds are heard.
    pub fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
    }

    /// The listener is in the environment `preset` (`SfxEnvironment`, 0 for none): the effects and speech take its reverb, fading in or out
    /// over about half a second. A value the game does not define is no environment.
    pub fn set_environment(&mut self, preset: u8) {
        self.environment = reverb_for_environment(preset);
        if self.environment.is_some() {
            self.reverb_params = self.environment;
        }
    }

    /// Change the most voices mixed at once ([`MixerConfig::max_voices`]) as the original's sound count option does, kept in
    /// the library's 10 to 50. Takes effect from the next block: a lower count drops the lowest ranked voices
    /// as the limit always does.
    pub fn set_max_voices(&mut self, requested: usize) {
        self.cfg.max_voices = limit_of(requested);
    }

    /// Change how far speech lowers the effects ([`MixerConfig::voice_attenuation`]): the original's options screen switches it between
    /// 0.6 (its low voice setting) and 0.9 (high). A value outside 0.1 to 1 (or not a number) is held to that range.
    pub fn set_voice_attenuation(&mut self, attenuation: f32) {
        self.cfg.voice_attenuation = if attenuation.is_finite() {
            attenuation.clamp(0.1, 1.0)
        } else {
            MixerConfig::default().voice_attenuation
        };
    }

    /// A new mixer for one whose rendering panicked (T07-096): the registered sounds, the buses, the listener, the environment, the
    /// speakers and the settings are taken over from `self`, and with `keep_voices` the looped and the streamed voices too (the music
    /// and the ambient loops), which start again from silence and fade in; one-shot sounds are not (they are short and the
    /// panic may have been theirs). The old mixer is left without those parts. `Err` only if its configuration is no longer valid.
    pub(crate) fn renewed(&mut self, keep_voices: bool) -> Result<Self> {
        let mut fresh = Self::new(self.cfg)?;
        fresh.sounds = std::mem::take(&mut self.sounds);
        fresh.bus = self.bus;
        fresh.listener = self.listener;
        fresh.suspended = self.suspended;
        fresh.suspend = if self.suspend.is_finite() {
            self.suspend
        } else {
            1.0
        };
        fresh.environment = self.environment;
        fresh.reverb_params = self.reverb_params;
        fresh.speakers = self.speakers;
        fresh.next_voice = self.next_voice;
        fresh.stats = self.stats;
        if keep_voices {
            for (id, mut voice) in std::mem::take(&mut self.voices) {
                let keeps = voice.params.looped || matches!(voice.source, Source::Stream(_));
                if !keeps || voice.cut {
                    continue;
                }
                voice.fresh = true;
                voice.gain = SILENT;
                voice.virtualized = false;
                fresh.voices.insert(id, voice);
            }
        }
        Ok(fresh)
    }

    /// What the mixer has done so far.
    pub fn stats(&self) -> MixerStats {
        self.stats
    }

    /// How many voices are alive.
    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    fn ms_to_frames(&self, ms: f32) -> u64 {
        (f64::from(ms) * f64::from(self.cfg.sample_rate) / 1000.0).round() as u64
    }

    /// The bus gain a voice sees: its bus times master (the master bus itself once), times the ducking of music.
    fn bus_gain(&self, bus: Bus) -> f32 {
        let i = bus_index(bus);
        let base = if i == 0 {
            self.bus[0]
        } else {
            self.bus[0] * self.bus[i]
        };
        if i == 1 { base * self.duck } else { base }
    }

    /// Distance attenuation and equal-power pan of a voice: (gain, pan -1 to 1).
    fn spatialize(&self, params: &PlayParams) -> (f32, f32) {
        let Some(s) = params.spatial else {
            return (1.0, 0.0);
        };
        let to = s.position - self.listener.position;
        let distance = to.length();
        let gain = if distance <= s.min_distance {
            1.0
        } else if distance >= s.max_distance {
            0.0
        } else {
            1.0 - (distance - s.min_distance) / (s.max_distance - s.min_distance)
        };
        let right = self
            .listener
            .forward
            .cross(self.listener.up)
            .normalize_or_zero();
        let pan = if distance > 1e-6 {
            let dir = to / distance;
            if s.front_blend {
                let t = front_blend_amount(distance, s.min_distance, s.max_distance);
                blended_pan(dir, self.listener.forward.normalize_or_zero(), right, t)
            } else {
                dir.dot(right).clamp(-1.0, 1.0)
            }
        } else {
            0.0
        };
        (gain, pan)
    }

    /// The speakers positional voices are panned over by [`render_around`](Self::render_around) (stereo at first).
    pub fn set_speakers(&mut self, speakers: Speakers) {
        self.speakers = speakers;
    }

    /// The direction of a placed voice from the listener: radians from straight ahead (positive to the right), and how much of
    /// the direction is horizontal (0 overhead, 1 level with the listener).
    fn direction(&self, params: &PlayParams) -> (f32, f32) {
        let Some(s) = params.spatial else {
            return (0.0, 0.0);
        };
        let to = s.position - self.listener.position;
        let distance = to.length();
        let forward = self.listener.forward.normalize_or_zero();
        let right = forward.cross(self.listener.up).normalize_or_zero();
        let up = right.cross(forward);
        let ahead = up.cross(right);
        if distance <= 1e-6 {
            return (0.0, 1.0);
        }
        let dir = to / distance;
        let (x, z) = (dir.dot(right), dir.dot(ahead));
        let mut azimuth = x.atan2(z);
        if s.front_blend {
            azimuth *= front_blend_amount(distance, s.min_distance, s.max_distance);
        }
        (azimuth, x.hypot(z).min(1.0))
    }

    /// Render the next block of interleaved stereo frames into `out` (its length should be even; an odd last sample is left silent).
    pub fn render(&mut self, out: &mut [f32]) {
        self.render_around(out, &mut []);
    }

    /// [`render`](Self::render) over the speakers of [`set_speakers`](Self::set_speakers): `out` takes the front pair and
    /// `around` the others, one block the size of `out` for each (rear, then side). Stereo, or an `around` too short for the
    /// speakers, renders stereo and leaves `around` silent.
    pub fn render_around(&mut self, out: &mut [f32], around: &mut [f32]) {
        out.fill(0.0);
        around.fill(0.0);
        let fed = (self.speakers.pairs() - 1) * out.len();
        let (speakers, around) = match around.get_mut(..fed) {
            Some(around) => (self.speakers, around),
            None => (Speakers::Stereo, <&mut [f32]>::default()),
        };
        let frames = out.len() / 2;
        if frames == 0 {
            return;
        }
        let dt_ms = frames as f32 * 1000.0 / self.cfg.sample_rate as f32;
        let declick_frames = self.ms_to_frames(self.cfg.declick_ms).max(1) as f32;
        // Suspend ramp: towards 0 or 1 at the declick rate.
        let suspend_target = if self.suspended { 0.0 } else { 1.0 };
        let suspend_from = self.suspend;
        let step = frames as f32 / declick_frames;
        self.suspend = if suspend_target > suspend_from {
            (suspend_from + step).min(1.0)
        } else if suspend_target < suspend_from {
            (suspend_from - step).max(0.0)
        } else {
            suspend_from
        };
        let suspend_to = self.suspend;

        // Pass 1: what each voice would sound like (before the limit). While a speech voice plays, the effects are lowered.
        struct Candidate {
            id: VoiceId,
            priority: Priority,
            /// Volume times distance gain (times the attenuation by speech): what the voice policy ranks and counts by. The bus
            /// volumes are left out, so a quiet setting does not change which sounds play.
            loudness: f32,
            audibility: f32,
            gains: Gains,
            /// A one-shot of a decoded buffer: the policy stops it; any other is virtualized.
            stoppable: bool,
            sound: Option<SoundId>,
        }
        // T06-091: the output has faded out and stays so: the voices (but the interface's) stand still, as paused ones do.
        let output_held = self.suspended && suspend_from == 0.0;
        let mut spoken = false;
        for v in self.voices.values() {
            if holds(v, output_held) || v.cut || v.stop.is_some() {
                continue;
            }
            if v.params.bus == Bus::Voice && v.params.volume > VOICE_MIN_VOLUME {
                let (distance_gain, _) = self.spatialize(&v.params);
                spoken |= v.params.volume * distance_gain * self.bus_gain(Bus::Voice) > 0.0;
            }
        }
        let attenuation = if spoken {
            self.cfg.voice_attenuation
        } else {
            1.0
        };
        let mut candidates: Vec<Candidate> = Vec::with_capacity(self.voices.len());
        let mut doomed: BTreeMap<VoiceId, Gains> = BTreeMap::new();
        for (id, v) in &self.voices {
            if holds(v, output_held) {
                continue;
            }
            if v.cut {
                // Stopped by the policy: it keeps its level while it fades out, and no longer counts.
                doomed.insert(*id, v.gain);
                continue;
            }
            let (distance_gain, pan) = self.spatialize(&v.params);
            let lowered = if v.params.bus == Bus::Sfx {
                attenuation
            } else {
                1.0
            };
            let loudness = v.params.volume * distance_gain * lowered;
            let level = loudness * self.bus_gain(v.params.bus);
            // The music bus is not panned: a 2D track plays as it is (the original does not pan its stereo music; the equal-power
            // law would take 3 dB off the centre).
            let unpanned = v.params.bus == Bus::Music && v.params.spatial.is_none();
            let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let sides = if unpanned {
                [1.0, 1.0]
            } else {
                [angle.cos(), angle.sin()]
            };
            // A voice that is being paused ramps to silence over this block, and is held after it.
            let held = if v.pause_asked { 0.0 } else { 1.0 };
            let around_the_listener = (speakers != Speakers::Stereo && v.params.spatial.is_some())
                .then(|| self.direction(&v.params))
                .and_then(|(azimuth, horizontal)| speakers.around(azimuth, horizontal));
            let mut gains = SILENT;
            match around_the_listener {
                Some(shares) => {
                    for (gain, share) in gains.iter_mut().zip(shares) {
                        *gain = level * share * held;
                    }
                }
                None => {
                    gains[0] = level * sides[0] * held;
                    gains[1] = level * sides[1] * held;
                }
            }
            candidates.push(Candidate {
                id: *id,
                priority: v.params.priority,
                loudness,
                audibility: level,
                gains,
                stoppable: !v.params.looped && matches!(v.source, Source::Buffer(_)),
                sound: v.sound,
            });
        }
        // Pass 2: who is mixed. Critical voices always. The others, in order of priority, loudness and age: a voice is mixed while there is
        // room (the limit), it is audible (above a threshold) and the same sound does not add up to too much. The rest are stopped, as the
        // original does, when they are one-shots; a looped or streamed voice is virtualized so it is in sync when it can be heard again.
        let mut audible: BTreeMap<VoiceId, Gains> = doomed;
        let mut contenders: Vec<&Candidate> = Vec::new();
        for c in &candidates {
            if c.priority == Priority::CRITICAL {
                audible.insert(c.id, c.gains);
            } else {
                contenders.push(c);
            }
        }
        contenders.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(b.loudness.total_cmp(&a.loudness))
                .then(a.id.cmp(&b.id))
        });
        let mut taken = 0usize;
        let mut per_sound: BTreeMap<SoundId, f32> = BTreeMap::new();
        let mut to_stop: Vec<VoiceId> = Vec::new();
        for c in contenders {
            let sum = c
                .sound
                .map_or(0.0, |s| per_sound.get(&s).copied().unwrap_or(0.0));
            let fits = taken < self.cfg.max_voices
                && c.loudness >= AUDIBLE_THRESHOLD
                && c.audibility > 0.0
                && sum + c.loudness <= self.cfg.max_same_sound;
            if fits {
                taken += 1;
                if let Some(s) = c.sound {
                    per_sound.insert(s, sum + c.loudness);
                }
                audible.insert(c.id, c.gains);
            } else if c.stoppable {
                to_stop.push(c.id);
            }
        }
        for id in to_stop {
            self.cut(id);
            if let Some(v) = self.voices.get(&id) {
                audible.insert(id, v.gain);
            }
        }
        let mut any_voice_bus_audible = false;
        for (id, gains) in &audible {
            if self
                .voices
                .get(id)
                .is_some_and(|v| v.params.bus == Bus::Voice && !v.cut)
                && gains.iter().any(|g| *g > 0.0)
            {
                any_voice_bus_audible = true;
            }
        }

        // Ducking: move the music duck gain towards its target by the time constant.
        let d = self.cfg.ducking;
        let (target, ms) = if any_voice_bus_audible {
            (d.music_gain, d.attack_ms)
        } else {
            (1.0, d.release_ms)
        };
        if ms <= 0.0 {
            self.duck = target;
        } else {
            let alpha = (dt_ms / ms).min(1.0);
            self.duck += (target - self.duck) * alpha;
        }

        // The reverb: while there is an environment or a tail left, the effects and speech are summed apart as well and the tail is added.
        let reverb_target = self.environment.map_or(0.0, |p| p.send);
        let use_send = self.reverb_params.is_some()
            && (reverb_target > 0.0 || self.reverb_level > 0.0 || self.reverb.ringing());
        let mut send = std::mem::take(&mut self.send);
        let mut send_around = std::mem::take(&mut self.send_around);
        if use_send {
            send.clear();
            send.resize(out.len(), 0.0);
            send_around.clear();
            send_around.resize(around.len(), 0.0);
        }

        // Pass 3: mix the audible voices, advance the others.
        let mut finished: Vec<VoiceId> = Vec::new();
        let (mut audible_count, mut virtual_count) = (0usize, 0usize);
        let mixer_rate = f64::from(self.cfg.sample_rate);
        let kernel = &self.kernel;
        let stale_frames = self.ms_to_frames(STALE_HELD_MS);
        let declick = self.ms_to_frames(self.cfg.declick_ms).max(1);
        for (id, v) in &mut self.voices {
            if holds(v, output_held) {
                // Held: nothing is mixed and nothing moves; a stop still runs its course.
                if !v.paused && v.fresh && !goes_on(v) && v.stop.is_none() {
                    // Started in the suspend and not heard: it is out of date after a while.
                    v.waited += frames as u64;
                    if v.waited > stale_frames {
                        v.stop = Some((declick, declick));
                    }
                }
                if let Some((left, _)) = v.stop.as_mut() {
                    *left = left.saturating_sub(frames as u64);
                    if *left == 0 {
                        finished.push(*id);
                    }
                }
                continue;
            }
            let target = audible.get(id).copied();
            v.virtualized = target.is_none();
            let mixing = target.is_some();
            if mixing {
                audible_count += 1;
            } else {
                virtual_count += 1;
            }
            let mut target = target.unwrap_or(SILENT);
            // A fade-in: this block climbs to the share of the level it is due by the block's end.
            let rise = v
                .rise
                .map(|(done, total)| ((done + frames as u64).min(total), total));
            if let Some((done, total)) = rise {
                target = target.map(|g| g * (done as f64 / total as f64) as f32);
            }
            if v.fresh {
                // A new voice starts at its gain (with the declick fade-in below) rather than ramping from zero over the block.
                v.gain = SILENT;
                v.fresh = false;
            }
            // The interface bus is heard while the rest is suspended (the pause menu's clicks).
            let (suspend_from, suspend_to) = if v.params.bus == Bus::Ui {
                (1.0, 1.0)
            } else {
                (suspend_from, suspend_to)
            };
            let ctx = BlockCtx {
                frames,
                mixer_rate,
                mixing,
                from: v.gain,
                target,
                suspend_from,
                suspend_to,
            };
            let mut waiting = false;
            let (sink, sink_around): (&mut [f32], &mut [f32]) =
                if use_send && matches!(v.params.bus, Bus::Sfx | Bus::Voice) {
                    (&mut send, &mut send_around)
                } else {
                    (&mut *out, &mut *around)
                };
            // T07-096: one voice that panics (a damaged buffer, a stream in a state nobody foresaw) costs that voice and nothing
            // else. `catch_unwind` has no cost when nothing panics.
            let mixed = catch_unwind(AssertUnwindSafe(|| match &mut v.source {
                Source::Buffer(buffer) => (
                    mix_buffer(
                        buffer,
                        kernel,
                        &v.params,
                        &mut v.cursor,
                        &mut v.stop,
                        &ctx,
                        (sink, sink_around),
                    ),
                    false,
                    false,
                ),
                Source::Stream(stream) => {
                    let block = mix_stream(
                        stream,
                        &v.params,
                        &mut v.cursor,
                        &mut v.stop,
                        &ctx,
                        (sink, sink_around),
                    );
                    (block.ended, block.waiting, block.starved)
                }
            }));
            let done = match mixed {
                Ok((ended, is_waiting, starved)) => {
                    waiting = is_waiting;
                    self.stats.stream_underruns += u64::from(starved);
                    ended
                }
                Err(panic) => {
                    self.stats.voice_panics += 1;
                    tracing::warn!(
                        "audio: voice {} ({}) panicked while it was mixed ({}); that voice is stopped, the others go on",
                        id.0,
                        v.sound.map_or_else(
                            || "a stream".to_owned(),
                            |s| format!("sound {}", s.raw())
                        ),
                        ss2_core::crash::payload_message(&*panic)
                    );
                    true
                }
            };
            if waiting {
                // A stream whose file is not open yet has made no sound: it fades in when it has some.
                v.fresh = true;
            } else {
                v.gain = target;
                v.rise = rise.filter(|(done, total)| done < total);
            }
            if v.pause_asked {
                v.paused = true;
            }
            if done || v.stop.is_some_and(|(left, _)| left == 0) {
                finished.push(*id);
            }
        }
        for id in finished {
            self.voices.remove(&id);
        }
        if use_send {
            for (o, s) in out.iter_mut().zip(&send) {
                *o += *s;
            }
            for (o, s) in around.iter_mut().zip(&send_around) {
                *o += *s;
            }
            // The reverb is fed by every speaker's share and sounds on the front pair.
            for pair in send_around.chunks_exact(out.len()) {
                for (s, a) in send.iter_mut().zip(pair) {
                    *s += *a;
                }
            }
            let from = self.reverb_level;
            let alpha = (dt_ms / REVERB_FADE_MS).min(1.0);
            self.reverb_level += (reverb_target - from) * alpha;
            if self.reverb_level < 1e-4 && reverb_target == 0.0 {
                self.reverb_level = 0.0;
            }
            if let Some(params) = self.environment.or(self.reverb_params) {
                // A suspend silences the tail with the rest, not only what feeds it.
                self.reverb.process(
                    &send,
                    out,
                    &params,
                    from * suspend_from,
                    self.reverb_level * suspend_to,
                );
            }
        }
        self.send = send;
        self.send_around = send_around;
        for s in out.iter_mut().chain(around.iter_mut()) {
            if s.abs() > 1.0 {
                *s = s.clamp(-1.0, 1.0);
                self.stats.clipped_samples += 1;
            }
        }
        self.stats.audible = audible_count;
        self.stats.virtualized = virtual_count;
        self.stats.frames += frames as u64;
    }
}

/// What a block of a streamed voice came to.
#[derive(Default)]
struct StreamBlock {
    /// The stream is over, or failed: the voice ends.
    ended: bool,
    /// The file is not open yet: nothing sounded.
    waiting: bool,
    /// The queue ran dry.
    starved: bool,
}

/// One block of a voice that plays a stream. The decoded frames come from the stream's queue; when it is dry (or the file is not open
/// yet) the block is silent and the voice does not move on.
fn mix_stream(
    stream: &mut StreamReader,
    params: &PlayParams,
    cursor: &mut f64,
    stop: &mut Option<(u64, u64)>,
    ctx: &BlockCtx,
    (out, around): (&mut [f32], &mut [f32]),
) -> StreamBlock {
    let Some((rate, channels)) = stream.format() else {
        // Not open yet: wait, unless it never will be.
        if stream.failed() {
            return StreamBlock {
                ended: true,
                ..StreamBlock::default()
            };
        }
        if let Some((left, _)) = stop.as_mut() {
            *left = left.saturating_sub(ctx.frames as u64);
        }
        return StreamBlock {
            waiting: true,
            ..StreamBlock::default()
        };
    };
    let channels = usize::from(channels);
    let step = f64::from(params.pitch) * f64::from(rate) / ctx.mixer_rate;
    let last = (*cursor + step * ctx.frames as f64) as u64 + 2;
    let over = stream.fill_to(last, channels);
    let mut starved = false;
    let mut ended = false;
    for f in 0..ctx.frames {
        let i = *cursor as u64;
        let have_end = stream.available_end(channels);
        if i >= have_end {
            if over {
                ended = true;
            } else {
                starved = true;
            }
            break;
        }
        if ctx.mixing {
            let gains: Gains = ctx.gains(f, stop);
            let frac = (*cursor - i as f64) as f32;
            let next = if i + 1 < have_end { i + 1 } else { i };
            let l = stream.sample(i, 0, channels) * (1.0 - frac)
                + stream.sample(next, 0, channels) * frac;
            let r = stream.sample(i, 1, channels) * (1.0 - frac)
                + stream.sample(next, 1, channels) * frac;
            add_frame(out, around, f, [l, r], &gains);
        } else if let Some((left, _)) = stop.as_mut() {
            *left = left.saturating_sub(1);
        }
        *cursor += step;
    }
    if starved {
        stream.note_underrun();
    }
    stream.release_before(*cursor as u64, channels);
    StreamBlock {
        ended,
        waiting: false,
        starved,
    }
}

/// Render `frames` frames of stereo audio from `mixer` in blocks of `block_frames`, as interleaved samples (the offline renderer: golden-audio
/// tests and capture). The same mixer state, frame count and block size give the same samples.
pub fn render_offline(mixer: &mut Mixer, frames: usize, block_frames: usize) -> Vec<f32> {
    let block = block_frames.max(1);
    let mut out = vec![0.0f32; frames * 2];
    let mut done = 0;
    while done < frames {
        let n = block.min(frames - done);
        mixer.render(&mut out[done * 2..(done + n) * 2]);
        done += n;
    }
    out
}

/// How far a voice's direction has moved from the listener's front towards where it is (T06-049, the original's channel update):
/// 0 inside the hot spot, 1 at a third of the way to the fall-off and beyond, linear in between. A range without a span is 1.
pub fn front_blend_amount(distance: f32, hot_spot: f32, fall_off: f32) -> f32 {
    let span = fall_off - hot_spot;
    if span <= 0.0 {
        return 1.0;
    }
    (((distance - hot_spot) / span) * 3.0).clamp(0.0, 1.0)
}

/// The pan (-1 left to 1 right) of a voice in unit direction `dir` once its direction is turned from `front` towards `dir` by the
/// fraction `t` of the angle between them (a spherical blend, as the original does); `right` is the listener's unit right.
pub fn blended_pan(dir: Vec3, front: Vec3, right: Vec3, t: f32) -> f32 {
    let side = dir.dot(right);
    let angle = dir.dot(front).clamp(-1.0, 1.0).acos();
    let sin = angle.sin();
    let blended = if sin < 1e-4 {
        // Straight ahead or straight behind: nothing to turn through, so the side stays what it is.
        side * t
    } else {
        side * (t * angle).sin() / sin
    };
    blended.clamp(-1.0, 1.0)
}
