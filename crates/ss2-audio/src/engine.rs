//! The audio engine (T06-001): the **mixer thread** that owns a [`Mixer`], renders it ahead of the device into a ring, converts the
//! sample rate, and keeps an output device alive; plus the [`AudioEngine`] handle the game talks to.
//!
//! ```text
//!  game thread ──commands──▶ mixer thread ──mix block──▶ Resampler ──device-rate frames──▶ ring ──▶ device callback ──▶ speakers
//!  (AudioEngine)             (owns Mixer,                (mixer rate → device rate)        (atomics)  (no alloc, no lock)
//!                             opens, watches, reopens)
//! ```
//!
//! * **One fixed mixing rate** (44.1 kHz by default, what the original starts its sound library at) whatever the device does: the
//!   mixer never learns the device's rate, the resampler converts at the end. Sources at other rates are converted by the mixer.
//! * **Mix-ahead.** The thread keeps the ring filled to a target latency (40 ms by default) by rendering blocks of 256 frames and wakes
//!   about twice per block. A device that runs dry (an *underrun*) makes the target longer by 10 ms, up to a cap, so a slow machine
//!   settles on a latency that does not crackle. It gives a step back after every 30 s without an underrun, and an underrun while the
//!   sound is held (a loading screen, a pause) or in the first second after it comes back does not count (T06-091, `crate::adapt`).
//! * **Device loss and change.** Each tick the backend says whether the device is alive. When it is lost (unplugged, driver reset,
//!   stalled) the engine closes it and keeps the mixer running **by the wall clock into nothing**, so one-shot voices still end
//!   on time and loops stay in place, and tries to open the default device again with a growing delay (0.25 s up to 5 s). A new device
//!   may have another rate; a new resampler and ring are made for it and the output fades in over the declick time.
//! * **No device at all** (a server, a machine without sound, `--smoke-frames`): the same state, just never leaving it.
//! * **Start-up does not wait for the device.** Opening a sound card takes from a few to several hundred milliseconds (about 0.9 s
//!   for the WASAPI device of the machine this was written on), so [`AudioEngine::start`] returns at once and the first open
//!   happens on the mixer thread; [`AudioEngine::wait_ready`] waits for that first attempt where a tool wants to know.
//! * **Shutdown** fades the output to silence, lets the device play the tail out, then closes it.
//!
//! The [`AudioEngine`] methods never wait for the device. They take a short lock held also by the mixer thread, and queue a command that
//! takes effect at the next block.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ss2_audio_api::{Bus, Listener, PlayParams, SoundId, VoiceId, VoiceUpdate};
use ss2_core::{Error, Result};

use crate::adapt::{self, Moment};
use crate::device::{
    CpalBackend, DeviceCounters, DeviceHealth, DeviceRequest, NullDevice, OpenedDevice,
    OutputBackend,
};
use crate::device_list::DeviceList;
use crate::mixer::{Mixer, MixerConfig, MixerStats, SampleBuffer};
use crate::resample::Resampler;
use crate::ring::{RingWriter, frame_ring};
use crate::speakers::{MAX_PAIRS, Speakers};
use crate::stream::StreamReader;

/// The mixing rate of the original's sound library at start-up.
pub const ORIGINAL_MIX_RATE: u32 = 44_100;
/// The original's default for the most sounds playing at once (its option screen offers 10 to 30; the library clamps to 10 to 50).
pub const ORIGINAL_MAX_SOUNDS: usize = 25;
/// The ring between the threads, in frames (1.5 s at 44.1 kHz): longer than any latency that the engine will ask for.
const RING_FRAMES: usize = 65_536;
/// The mix-ahead the engine starts with, in milliseconds. A phone's mixer thread shares few cores with the loader and the renderer
/// and its audio path buffers more of its own, so it starts well ahead (T03-090); a PC keeps the original 40 ms.
#[cfg(target_os = "android")]
const DEFAULT_LATENCY_MS: f32 = 120.0;
#[cfg(not(target_os = "android"))]
const DEFAULT_LATENCY_MS: f32 = 40.0;
/// The most the mix-ahead grows to when the device runs dry.
#[cfg(target_os = "android")]
const DEFAULT_MAX_LATENCY_MS: f32 = 400.0;
#[cfg(not(target_os = "android"))]
const DEFAULT_MAX_LATENCY_MS: f32 = 200.0;
/// The device buffer asked for, in frames. On Linux the callback runs as an ordinary thread, and with 256 frames a tone crackled
/// through PulseAudio and PipeWire while the processor was busy, and broke up all the time where PipeWire works in steps of 1024;
/// with 512 both were clean (T06-026).
#[cfg(target_os = "linux")]
const DEFAULT_DEVICE_BUFFER: u32 = 512;
#[cfg(not(target_os = "linux"))]
const DEFAULT_DEVICE_BUFFER: u32 = 256;
/// The most the device buffer grows to. Elsewhere than on Linux it stays: nothing of the kind was measured there.
#[cfg(target_os = "linux")]
const MAX_DEVICE_BUFFER: u32 = 2048;
#[cfg(not(target_os = "linux"))]
const MAX_DEVICE_BUFFER: u32 = DEFAULT_DEVICE_BUFFER;
/// The device is opened again with twice the buffer after this many late calls within [`UNDERRUN_REPORT_SECS`].
const LATE_CALLS: u64 = 3;
/// What is mixed ahead beyond the most the device can take at once, in milliseconds.
const LATENCY_MARGIN_MS: f32 = 10.0;
/// How often the log gets a line about the device running dry, in seconds.
const UNDERRUN_REPORT_SECS: u64 = 10;
/// At most this many blocks are rendered in one tick, so a stall cannot turn into a long burst of work.
const MAX_BLOCKS_PER_TICK: usize = 32;
/// How many times the mixer is made anew after a panic within [`RESTART_WINDOW`] before the engine gives up and stays silent.
const MAX_RESTARTS: usize = 3;
/// The time in which [`MAX_RESTARTS`] counts: a panic now and then in a long session does not use the restarts up.
const RESTART_WINDOW: Duration = Duration::from_secs(60);

/// How the engine is set up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineConfig {
    /// The mixer: its `sample_rate` is the fixed mixing rate, `max_voices` the most sounds mixed at once.
    pub mixer: MixerConfig,
    /// Frames the mixer renders at a time.
    pub block_frames: usize,
    /// How far ahead of the device the ring is kept filled, in milliseconds.
    pub latency_ms: f32,
    /// The most the latency grows to answer underruns.
    pub max_latency_ms: f32,
    /// The device buffer to ask for, in frames at the device rate (the driver may clamp it); 0 is the driver's own.
    pub device_buffer_frames: u32,
    /// The most the device buffer grows to when the system calls for audio too late; no more than `device_buffer_frames`: it
    /// stays as it is.
    pub max_device_buffer_frames: u32,
}

