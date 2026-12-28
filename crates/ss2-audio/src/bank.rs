//! The sound bank (roadmap T06-002b): **sounds by game-data path**. [`SoundBank::sound`] hands out a [`SoundId`] for a path at once (the
//! same normalized path always gives the same id); a loader thread reads the file through the VFS, decodes it with [`decode`] and
//! registers the samples with the audio engine ([`SoundSink`]). Nothing on the game's thread waits for a file or a decoder.
//!
//! * **Resolve once, play whenever.** An id is valid before its sound has loaded, and for a sound that never will (a missing file, a broken
//!   one): the game never has to handle "not loaded", playing such a sound is silent. [`SoundBank::status`] says what became of it.
//! * **Decoded or streamed** ([`DeliveryPolicy`]): a sound that decoded to 16 bits would take more than 4 MiB (about 47 seconds of mono at
//!   44.1 kHz) is [`Streamed`](SoundStatus::Streamed), the rest are decoded whole and held by the engine. A streamed sound is recorded as such, reads
//!   no more than its headers, and is silent when played through [`Audio::play`](ss2_audio_api::Audio::play): **the game's music does not come
//!   through the bank** but through `crate::music`, which opens the tracks for streaming itself (T06-005, `docs/MUSIC.md`).
//! * **Mono and stereo** only (the mixer's limit); the install has nothing else. Other channel counts are [`Failed`](SoundStatus::Failed).
//! * **A level's sounds** are dropped together with [`SoundBank::clear`] (its ids are never handed out again, so a stale one is silent).
//!
//! ```
//! use std::sync::Arc;
//! use std::time::Duration;
//! use ss2_audio::bank::{BankConfig, SoundBank, SoundStatus};
//! use ss2_audio::{AudioEngine, EngineConfig, NullDevice, wav};
//! use ss2_audio_api::AudioResources;
//! use ss2_vfs::MemoryVfs;
//!
//! let beep = wav::encode_pcm16(22_050, 1, &vec![0.25; 2_205]).unwrap();
//! let vfs = MemoryVfs::from_files([("sounds/beep.wav", &beep[..])]).unwrap();
//! let device = NullDevice::manual(48_000);
//! let engine = Arc::new(AudioEngine::start_null(EngineConfig::default(), &device).unwrap());
//! let mut bank = SoundBank::new(Arc::new(vfs), engine, BankConfig::default());
//! let id = bank.sound("Sounds\\Beep.wav");               // any case, either slash
//! assert_eq!(id, bank.sound("sounds/beep.wav"));
//! assert!(bank.wait_idle(Duration::from_secs(5)));
//! assert!(matches!(bank.status(id), Some(SoundStatus::Ready { frames: 2_205, .. })));
//! ```

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ss2_audio_api::{AudioResources, SoundId};
use ss2_vfs::{Vfs, VfsPath};

use crate::decode::{self, Delivery, DeliveryPolicy};
use crate::engine::AudioEngine;
use crate::mixer::SampleBuffer;

/// Where decoded sounds go: the audio engine, or a mock in a test. Called from the loader thread.
pub trait SoundSink: Send + Sync {
    /// The decoded audio of `sound` is ready.
    fn add_sound(&self, sound: SoundId, buffer: SampleBuffer);
    /// `sound` is dropped (a level ended).
    fn remove_sound(&self, sound: SoundId);
}

impl SoundSink for AudioEngine {
    fn add_sound(&self, sound: SoundId, buffer: SampleBuffer) {
        AudioEngine::add_sound(self, sound, buffer);
    }

    fn remove_sound(&self, sound: SoundId) {
        AudioEngine::remove_sound(self, sound);
    }
}

impl<T: SoundSink + ?Sized> SoundSink for Arc<T> {
    fn add_sound(&self, sound: SoundId, buffer: SampleBuffer) {
        (**self).add_sound(sound, buffer);
    }

    fn remove_sound(&self, sound: SoundId) {
        (**self).remove_sound(sound);
    }
}

/// How the bank decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BankConfig {
    /// What is decoded whole and what is streamed.
    pub policy: DeliveryPolicy,
}

/// What became of a sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundStatus {
    /// Queued or being decoded: playing it is silent for now.
    Pending,
    /// Decoded and registered with the engine.
    Ready {
        /// Frames per channel.
        frames: usize,
        /// The file's sample rate (the mixer converts).
        rate: u32,
        /// 1 or 2.
        channels: u8,
        /// The memory its samples take.
        bytes: usize,
    },
    /// Too big to hold decoded ([`DeliveryPolicy`]): played by streaming (`crate::stream`, as the music is), not by `Audio::play`; silent there.
    Streamed {
        /// Frames per channel, when the headers say.
        frames: Option<u64>,
    },
    /// Missing, unreadable or not a sound the mixer plays; the text says why. Silent.
    Failed(String),
}

/// How many sounds are in each state, for a log line or a test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BankStats {
    /// Waiting for the loader.
    pub pending: usize,
    /// Registered with the engine.
    pub ready: usize,
    /// Left to the streaming voice.
    pub streamed: usize,
    /// Could not be loaded.
    pub failed: usize,
    /// The memory the registered sounds' samples take, in bytes.
    pub decoded_bytes: u64,
}