impl Default for EngineConfig {
    /// 44.1 kHz mixing, 25 voices (the original's defaults), 256-frame blocks (5.8 ms), 40 ms of mix-ahead growing to 200 ms,
    /// a 256-frame device buffer (512 on Linux).
    fn default() -> Self {
        Self {
            mixer: MixerConfig {
                sample_rate: ORIGINAL_MIX_RATE,
                max_voices: ORIGINAL_MAX_SOUNDS,
                ..MixerConfig::default()
            },
            block_frames: 256,
            latency_ms: DEFAULT_LATENCY_MS,
            max_latency_ms: DEFAULT_MAX_LATENCY_MS,
            device_buffer_frames: DEFAULT_DEVICE_BUFFER,
            max_device_buffer_frames: MAX_DEVICE_BUFFER,
        }
    }
}

impl EngineConfig {
    /// The most sounds at once the way the original's library limits the setting: at least 10 and at most 50.
    pub fn with_original_voice_limit(mut self, requested: usize) -> Self {
        self.mixer.max_voices = crate::mixer::limit_of(requested);
        self
    }

    fn validate(&self) -> Result<()> {
        let ok = self.block_frames >= 16
            && self.block_frames <= 8192
            && self.latency_ms.is_finite()
            && self.latency_ms >= 1.0
            && self.max_latency_ms.is_finite()
            && self.max_latency_ms >= self.latency_ms;
        if ok {
            Ok(())
        } else {
            Err(Error::invalid("audio engine config", format!("{self:?}")))
        }
    }
}

/// Where the output is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceState {
    /// An output device is open and being fed.
    Open {
        /// Its name.
        name: String,
        /// Its rate, frames per second.
        sample_rate: u32,
        /// Its channels.
        channels: u16,
    },
    /// No device: the mixer runs by the clock into nothing and the engine keeps trying to open one.
    Closed {
        /// Why (the last error).
        reason: String,
    },
}

/// What the engine is doing, for the log, the console and tests.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineStatus {
    /// The device.
    pub device: DeviceState,
    /// The current mix-ahead in milliseconds (grows with underruns).
    pub latency_ms: f32,
    /// Times the device ran out of audio.
    pub underruns: u64,
    /// Times the system called for audio too late, after the device had played all it held ([`DeviceCounters::late`]).
    pub late: u64,
    /// Times an open device was lost.
    pub device_losses: u64,
    /// Times a device was opened (the first one counts).
    pub device_opens: u64,
    /// Frames the mixer has rendered (at the mixing rate), to the device or to nothing.
    pub rendered_frames: u64,
    /// The time from the open device's data callback to the moment that audio plays, in milliseconds: the audio API's own
    /// prediction, not a measurement, and without the mix-ahead. `None` when it says nothing.
    pub output_delay_ms: Option<f32>,
    /// What the mixer reports for its last block.
    pub mixer: MixerStats,
    /// Times the mixer was made anew after a panic in the mixer thread (T07-096).
    pub restarts: u32,
    /// Why the engine stopped making sound for good: the mixer panicked more often than the restarts allow in a minute.
    /// `None` while the engine is working.
    pub gave_up: Option<String>,
}

enum Command {
    AddSound(SoundId, SampleBuffer),
    RemoveSound(SoundId),
    /// The last number is the length of a fade-in in milliseconds, 0 for none.
    Play(VoiceId, SoundId, PlayParams, f32),
    PlayStream(VoiceId, Box<StreamReader>, PlayParams, f32),
    Pause(VoiceId, bool),
    Stop(VoiceId, f32),
    StopAll(f32),
    StopLevel(f32),
    Update(VoiceId, VoiceUpdate),
    Listener(Listener),
    BusVolume(Bus, f32),
    Suspend(bool),
    Environment(u8),
    VoiceAttenuation(f32),
    MaxVoices(usize),
    Device(Option<String>),
    Shutdown,
}

struct Shared {
    /// Voices that were asked for and have not ended: the sequence number of the command that started each. Sends happen under this
    /// lock so that the sequence is the channel's order.
    live: Mutex<LiveVoices>,
    sounds: Mutex<BTreeSet<SoundId>>,
    bus: [AtomicU32; 5],
    next_voice: AtomicU64,
    status: Mutex<EngineStatus>,
    counters: Arc<DeviceCounters>,
    /// The first attempt to open a device has finished (whatever came of it).
    ready: AtomicBool,
}

#[derive(Default)]
struct LiveVoices {
    voices: BTreeMap<VoiceId, u64>,
    sent: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn bus_slot(bus: Bus) -> usize {
    match bus {
        Bus::Master => 0,
        Bus::Music => 1,
        Bus::Sfx => 2,
        Bus::Voice => 3,
        Bus::Ui => 4,
        _ => 0,
    }
}

/// The handle the game uses. Dropping it shuts the engine down (see [`shutdown`](Self::shutdown)).
pub struct AudioEngine {
    tx: Sender<Command>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Lists the output devices that can be chosen (kept for a few seconds, `crate::device_list`).
    devices: DeviceList,
}

impl AudioEngine {
    /// Start the engine on the **default output device** (through `cpal`). With no device, or when it is lost, the engine runs
    /// silently and keeps trying; [`status`](Self::status) says which.
    ///
    /// # Errors
    /// For an unusable configuration or when the thread cannot be started.
    pub fn start_default(cfg: EngineConfig) -> Result<Self> {
        Self::start_default_on(cfg, None)
    }

    /// [`start_default`](Self::start_default) on the output device named `device` (`None`: the default), as
    /// [`set_output_device`](Self::set_output_device) would choose it, without opening the default first.
    ///
    /// # Errors
    /// As [`start_default`](Self::start_default).
    pub fn start_default_on(cfg: EngineConfig, device: Option<String>) -> Result<Self> {
        let mut engine = Self::start_on(cfg, device, || Box::new(CpalBackend::new()))?;
        engine.devices = DeviceList::new(Arc::new(CpalBackend::output_device_names));
        Ok(engine)
    }

    /// Start the engine on a [`NullDevice`]: headless, for servers and tests.
    ///
    /// # Errors
    /// As [`start_default`](Self::start_default).
    pub fn start_null(cfg: EngineConfig, device: &NullDevice) -> Result<Self> {
        let backend = device.backend();
        let mut engine = Self::start(cfg, move || Box::new(backend) as Box<dyn OutputBackend>)?;
        let device = device.clone();
        engine.devices = DeviceList::new(Arc::new(move || device.device_names()));
        Ok(engine)
    }

    /// Start the engine on any backend. The backend is made on the mixer thread (a real device's stream may not leave the thread
    /// that made it), and the first attempt to open the device is made there too: this returns at once ([`wait_ready`](Self::wait_ready)).
    ///
    /// # Errors
    /// As [`start_default`](Self::start_default).
    pub fn start(
        cfg: EngineConfig,
        make_backend: impl FnOnce() -> Box<dyn OutputBackend> + Send + 'static,
    ) -> Result<Self> {
        Self::start_on(cfg, None, make_backend)
    }