struct Entry {
    path: String,
    status: SoundStatus,
}

#[derive(Default)]
struct State {
    next_id: u32,
    by_path: BTreeMap<String, SoundId>,
    entries: BTreeMap<SoundId, Entry>,
    /// Jobs sent and not finished.
    pending: usize,
    /// Bumped by [`SoundBank::clear`]: a job of an older generation drops what it decoded.
    generation: u64,
}

struct Shared {
    state: Mutex<State>,
    idle: Condvar,
    /// Where files are read from; replaced when the game data folder changes.
    vfs: Mutex<Arc<dyn Vfs>>,
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.state.lock().unwrap_or_else(|e| e.into_inner())
}

struct Job {
    id: SoundId,
    path: VfsPath,
    generation: u64,
}

/// Sounds by path. See the module documentation.
pub struct SoundBank {
    shared: Arc<Shared>,
    sink: Arc<dyn SoundSink>,
    tx: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl SoundBank {
    /// A bank that reads from `vfs` and registers decoded sounds with `sink`. Starts the loader thread (`ss2-sound-loader`).
    pub fn new(vfs: Arc<dyn Vfs>, sink: Arc<dyn SoundSink>, config: BankConfig) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                next_id: 1,
                ..State::default()
            }),
            idle: Condvar::new(),
            vfs: Mutex::new(vfs),
        });
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            shared: Arc::clone(&shared),
            sink: Arc::clone(&sink),
            policy: config.policy,
        };
        let thread = std::thread::Builder::new()
            .name("ss2-sound-loader".to_owned())
            .spawn(move || worker.run(&rx))
            .map_err(|e| tracing::warn!("audio: the sound loader thread did not start: {e}"))
            .ok();
        Self {
            shared,
            sink,
            tx: thread.is_some().then_some(tx),
            thread,
        }
    }

    /// What became of `sound`; `None` for an id this bank never issued (or one dropped by [`clear`](Self::clear)).
    pub fn status(&self, sound: SoundId) -> Option<SoundStatus> {
        lock(&self.shared)
            .entries
            .get(&sound)
            .map(|e| e.status.clone())
    }

    /// The normalized path `sound` was resolved from.
    pub fn path_of(&self, sound: SoundId) -> Option<String> {
        lock(&self.shared)
            .entries
            .get(&sound)
            .map(|e| e.path.clone())
    }

    /// Every sound asked for and what became of it, by path (a tool's view of what a level has ready).
    pub fn asked(&self) -> BTreeMap<String, SoundStatus> {
        let state = lock(&self.shared);
        let entries = state.entries.values();
        entries
            .map(|e| (e.path.clone(), e.status.clone()))
            .collect()
    }

    /// How many sounds are in each state.
    pub fn stats(&self) -> BankStats {
        let state = lock(&self.shared);
        let mut stats = BankStats::default();
        for entry in state.entries.values() {
            match entry.status {
                SoundStatus::Pending => stats.pending += 1,
                SoundStatus::Ready { bytes, .. } => {
                    stats.ready += 1;
                    stats.decoded_bytes += bytes as u64;
                }
                SoundStatus::Streamed { .. } => stats.streamed += 1,
                SoundStatus::Failed(_) => stats.failed += 1,
            }
        }
        stats
    }

    /// Wait until the loader has finished everything asked of it; `false` when `timeout` ran out first.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        let mut state = lock(&self.shared);
        while state.pending > 0 {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next, _) = self
                .shared
                .idle
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
        }
        true
    }

    /// Read the file of `path` again, if the bank has handed out a sound for it (a developer changed it, T02-011b).
    /// The id stays, the old sound plays until the new one is decoded, and a file that cannot be read or decoded
    /// (saved half way, say) leaves the old one in place. Voices already playing keep what they started with.
    pub fn reload(&self, path: &VfsPath) -> bool {
        let mut state = lock(&self.shared);
        let Some(id) = state.by_path.get(path.as_str()).copied() else {
            return false;
        };
        let generation = state.generation;
        let sent = self.tx.as_ref().is_some_and(|tx| {
            tx.send(Job {
                id,
                path: path.clone(),
                generation,
            })
            .is_ok()
        });
        if sent {
            state.pending += 1;
        }
        sent
    }

    /// Read from `vfs` from now on (the player chose another game folder) and drop every sound, which came from the old one.
    pub fn set_vfs(&mut self, vfs: Arc<dyn Vfs>) {
        *self.shared.vfs.lock().unwrap_or_else(|e| e.into_inner()) = vfs;
        self.clear();
    }

    /// Drop every sound (a level ended): the engine forgets the samples, the paths are forgotten, and the old ids are never issued again.
    /// Jobs still queued finish into nothing.
    pub fn clear(&mut self) {
        let dropped: Vec<SoundId> = {
            let mut state = lock(&self.shared);
            state.generation += 1;
            state.by_path.clear();
            std::mem::take(&mut state.entries).into_keys().collect()
        };
        for id in dropped {
            self.sink.remove_sound(id);
        }
    }
}