    fn start_on(
        cfg: EngineConfig,
        device: Option<String>,
        make_backend: impl FnOnce() -> Box<dyn OutputBackend> + Send + 'static,
    ) -> Result<Self> {
        cfg.validate()?;
        // Validates the mixer configuration too, before a thread exists.
        let mixer = Mixer::new(cfg.mixer)?;
        let counters = Arc::new(DeviceCounters::default());
        let shared = Arc::new(Shared {
            live: Mutex::new(LiveVoices::default()),
            sounds: Mutex::new(BTreeSet::new()),
            bus: std::array::from_fn(|_| AtomicU32::new(1.0f32.to_bits())),
            next_voice: AtomicU64::new(1),
            status: Mutex::new(EngineStatus {
                device: DeviceState::Closed {
                    reason: "not opened yet".to_owned(),
                },
                latency_ms: cfg.latency_ms,
                underruns: 0,
                late: 0,
                device_losses: 0,
                device_opens: 0,
                rendered_frames: 0,
                output_delay_ms: None,
                mixer: MixerStats::default(),
                restarts: 0,
                gave_up: None,
            }),
            counters,
            ready: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("ss2-audio-mixer".to_owned())
            .spawn(move || {
                crate::priority::raise(crate::priority::ThreadRole::Mixer);
                let mut engine = Engine::new(cfg, mixer, make_backend(), rx, thread_shared);
                engine.wanted = device;
                engine.try_open();
                engine.publish();
                engine.shared.ready.store(true, Ordering::Release);
                engine.run();
            })
            .map_err(|e| Error::invalid("audio engine", format!("cannot start the thread: {e}")))?;
        Ok(Self {
            tx,
            shared,
            thread: Some(thread),
            devices: DeviceList::new(Arc::new(Vec::new)),
        })
    }

    /// Wait until the first attempt to open the device has finished (it may have failed: look at [`status`](Self::status)); `false`
    /// when `timeout` ran out first.
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while !self.shared.ready.load(Ordering::Acquire) {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    fn send(&self, make: impl FnOnce(&mut LiveVoices) -> Command) -> bool {
        let mut live = lock(&self.shared.live);
        live.sent += 1;
        let command = make(&mut live);
        self.tx.send(command).is_ok()
    }

    /// Register decoded audio under `sound` (replacing an earlier registration; voices already playing keep the old buffer).
    pub fn add_sound(&self, sound: SoundId, buffer: SampleBuffer) {
        lock(&self.shared.sounds).insert(sound);
        self.send(|_| Command::AddSound(sound, buffer));
    }

    /// Forget the audio registered under `sound` (a level's sounds at unload): voices already playing it play on, a later
    /// [`play`](Self::play) of it is refused until it is added again.
    pub fn remove_sound(&self, sound: SoundId) {
        lock(&self.shared.sounds).remove(&sound);
        self.send(|_| Command::RemoveSound(sound));
    }

    /// Start a voice; it sounds from the next block. `Err` for invalid parameters, a sound that was never added, or when the engine
    /// has stopped. The voice may still be culled by the mixer's voice limit; it then simply is not playing.
    pub fn play(&self, sound: SoundId, params: &PlayParams) -> Result<VoiceId> {
        self.play_faded(sound, params, 0.0)
    }

    /// [`Self::play`], coming up from silence over `fade_ms` milliseconds.
    pub fn play_faded(&self, sound: SoundId, params: &PlayParams, fade_ms: f32) -> Result<VoiceId> {
        params.validate()?;
        if !lock(&self.shared.sounds).contains(&sound) {
            return Err(Error::invalid(
                "play",
                format!("sound {} was never added", sound.raw()),
            ));
        }
        let voice = VoiceId(self.shared.next_voice.fetch_add(1, Ordering::Relaxed));
        let params = *params;
        let sent = self.send(|live| {
            live.voices.insert(voice, live.sent);
            Command::Play(voice, sound, params, fade_ms)
        });
        if sent {
            Ok(voice)
        } else {
            lock(&self.shared.live).voices.remove(&voice);
            Err(Error::invalid(
                "play",
                "the audio engine has stopped".to_owned(),
            ))
        }
    }

    /// Start a voice that plays a stream (`crate::stream`: music, long speech); it sounds from the next block once the stream's worker has
    /// opened the file, and ends when a non-looping stream is over or the file could not be read. `Err` for invalid parameters, or when
    /// the engine has stopped.
    pub fn play_stream(&self, stream: StreamReader, params: &PlayParams) -> Result<VoiceId> {
        self.play_stream_faded(stream, params, 0.0)
    }

    /// [`Self::play_stream`], coming up from silence over `fade_ms` milliseconds from when the file is open.
    pub fn play_stream_faded(
        &self,
        stream: StreamReader,
        params: &PlayParams,
        fade_ms: f32,
    ) -> Result<VoiceId> {
        params.validate()?;
        let voice = VoiceId(self.shared.next_voice.fetch_add(1, Ordering::Relaxed));
        let params = *params;
        let mut stream = Some(stream);
        let sent = self.send(|live| {
            live.voices.insert(voice, live.sent);
            Command::PlayStream(
                voice,
                Box::new(stream.take().expect("the closure runs once")),
                params,
                fade_ms,
            )
        });
        if sent {
            Ok(voice)
        } else {
            lock(&self.shared.live).voices.remove(&voice);
            Err(Error::invalid(
                "play",
                "the audio engine has stopped".to_owned(),
            ))
        }
    }

    /// Hold a voice where it is (it fades out over one block first) or let it go on. A held stream voice takes nothing from its stream.
    pub fn set_voice_paused(&self, voice: VoiceId, paused: bool) {
        self.send(|_| Command::Pause(voice, paused));
    }

    /// Stop a voice, fading out over `fade_ms` (at least the declick time). A finished voice is ignored.
    pub fn stop(&self, voice: VoiceId, fade_ms: f32) {
        self.send(|_| Command::Stop(voice, fade_ms));
    }

    /// Stop every voice (a level ended), each fading out over `fade_ms`. Voices started after this call are not affected.
    pub fn stop_all(&self, fade_ms: f32) {
        self.send(|_| Command::StopAll(fade_ms));
    }

    /// Stop every voice but the interface's (a level ended: the click of the very command that ended it is not the level's), each fading
    /// out over `fade_ms`. Voices started after this call are not affected (T06-091).
    pub fn stop_level(&self, fade_ms: f32) {
        self.send(|_| Command::StopLevel(fade_ms));
    }

    /// How many voices were asked for and have not ended (T03-108).
    pub fn live_voices(&self) -> usize {
        lock(&self.shared.live).voices.len()
    }

    /// How many sounds are registered with the engine (T03-108).
    pub fn sound_count(&self) -> usize {
        lock(&self.shared.sounds).len()
    }

    /// Whether the voice is playing, still waiting for the next block, or virtualized; `false` once it ended or was stopped.
    pub fn is_playing(&self, voice: VoiceId) -> bool {
        lock(&self.shared.live).voices.contains_key(&voice)
    }

    /// Change a voice. `Err` for invalid values (nothing changes).
    pub fn update_voice(&self, voice: VoiceId, update: &VoiceUpdate) -> Result<()> {
        update.validate()?;
        let update = *update;
        self.send(|_| Command::Update(voice, update));
        Ok(())
    }

    /// Set the listener. `Err` for an unusable one (the previous is kept).
    pub fn set_listener(&self, listener: &Listener) -> Result<()> {
        if !listener.is_valid() {
            return Err(Error::invalid(
                "listener",
                "not finite, or forward and up are parallel".to_owned(),
            ));
        }
        let listener = *listener;
        self.send(|_| Command::Listener(listener));
        Ok(())
    }

    /// Set a bus volume (clamped to 0 to 1; NaN ignored).
    pub fn set_bus_volume(&self, bus: Bus, volume: f32) {
        if volume.is_nan() {
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        self.shared.bus[bus_slot(bus)].store(volume.to_bits(), Ordering::Relaxed);
        self.send(|_| Command::BusVolume(bus, volume));
    }

    /// A bus volume as last set (1 by default).
    pub fn bus_volume(&self, bus: Bus) -> f32 {
        f32::from_bits(self.shared.bus[bus_slot(bus)].load(Ordering::Relaxed))
    }

    /// Fade everything out (the app lost focus or was paused) or back in; voices keep their places.
    pub fn set_suspended(&self, suspended: bool) {
        self.send(|_| Command::Suspend(suspended));
    }

    /// The listener is in the `SfxEnvironment` `preset` (0 for none): the effects and speech take that environment's reverb
    /// ([`Mixer::set_environment`]).
    pub fn set_environment(&self, preset: u8) {
        self.send(|_| Command::Environment(preset));
    }

    /// How far speech lowers the effects ([`Mixer::set_voice_attenuation`]): 0.9 is the default, 0.6 the original's "low" voice setting.
    pub fn set_voice_attenuation(&self, attenuation: f32) {
        self.send(|_| Command::VoiceAttenuation(attenuation));
    }

    /// The most sounds mixed at once ([`Mixer::set_max_voices`], the original's sound count option).
    pub fn set_max_voices(&self, requested: usize) {
        self.send(|_| Command::MaxVoices(requested));
    }

    /// The output devices that can be chosen: the host's for a real engine, a null device's own for a headless one, none
    /// for one on a backend of the caller's. The system is asked the first time, and again when the answer is 3 s old, on a
    /// thread of its own that the caller waits for 30 ms at the most (T06-091): the options screen does not stop for a slow host.
    pub fn output_devices(&self) -> Vec<String> {
        self.devices.get()
    }

    /// Play on the device named `device` (`None`: the system's default), reopening the stream if that is another choice;
    /// voices keep their places. A device that is not there is replaced by the default, with one line in the log.
    pub fn set_output_device(&self, device: Option<String>) {
        self.send(|_| Command::Device(device));
    }

    /// What the engine is doing.
    pub fn status(&self) -> EngineStatus {
        let mut status = lock(&self.shared.status).clone();
        status.underruns = self.shared.counters.underruns.load(Ordering::Relaxed);
        status.late = self.shared.counters.late.load(Ordering::Relaxed);
        let delay = self.shared.counters.delay_us.load(Ordering::Relaxed);
        status.output_delay_ms = (delay > 0 && matches!(status.device, DeviceState::Open { .. }))
            .then(|| delay as f32 / 1000.0);
        status
    }

    /// Fade out, let the device play the tail, close it and join the thread. Dropping the handle does the same.
    pub fn shutdown(mut self) {
        self.stop_thread();
    }

    fn stop_thread(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = self.tx.send(Command::Shutdown);
            if thread.join().is_err() {
                tracing::warn!("the audio thread ended with a panic");
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop_thread();
    }
}

struct OpenSink {
    /// Holds one stereo frame for each pair of `speakers` for each device frame.
    writer: RingWriter,
    /// One per pair of speakers: fed the same number of frames, they give the same number.
    resamplers: Vec<Resampler>,
    speakers: Speakers,
    info: OpenedDevice,
    opened_at: Instant,
    /// Frames of the fade-in left, and its length.
    fade_left: usize,
    fade_total: usize,
    underruns_seen: u64,
    last_bump: Instant,
    /// Late calls of the system seen so far, and the number up to which they were not to count (the sound was held).
    late_seen: u64,
    late_skip: u64,
    /// When the device's counters were last written to the log, and what they were then (underruns, callbacks, late calls).
    last_report: Instant,
    reported: (u64, u64, u64),
}

enum Sink {
    Open(Box<OpenSink>),
    Closed {
        reason: String,
        next_try: Instant,
        attempts: u32,
        /// Mixer frames owed to the wall clock.
        owed: f64,
        last: Instant,
    },
}

struct Engine {
    cfg: EngineConfig,
    mixer: Mixer,
    backend: Box<dyn OutputBackend>,
    rx: Receiver<Command>,
    shared: Arc<Shared>,
    sink: Sink,
    latency_ms: f32,
    /// What the mix-ahead gives its steps back down to: the configured one, or what the open device needs at the least.
    latency_floor_ms: f32,
    /// When the device last ran dry or the mix-ahead last gave a step back: the quiet time is counted from it.
    quiet_since: Instant,
    /// When the system last called for sound too late, or the device buffer last changed.
    late_quiet_since: Instant,
    /// The sound is held (the engine was told to suspend it), and since when it is not, if it has been.
    held: bool,
    resumed_at: Option<Instant>,
    /// The output device the player chose; `None` is the system's default.
    wanted: Option<String>,
    /// Close the device and open it again at the next tick, and why.
    reopen: Option<&'static str>,
    /// The device buffer to ask for: the configured one, or what it has grown to.
    device_buffer: u32,
    /// The log has said that the chosen device cannot be used.
    missing_logged: bool,
    /// The device that plays is the default one because the chosen one could not be opened (T06-091): the engine looks every few
    /// seconds for the chosen one to be there, and when it is the device is opened again.
    on_fallback: bool,
    /// The question to the system whether the chosen device is there, asked on a thread of its own, and when to ask next.
    probe: Option<Receiver<bool>>,
    next_probe: Instant,
    /// How many times the engine went back to look and found the chosen device unusable all the same (the pause between looks grows).
    probes_failed: u32,
    /// Commands applied so far (compared with the sequence numbers of the voices).
    applied: u64,
    block: Vec<f32>,
    /// The mixer's rear and side blocks.
    around: Vec<f32>,
    out: Vec<f32>,
    /// One pair's resampled block, before it is put between the others.
    pair: Vec<f32>,
    rendered: u64,
    losses: u64,
    opens: u64,
    /// When the mixer was made anew after a panic, the recent ones (see [`RESTART_WINDOW`]).
    recent_restarts: Vec<Instant>,
    restarts: u32,
    /// The engine has given up after too many panics: it answers no command but the shutdown and makes no sound.
    gave_up: Option<String>,
}

impl Engine {
    fn new(
        cfg: EngineConfig,
        mixer: Mixer,
        backend: Box<dyn OutputBackend>,
        rx: Receiver<Command>,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            cfg,
            mixer,
            backend,
            rx,
            shared,
            sink: Sink::Closed {
                reason: "not opened yet".to_owned(),
                next_try: Instant::now(),
                attempts: 0,
                owed: 0.0,
                last: Instant::now(),
            },
            latency_ms: cfg.latency_ms,
            latency_floor_ms: cfg.latency_ms,
            quiet_since: Instant::now(),
            late_quiet_since: Instant::now(),
            held: false,
            resumed_at: None,
            wanted: None,
            reopen: None,
            device_buffer: cfg.device_buffer_frames,
            missing_logged: false,
            on_fallback: false,
            probe: None,
            next_probe: Instant::now(),
            probes_failed: 0,
            applied: 0,
            block: vec![0.0; cfg.block_frames * 2],
            around: vec![0.0; cfg.block_frames * 2 * (MAX_PAIRS - 1)],
            out: Vec::new(),
            pair: Vec::new(),
            rendered: 0,
            losses: 0,
            opens: 0,
            recent_restarts: Vec::new(),
            restarts: 0,
            gave_up: None,
        }
    }

    fn tick_duration(&self) -> Duration {
        let block_ms =
            self.cfg.block_frames as f64 * 1000.0 / f64::from(self.cfg.mixer.sample_rate);
        Duration::from_secs_f64((block_ms / 2.0).max(1.0) / 1000.0)
    }

    fn run(&mut self) {
        loop {
            // T07-096: a panic anywhere in a pass (the mixer, the resampler, the device backend) does not end the thread: the mixer is
            // made anew with the music and the looped sounds and the device is opened again.
            match catch_unwind(AssertUnwindSafe(|| self.pump())) {
                Ok(true) => break,
                Ok(false) => {}
                Err(panic) => self.survive(panic),
            }
        }
        // The farewell may panic too; the thread ends either way and the handle joins it.
        if catch_unwind(AssertUnwindSafe(|| self.finish())).is_err() {
            tracing::warn!("audio: the shutdown panicked; the device is let go");
        }
    }

    /// One pass of the thread: wait for a command or the tick, apply what is queued, fill the ring. `true` to stop.
    fn pump(&mut self) -> bool {
        let mut stop = false;
        match self.rx.recv_timeout(self.tick_duration()) {
            Ok(command) => stop = self.apply(command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => stop = true,
        }
        while !stop {
            match self.rx.try_recv() {
                Ok(command) => stop = self.apply(command),
                Err(_) => break,
            }
        }
        if !stop {
            self.tick();
        }
        stop
    }

    /// A pass panicked: make the mixer anew (or give up when this keeps happening) and let the log say why. The sounds and the
    /// settings are kept; the first time the looped and the streamed voices go on too, after that nothing is carried over, so a voice
    /// that makes the mixer panic every time cannot do it again.
    fn survive(&mut self, panic: Box<dyn Any + Send>) {
        let why = ss2_core::crash::payload_message(&*panic);
        drop(panic);
        let now = Instant::now();
        self.recent_restarts
            .retain(|t| now.duration_since(*t) < RESTART_WINDOW);
        // The device may be half way through a call: let it go and open it again with the next tick.
        if catch_unwind(AssertUnwindSafe(|| {
            self.close_device("the mixer thread was restarted".to_owned());
        }))
        .is_err()
        {
            tracing::warn!("audio: the device would not close after the panic");
        }
        if self.gave_up.is_some() {
            return;
        }
        if self.recent_restarts.len() >= MAX_RESTARTS {
            let reason = format!(
                "the audio mixer panicked {} times in a minute ({why}); there is no sound until the game is started again",
                self.recent_restarts.len() + 1
            );
            tracing::error!("audio: {reason}");
            self.gave_up = Some(reason);
            // Whatever the old mixer held may be what panics: a clean one that is never rendered.
            if let Ok(clean) = Mixer::new(self.cfg.mixer) {
                self.mixer = clean;
            }
            self.publish();
            return;
        }
        let first = self.recent_restarts.is_empty();
        self.recent_restarts.push(now);
        self.restarts += 1;
        match self.mixer.renewed(first) {
            Ok(fresh) => {
                self.mixer = fresh;
                tracing::warn!(
                    "audio: the mixer thread panicked ({why}); the mixer is made anew{} and the device opened again (restart {} of at most {MAX_RESTARTS} in a minute)",
                    if first {
                        ", with the music and the looped sounds going on"
                    } else {
                        " without any voice"
                    },
                    self.recent_restarts.len()
                );
            }
            Err(e) => {
                tracing::error!("audio: the mixer cannot be made anew ({e}); there is no sound");
                self.gave_up = Some(format!("the mixer cannot be made anew: {e}"));
            }
        }
        self.publish();
    }

    /// Apply one command; `true` for the shutdown request.
    fn apply(&mut self, command: Command) -> bool {
        self.applied += 1;
        if self.gave_up.is_some() {
            return matches!(command, Command::Shutdown);
        }
        match command {
            Command::AddSound(sound, buffer) => self.mixer.add_sound(sound, buffer),
            Command::RemoveSound(sound) => self.mixer.remove_sound(sound),
            Command::Play(voice, sound, params, fade) => {
                if let Err(e) = self.mixer.play_as(voice, sound, &params) {
                    tracing::debug!("audio: play refused: {e}");
                } else {
                    self.mixer.fade_in(voice, fade);
                }
            }
            Command::PlayStream(voice, stream, params, fade) => {
                if let Err(e) = self.mixer.play_stream_as(voice, *stream, &params) {
                    tracing::debug!("audio: stream play refused: {e}");
                } else {
                    self.mixer.fade_in(voice, fade);
                }
            }
            Command::Pause(voice, paused) => self.mixer.set_paused(voice, paused),
            Command::Stop(voice, fade) => self.mixer.stop(voice, fade),
            Command::StopAll(fade) => self.mixer.stop_all(fade),
            Command::StopLevel(fade) => self.mixer.stop_level(fade),
            Command::Update(voice, update) => {
                let _ = self.mixer.update_voice(voice, &update);
            }
            Command::Listener(listener) => {
                let _ = self.mixer.set_listener(&listener);
            }
            Command::BusVolume(bus, volume) => self.mixer.set_bus_volume(bus, volume),
            Command::Suspend(on) => {
                if self.held && !on {
                    self.resumed_at = Some(Instant::now());
                }
                self.held = on;
                self.mixer.set_suspended(on);
            }
            Command::Environment(preset) => self.mixer.set_environment(preset),
            Command::VoiceAttenuation(a) => self.mixer.set_voice_attenuation(a),
            Command::MaxVoices(n) => self.mixer.set_max_voices(n),
            Command::Device(device) => {
                // Only noted here: a player stepping through the list costs one open, not one per step.
                if device != self.wanted {
                    self.wanted = device;
                    self.missing_logged = false;
                    self.on_fallback = false;
                    self.probe = None;
                    self.probes_failed = 0;
                    self.reopen = Some("another output device was chosen");
                }
            }
            Command::Shutdown => return true,
        }
        false
    }

    fn tick(&mut self) {
        if self.gave_up.is_some() {
            self.publish();
            return;
        }
        if let Some(reason) = self.reopen.take() {
            // A choice, not a loss: no delay and nothing counted.
            if matches!(self.sink, Sink::Open(_)) {
                self.close_device(reason.to_owned());
            }
            if let Sink::Closed {
                next_try, attempts, ..
            } = &mut self.sink
            {
                *next_try = Instant::now();
                *attempts = 0;
            }
        }
        match &mut self.sink {
            Sink::Open(_) => {
                match self.backend.poll() {
                    DeviceHealth::Running => {}
                    DeviceHealth::Lost(reason) => {
                        self.losses += 1;
                        tracing::warn!(
                            "audio device lost ({reason}); running silent and trying again"
                        );
                        self.close_device(reason);
                        self.publish();
                        return;
                    }
                }
                self.adapt_buffer();
                self.adapt_latency();
                self.fill();
                self.look_for_the_chosen_device();
            }
            Sink::Closed { .. } => {
                self.run_without_device();
                self.try_open_if_due();
            }
        }
        self.publish();
    }

    /// A system that keeps calling for audio too late gets a device with twice the buffer: mixing further ahead does not help a
    /// callback that does not run. One late call does not count, nor what happens while the device is starting up.
    ///
    /// A late call while the sound is held or has just come back does not count, and a buffer that grew goes back to half after five
    /// quiet minutes, while the sound is held (T06-091, `crate::adapt`).
    fn adapt_buffer(&mut self) {
        let moment = self.moment();
        let held = self.held;
        let Sink::Open(sink) = &mut self.sink else {
            return;
        };
        let Some(frames) = sink.info.buffer_frames else {
            return;
        };
        let now = Instant::now();
        let late_now = self.shared.counters.late.load(Ordering::Relaxed);
        if late_now > sink.late_seen {
            sink.late_seen = late_now;
            self.late_quiet_since = now;
            if !moment.counts() {
                sink.late_skip = late_now;
            }
        }
        if self.reopen.is_none()
            && let Some(smaller) = adapt::smaller_buffer(
                self.device_buffer,
                self.cfg.device_buffer_frames,
                now.duration_since(self.late_quiet_since).as_secs_f64(),
                held,
            )
        {
            tracing::info!(
                "audio: no late call from the system for a long time; opening the device with a buffer of {smaller} frames again"
            );
            self.device_buffer = smaller;
            self.late_quiet_since = now;
            self.reopen = Some("a smaller buffer is enough again");
            return;
        }
        let late = late_now - sink.reported.2.max(sink.late_skip);
        // A device that gave less than it was asked for has no more to give.
        if frames >= self.cfg.max_device_buffer_frames
            || frames < self.device_buffer
            || late < LATE_CALLS
            || sink.opened_at.elapsed() <= Duration::from_millis(500)
        {
            return;
        }
        self.device_buffer = (frames * 2).min(self.cfg.max_device_buffer_frames);
        self.late_quiet_since = now;
        tracing::info!(
            "audio: the system called for sound too late {late} times; opening the device with a buffer of {} frames",
            self.device_buffer
        );
        self.reopen = Some("a bigger buffer is needed");
    }

    /// What `crate::adapt` needs to know of the output now.
    fn moment(&self) -> Moment {
        let now = Instant::now();
        Moment {
            since_open_s: match &self.sink {
                Sink::Open(sink) => now.duration_since(sink.opened_at).as_secs_f64(),
                Sink::Closed { .. } => 0.0,
            },
            held: self.held,
            since_resume_s: self
                .resumed_at
                .filter(|_| !self.held)
                .map(|t| now.duration_since(t).as_secs_f64()),
        }
    }

    /// An underrun lengthens the mix-ahead by 10 ms (at most once per half second, and not in the first half second after opening,
    /// when the device is still starting up, nor while the sound is held or in the second after it came back, T06-091), and it gives
    /// 10 ms back after every 30 s in which the device did not run dry.
    fn adapt_latency(&mut self) {
        let moment = self.moment();
        let Sink::Open(sink) = &mut self.sink else {
            return;
        };
        let underruns = self.shared.counters.underruns.load(Ordering::Relaxed);
        let now = Instant::now();
        if underruns > sink.underruns_seen {
            sink.underruns_seen = underruns;
            self.quiet_since = now;
            if moment.counts() {
                let raised = adapt::after_underrun(
                    self.latency_ms,
                    self.cfg.max_latency_ms,
                    now.duration_since(sink.last_bump).as_secs_f64(),
                );
                if raised != self.latency_ms {
                    self.latency_ms = raised;
                    sink.last_bump = now;
                    tracing::info!("audio underrun: mix-ahead is now {} ms", self.latency_ms);
                }
            }
        }
        let lowered = adapt::after_quiet(
            self.latency_ms,
            self.latency_floor_ms,
            now.duration_since(self.quiet_since).as_secs_f64(),
        );
        if lowered != self.latency_ms {
            self.latency_ms = lowered;
            self.quiet_since = now;
            tracing::info!("audio: no underrun for a while; mix-ahead is back to {lowered} ms");
        }
        // A line every ten seconds in which the device ran dry says how often, whatever the mix-ahead did about it.
        if now.duration_since(sink.last_report) >= Duration::from_secs(UNDERRUN_REPORT_SECS) {
            let callbacks = self.shared.counters.callbacks.load(Ordering::Relaxed);
            let dry = underruns - sink.reported.0;
            if dry > 0 {
                tracing::info!(
                    "audio: the device ran dry in {dry} of {} callbacks in the last {} s (mix-ahead {} ms)",
                    callbacks - sink.reported.1,
                    now.duration_since(sink.last_report).as_secs(),
                    self.latency_ms
                );
            }
            let late = self.shared.counters.late.load(Ordering::Relaxed);
            let missed = late - sink.reported.2;
            if missed > 0 {
                tracing::info!(
                    "audio: the system called for sound too late {missed} times in the last {} s",
                    now.duration_since(sink.last_report).as_secs()
                );
            }
            sink.last_report = now;
            sink.reported = (underruns, callbacks, late);
        }
    }

    /// While the sound plays on the default device because the chosen one could not be opened, look every few seconds (on a thread of
    /// its own: listing the devices can take a while, and this is the mixer thread) whether the chosen one is there now, and open the
    /// device again when it is. A device that is listed and still cannot be opened is looked for less and less often, so this cannot
    /// turn into a loop of reopening (T06-091).
    fn look_for_the_chosen_device(&mut self) {
        if !self.on_fallback || self.reopen.is_some() {
            return;
        }
        let Some(wanted) = self.wanted.clone() else {
            self.on_fallback = false;
            return;
        };
        let now = Instant::now();
        if let Some(answer) = &self.probe {
            match answer.try_recv() {
                Ok(true) => {
                    self.probe = None;
                    self.probes_failed += 1;
                    tracing::info!(
                        "audio: the chosen output device {wanted:?} is there; opening it"
                    );
                    self.reopen = Some("the chosen output device is there again");
                }
                Ok(false) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.probe = None;
                    self.next_probe = now + adapt::probe_pause(self.probes_failed);
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        if now < self.next_probe {
            return;
        }
        let Some(lister) = self.backend.device_lister() else {
            // A backend that cannot say has no chosen device to wait for.
            self.on_fallback = false;
            return;
        };
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("ss2-audio-devices".to_owned())
            .spawn(move || {
                let _ = tx.send(lister().contains(&wanted));
            });
        if started.is_ok() {
            self.probe = Some(rx);
        } else {
            self.next_probe = now + adapt::probe_pause(self.probes_failed);
        }
    }

    /// Render blocks into the ring until it holds the target latency.
    fn fill(&mut self) {
        let Sink::Open(sink) = &mut self.sink else {
            return;
        };
        let rate = f64::from(sink.info.sample_rate);
        let pairs = sink.speakers.pairs();
        let one_block = sink.resamplers[0].max_output_frames(self.cfg.block_frames);
        // In device frames; the ring counts one frame a pair.
        let target = ((f64::from(self.latency_ms) * rate / 1000.0).round() as usize)
            .max(2 * one_block)
            .min((sink.writer.capacity() / pairs).saturating_sub(one_block));
        for _ in 0..MAX_BLOCKS_PER_TICK {
            let Sink::Open(sink) = &self.sink else {
                return;
            };
            if sink.writer.queued() / pairs >= target || sink.writer.free() < one_block * pairs {
                break;
            }
            self.push_block();
        }
    }

    /// Render one block for the open device's speakers, convert it to its rate and put it into the ring.
    fn push_block(&mut self) {
        let Sink::Open(sink) = &mut self.sink else {
            return;
        };
        let pairs = sink.speakers.pairs();
        let around = &mut self.around[..(pairs - 1) * self.block.len()];
        self.mixer.render_around(&mut self.block, around);
        self.rendered += self.cfg.block_frames as u64;
        self.out.clear();
        if let [front] = sink.resamplers.as_mut_slice() {
            front.process(&self.block, &mut self.out);
        } else {
            let blocks =
                std::iter::once(&self.block[..]).chain(around.chunks_exact(self.block.len()));
            for (k, (resampler, block)) in sink.resamplers.iter_mut().zip(blocks).enumerate() {
                self.pair.clear();
                resampler.process(block, &mut self.pair);
                let frames = self.pair.as_chunks::<2>().0;
                self.out.resize(frames.len() * 2 * pairs, 0.0);
                for (group, frame) in self.out.chunks_exact_mut(2 * pairs).zip(frames) {
                    group[2 * k..2 * k + 2].copy_from_slice(frame);
                }
            }
        }
        if sink.fade_left > 0 {
            for group in self.out.chunks_exact_mut(2 * pairs) {
                if sink.fade_left == 0 {
                    break;
                }
                let gain = (sink.fade_total - sink.fade_left) as f32 / sink.fade_total as f32;
                group.iter_mut().for_each(|s| *s *= gain);
                sink.fade_left -= 1;
            }
        }
        sink.writer.push(&self.out);
    }

    /// With no device: keep the mixer's voices moving by the wall clock, rendering to nothing.
    fn run_without_device(&mut self) {
        let Sink::Closed { owed, last, .. } = &mut self.sink else {
            return;
        };
        let now = Instant::now();
        let elapsed = now.duration_since(*last).as_secs_f64().min(1.0);
        *last = now;
        *owed += elapsed * f64::from(self.cfg.mixer.sample_rate);
        let block = self.cfg.block_frames as f64;
        let mut n = 0;
        while *owed >= block && n < MAX_BLOCKS_PER_TICK {
            self.mixer.render(&mut self.block);
            self.rendered += self.cfg.block_frames as u64;
            *owed -= block;
            n += 1;
        }
    }

    fn try_open_if_due(&mut self) {
        let Sink::Closed { next_try, .. } = &self.sink else {
            return;
        };
        if Instant::now() >= *next_try {
            self.try_open();
        }
    }

    /// Try to open the device; on failure stay (or become) closed with a later retry.
    fn try_open(&mut self) {
        let (mut attempts, owed, last) = match &self.sink {
            Sink::Closed {
                attempts,
                owed,
                last,
                ..
            } => (*attempts, *owed, *last),
            Sink::Open(_) => return,
        };
        let counters = Arc::clone(&self.shared.counters);
        let mut result = None;
        // The asked-for buffer size first; a driver that refuses it gets its own.
        let sizes: &[u32] = if self.device_buffer > 0 {
            &[self.device_buffer, 0]
        } else {
            &[0]
        };
        let mut last_error = String::new();
        // The chosen device first, then the default.
        let mut wanted_error = None;
        let mut fell_back = false;
        let fallback = self.wanted.is_some().then_some(None);
        'devices: for device in std::iter::once(self.wanted.clone()).chain(fallback) {
            for &buffer_frames in sizes {
                let (writer, reader) = frame_ring(RING_FRAMES * MAX_PAIRS);
                let request = DeviceRequest {
                    buffer_frames,
                    device: device.clone(),
                    counters: Arc::clone(&counters),
                };
                match self.backend.open(&request, reader) {
                    Ok(info) => {
                        if device.is_some() {
                            self.missing_logged = false;
                        } else if let Some(error) = wanted_error.take()
                            && !std::mem::replace(&mut self.missing_logged, true)
                        {
                            tracing::warn!(
                                "the chosen output device cannot be used ({error}); playing on the default"
                            );
                        }
                        fell_back = device.is_none() && self.wanted.is_some();
                        result = Some((writer, info));
                        break 'devices;
                    }
                    Err(e) => last_error = e.to_string(),
                }
            }
            if device.is_some() {
                wanted_error = Some(last_error.clone());
            }
        }
        let opened = result.and_then(|(writer, info)| {
            let speakers = Speakers::of_channels(info.channels);
            let resamplers: Option<Vec<_>> = (0..speakers.pairs())
                .map(|_| Resampler::new(self.cfg.mixer.sample_rate, info.sample_rate))
                .collect();
            match resamplers {
                Some(resamplers) => Some((writer, info, speakers, resamplers)),
                None => {
                    self.backend.close();
                    last_error = "the device reports a rate of 0".to_owned();
                    None
                }
            }
        });
        if let Some((writer, info, speakers, resamplers)) = opened {
            tracing::info!(
                "audio device: {} at {} Hz, {} channels, buffer {} (mixing at {} Hz{})",
                info.name,
                info.sample_rate,
                info.channels,
                info.buffer_frames
                    .map_or_else(|| "by the driver".to_owned(), |n| format!("{n} frames")),
                self.cfg.mixer.sample_rate,
                if info.sample_rate == self.cfg.mixer.sample_rate {
                    ""
                } else {
                    ", converted"
                }
            );
            let fade_total = ((f64::from(self.cfg.mixer.declick_ms) * f64::from(info.sample_rate)
                / 1000.0) as usize)
                .max(64);
            // A device may empty its whole buffer, two periods of what was asked for, before it calls: that much has to be ready.
            self.latency_floor_ms = self.cfg.latency_ms;
            if let Some(frames) = info.buffer_frames {
                let at_once = 2000.0 * frames as f32 / info.sample_rate as f32;
                self.latency_floor_ms = self
                    .latency_floor_ms
                    .max((at_once + LATENCY_MARGIN_MS).min(self.cfg.max_latency_ms));
                self.latency_ms = self.latency_ms.max(self.latency_floor_ms);
            }
            self.opens += 1;
            let now = Instant::now();
            self.on_fallback = fell_back;
            self.probe = None;
            if fell_back {
                self.next_probe = now + adapt::probe_pause(self.probes_failed);
            } else if self.wanted.is_some() {
                self.probes_failed = 0;
            }
            self.sink = Sink::Open(Box::new(OpenSink {
                writer,
                resamplers,
                speakers,
                info,
                opened_at: now,
                fade_left: fade_total,
                fade_total,
                underruns_seen: 0,
                last_bump: now,
                late_seen: counters.late.load(Ordering::Relaxed),
                late_skip: counters.late.load(Ordering::Relaxed),
                last_report: now,
                // The counters run on over a lost device: what was before is not this one's.
                reported: (
                    counters.underruns.load(Ordering::Relaxed),
                    counters.callbacks.load(Ordering::Relaxed),
                    counters.late.load(Ordering::Relaxed),
                ),
            }));
            self.mixer.set_speakers(speakers);
            // Fill the ring, then let the device start: its first callbacks find audio.
            self.fill();
            match self.backend.start() {
                Ok(()) => {
                    let underruns = self.shared.counters.underruns.load(Ordering::Relaxed);
                    if let Sink::Open(sink) = &mut self.sink {
                        sink.underruns_seen = underruns;
                    }
                    return;
                }
                Err(e) => {
                    self.backend.close();
                    self.opens -= 1;
                    last_error = e.to_string();
                }
            }
        }
        attempts += 1;
        if attempts == 1 || attempts % 10 == 0 {
            tracing::warn!(
                "no audio output ({last_error}); running silent, trying again (attempt {attempts})"
            );
        }
        let delay = Duration::from_millis((250u64 << attempts.min(5)).min(5_000));
        self.sink = Sink::Closed {
            reason: last_error,
            next_try: Instant::now() + delay,
            attempts,
            owed,
            last,
        };
    }

    fn close_device(&mut self, reason: String) {
        self.backend.close();
        self.sink = Sink::Closed {
            reason,
            // Try again soon: a device that came back after a driver reset is usually there within a second.
            next_try: Instant::now() + Duration::from_millis(250),
            attempts: 0,
            owed: 0.0,
            last: Instant::now(),
        };
    }

    /// Prune the voices that ended, copy the status out.
    fn publish(&self) {
        {
            let mut live = lock(&self.shared.live);
            let applied = self.applied;
            let mixer = &self.mixer;
            // A voice whose start has not been applied yet is not in the mixer; it stays.
            live.voices
                .retain(|id, seq| *seq > applied || mixer.is_playing(*id));
        }
        let mut status = lock(&self.shared.status);
        status.device = match &self.sink {
            Sink::Open(o) => DeviceState::Open {
                name: o.info.name.clone(),
                sample_rate: o.info.sample_rate,
                channels: o.info.channels,
            },
            Sink::Closed { reason, .. } => DeviceState::Closed {
                reason: reason.clone(),
            },
        };
        status.latency_ms = self.latency_ms;
        status.device_losses = self.losses;
        status.device_opens = self.opens;
        status.rendered_frames = self.rendered;
        status.mixer = self.mixer.stats();
        status.restarts = self.restarts;
        status.gave_up.clone_from(&self.gave_up);
    }

    /// Fade out, let the device play the tail, close.
    fn finish(&mut self) {
        if matches!(self.sink, Sink::Open(_)) {
            self.mixer.set_suspended(true);
            // Suspending leaves the interface bus alone: its voices are stopped with the same fade.
            self.mixer.stop_all(self.cfg.mixer.declick_ms);
            // Two declick times of the fade, rendered into the ring behind what is queued.
            let blocks = (2.0 * f64::from(self.cfg.mixer.declick_ms) / 1000.0
                * f64::from(self.cfg.mixer.sample_rate)
                / self.cfg.block_frames as f64)
                .ceil() as usize
                + 1;
            for _ in 0..blocks {
                let Sink::Open(sink) = &self.sink else {
                    break;
                };
                let one_block = sink.resamplers[0].max_output_frames(self.cfg.block_frames);
                if sink.writer.free() < one_block * sink.speakers.pairs() {
                    break;
                }
                self.push_block();
            }
            if self.backend.drains_by_itself() {
                let deadline = Instant::now() + Duration::from_millis(400);
                while Instant::now() < deadline {
                    let queued = match &self.sink {
                        Sink::Open(s) => s.writer.queued(),
                        Sink::Closed { .. } => 0,
                    };
                    if queued == 0 || matches!(self.backend.poll(), DeviceHealth::Lost(_)) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                // The last frames are in the device's own buffer now: give it the time of one.
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        self.backend.close();
        self.sink = Sink::Closed {
            reason: "shut down".to_owned(),
            next_try: Instant::now(),
            attempts: 0,
            owed: 0.0,
            last: Instant::now(),
        };
        self.publish();
    }
}