impl AudioResources for SoundBank {
    fn sound(&mut self, path: &str) -> SoundId {
        let parsed = VfsPath::new(path);
        let key = match &parsed {
            Ok(p) => p.as_str().to_owned(),
            Err(_) => path.to_owned(),
        };
        let mut state = lock(&self.shared);
        if let Some(id) = state.by_path.get(&key) {
            return *id;
        }
        let id = SoundId::from_raw(state.next_id)
            .unwrap_or_else(|| SoundId::from_raw(u32::MAX).expect("u32::MAX is not zero"));
        state.next_id = state.next_id.saturating_add(1);
        state.by_path.insert(key.clone(), id);
        let generation = state.generation;
        let status = match (parsed, &self.tx) {
            (Ok(path), Some(tx)) => {
                state.pending += 1;
                if tx
                    .send(Job {
                        id,
                        path,
                        generation,
                    })
                    .is_ok()
                {
                    SoundStatus::Pending
                } else {
                    state.pending -= 1;
                    SoundStatus::Failed("the sound loader has stopped".to_owned())
                }
            }
            (Err(e), _) => SoundStatus::Failed(format!("not a game-data path: {e}")),
            (Ok(_), None) => SoundStatus::Failed("the sound loader did not start".to_owned()),
        };
        state.entries.insert(id, Entry { path: key, status });
        id
    }
}

impl Drop for SoundBank {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::warn!("audio: the sound loader ended with a panic");
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    sink: Arc<dyn SoundSink>,
    policy: DeliveryPolicy,
}

enum Loaded {
    Buffer(SampleBuffer),
    Streamed(Option<u64>),
    Failed(String),
}

impl Worker {
    fn run(&self, rx: &Receiver<Job>) {
        while let Ok(job) = rx.recv() {
            // T07-096: a file that makes the reader or a decoder panic is one failed sound. Without this the thread ended, every
            // sound asked for after it stayed `Pending` for ever and `wait_idle` ran out its time.
            let loaded =
                catch_unwind(AssertUnwindSafe(|| self.load(&job.path))).unwrap_or_else(|panic| {
                    Loaded::Failed(format!(
                        "the decoder panicked: {}",
                        ss2_core::crash::payload_message(&*panic)
                    ))
                });
            let mut state = lock(&self.shared);
            state.pending = state.pending.saturating_sub(1);
            // A `clear` since the request: nobody asked for this any more.
            if state.generation == job.generation
                && let Some(entry) = state.entries.get_mut(&job.id)
            {
                // A reload that fails keeps the sound that was good.
                let good = matches!(
                    entry.status,
                    SoundStatus::Ready { .. } | SoundStatus::Streamed { .. }
                );
                if let (true, Loaded::Failed(why)) = (good, &loaded) {
                    tracing::warn!("audio: {}: not reloaded: {why}", job.path);
                    drop(state);
                    self.shared.idle.notify_all();
                    continue;
                }
                entry.status = match loaded {
                    Loaded::Buffer(buffer) => {
                        let status = SoundStatus::Ready {
                            frames: buffer.frames(),
                            rate: buffer.rate,
                            channels: buffer.channels,
                            bytes: buffer.samples.bytes(),
                        };
                        self.sink.add_sound(job.id, buffer);
                        status
                    }
                    Loaded::Streamed(frames) => SoundStatus::Streamed { frames },
                    Loaded::Failed(why) => {
                        tracing::warn!("audio: {}: {why}", job.path);
                        SoundStatus::Failed(why)
                    }
                };
            }
            drop(state);
            self.shared.idle.notify_all();
        }
    }

    fn load(&self, path: &VfsPath) -> Loaded {
        if path.as_str().ends_with(".scs") {
            return Loaded::Failed("sound collections (.scs) are not played yet (T06-004)".into());
        }
        let vfs = Arc::clone(&self.shared.vfs.lock().unwrap_or_else(|e| e.into_inner()));
        let bytes = match vfs.read(path) {
            Ok(b) => b,
            Err(e) => return Loaded::Failed(format!("cannot read: {e}")),
        };
        if let Ok(info) = decode::probe(&bytes)
            && self.policy.delivery(&info, bytes.len() as u64) == Delivery::Streamed
        {
            return Loaded::Streamed(info.frames);
        }
        let pcm = match decode::decode(&bytes) {
            Ok(p) => p,
            Err(e) => return Loaded::Failed(format!("cannot decode: {e}")),
        };
        let Some(channels) = u8::try_from(pcm.channels)
            .ok()
            .filter(|c| (1..=2).contains(c))
        else {
            return Loaded::Failed(format!(
                "{} channels: only mono and stereo play",
                pcm.channels
            ));
        };
        match SampleBuffer::new(pcm.rate, channels, pcm.samples) {
            Ok(buffer) => Loaded::Buffer(buffer),
            Err(e) => Loaded::Failed(e.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "bank_tests.rs"]
mod tests;
