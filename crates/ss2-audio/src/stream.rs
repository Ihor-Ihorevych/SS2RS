//! Streaming Ogg Vorbis from the game's archives (roadmap T06-005, T06-009): a track is **never decoded whole**.
//!
//! ```text
//!  archive (.gro, stored entry)        decoder thread                 mixer thread
//!  FileWindow ──32 KiB BufReader──▶ lewton, a packet at a time ──▶ queue (about 0.5 s) ──▶ window ──▶ voice
//! ```
//!
//! * **Reading.** [`Vfs::open`] gives a seekable reader; for the stored entries of the game's `.gro` files it is a
//!   window on the archive file, so only the pages that are needed are read (through a 32 KiB buffer). A compressed entry is read whole
//!   by the archive (the install's Ogg files are all stored).
//! * **Decoding** happens on **one worker thread** ([`StreamHub`], `ss2-audio-stream`) that serves every stream: each pass it gives every
//!   stream whose queue holds less than [`StreamConfig::buffer_ms`] up to [`StreamConfig::slice_packets`] Vorbis packets (a packet is
//!   1,024 to 2,048 frames), so one track never starves the others and no pass is long; with nothing to do it sleeps. A stream that is
//!   paused still fills its queue once, then costs nothing.
//! * **The mixer** (`Mixer::play_stream_as`) never waits for the worker: it takes what the queue holds (a short lock that only copies
//!   samples) and, when the queue is dry, plays silence and does not move the track on (an *underrun*, counted).
//! * **Looping** is in the worker: at the end of the file the decoder starts again from the first packet, so the loop is gapless: the
//!   queue holds the last frame of one pass and the first of the next in a row, with nothing in between. The length of a pass is the
//!   granule position of the file's last page (the number of frames the file claims), so a decoder that returns a few frames more at the
//!   end does not stretch the loop.
//! * **Seeking** ([`OggDecoder::seek`]) rewinds and decodes forward (a Vorbis stream can only start at its beginning without
//!   its previous window): the cost is the decoding of the skipped part, in the worker, not in the mixer.
//!
//! Memory: a stream holds about `buffer_ms` of decoded audio (0.5 s of stereo at 44.1 kHz is 172 KiB as `f32`), the mixer's window of a
//! block or two, the 32 KiB read buffer and the decoder's own state (some tens of KiB): under 300 KiB, whatever the length of the track
//! (a 3-minute stereo track decoded whole is 61 MiB as `f32`).

use std::collections::VecDeque;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use lewton::inside_ogg::OggStreamReader;
use lewton::samples::InterleavedSamples;
use ss2_core::{Error, Result};
use ss2_vfs::{ReadSeek, Vfs, VfsPath};

use crate::decode::{MAX_CHANNELS, MAX_RATE, last_granule};
use crate::vorbis_headers;

/// How big a piece of the file's end is read to find its last page (an Ogg page is at most 65,307 bytes).
const TAIL_BYTES: u64 = 70_000;
/// The read buffer between the archive and the Ogg reader.
const READ_BUFFER: usize = 32 * 1024;

/// How the worker feeds the streams.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamConfig {
    /// How much decoded audio each stream keeps ready, in milliseconds.
    pub buffer_ms: u32,
    /// The most Vorbis packets decoded for one stream in one pass of the worker.
    pub slice_packets: usize,
    /// How long the worker sleeps when every queue is full, in milliseconds.
    pub idle_ms: u64,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            buffer_ms: 500,
            slice_packets: 6,
            idle_ms: 5,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn bad<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::invalid("ogg stream", what.into()))
}

/// Not-a-number and infinity are silence.
fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The decoder

type Reader = OggStreamReader<BufReader<Box<dyn ReadSeek>>>;

/// An Ogg Vorbis file decoded a packet at a time from a seekable reader. Nothing but the packet being decoded is in memory.
pub struct OggDecoder {
    reader: Option<Reader>,
    rate: u32,
    channels: u16,
    /// The frames the file claims (the granule of its last page).
    total_frames: Option<u64>,
    /// Frames returned since the start of this pass.
    emitted: u64,
    /// The comments of the file (`NAME=value`), for tools.
    comments: Vec<(String, String)>,
    /// Frames decoded but not handed out yet (after a seek).
    pending: Vec<f32>,
}

impl OggDecoder {
    /// Open the headers of the Ogg file `source` reads.
    ///
    /// # Errors
    /// Not an Ogg Vorbis stream, more than [`MAX_CHANNELS`] channels or an absurd rate, or a read error.
    pub fn open(mut source: Box<dyn ReadSeek>) -> Result<Self> {
        let total_frames = Self::last_page_granule(&mut source);
        source
            .seek(SeekFrom::Start(0))
            .map_err(|e| Error::invalid("ogg stream", format!("cannot seek: {e}")))?;
        let reader = Self::new_reader(source)?;
        let channels = u16::from(reader.ident_hdr.audio_channels);
        let rate = reader.ident_hdr.audio_sample_rate;
        if channels == 0 || channels > MAX_CHANNELS {
            return bad(format!(
                "{channels} channels (1 to {MAX_CHANNELS} are accepted)"
            ));
        }
        if rate == 0 || rate > MAX_RATE {
            return bad(format!("a sample rate of {rate} Hz"));
        }
        let comments = reader
            .comment_hdr
            .comment_list
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Ok(Self {
            reader: Some(reader),
            rate,
            channels,
            total_frames,
            emitted: 0,
            comments,
            pending: Vec::new(),
        })
    }

    fn new_reader(source: Box<dyn ReadSeek>) -> Result<Reader> {
        let mut buffered = BufReader::with_capacity(READ_BUFFER, source);
        vorbis_headers::check(&mut buffered)?;
        buffered
            .seek(SeekFrom::Start(0))
            .map_err(|e| Error::invalid("ogg stream", format!("cannot seek: {e}")))?;
        catch_unwind(AssertUnwindSafe(|| OggStreamReader::new(buffered)))
            .map_err(|_| {
                Error::invalid(
                    "ogg stream",
                    "the Vorbis decoder failed on the headers".to_owned(),
                )
            })?
            .map_err(|e| {
                Error::invalid(
                    "ogg stream",
                    format!("not a readable Ogg Vorbis stream: {e}"),
                )
            })
    }

    /// The granule position of the last page, read from the end of the file.
    fn last_page_granule(source: &mut Box<dyn ReadSeek>) -> Option<u64> {
        let len = source.seek(SeekFrom::End(0)).ok()?;
        let from = len.saturating_sub(TAIL_BYTES);
        source.seek(SeekFrom::Start(from)).ok()?;
        let mut tail = Vec::with_capacity((len - from) as usize);
        source.take(len - from).read_to_end(&mut tail).ok()?;
        last_granule(&tail)
    }

    /// Frames per second.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Samples per frame.
    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// The number of frames in one pass of the file, as the file's last page says.
    #[must_use]
    pub fn total_frames(&self) -> Option<u64> {
        self.total_frames
    }

    /// The Vorbis comments (`NAME`, value) of the file.
    #[must_use]
    pub fn comments(&self) -> &[(String, String)] {
        &self.comments
    }

    /// The next piece of interleaved samples of this pass (a few hundred to a few thousand frames; it may be empty), or `None` when
    /// the pass is over.
    ///
    /// # Errors
    /// A damaged stream.
    pub fn next_chunk(&mut self) -> Result<Option<Vec<f32>>> {
        if !self.pending.is_empty() {
            return Ok(Some(std::mem::take(&mut self.pending)));
        }
        self.decode_packet()
    }

    /// Decode one packet (truncated at the end the file claims).
    fn decode_packet(&mut self) -> Result<Option<Vec<f32>>> {
        let channels = usize::from(self.channels);
        if let Some(total) = self.total_frames
            && self.emitted >= total
        {
            return Ok(None);
        }
        let Some(reader) = self.reader.as_mut() else {
            return Ok(None);
        };
        let packet = catch_unwind(AssertUnwindSafe(|| {
            reader.read_dec_packet_generic::<InterleavedSamples<f32>>()
        }))
        .map_err(|_| {
            Error::invalid(
                "ogg stream",
                "the Vorbis decoder failed on a packet".to_owned(),
            )
        })?
        .map_err(|e| Error::invalid("ogg stream", format!("damaged Vorbis audio: {e}")))?;
        let Some(packet) = packet else {
            return Ok(None);
        };
        let mut samples: Vec<f32> = packet.samples.into_iter().map(finite).collect();
        if let Some(total) = self.total_frames {
            let room = (total - self.emitted) as usize;
            samples.truncate(room.saturating_mul(channels));
        }
        self.emitted += (samples.len() / channels) as u64;
        Ok(Some(samples))
    }

    /// Start the next pass from the first packet.
    ///
    /// # Errors
    /// The reader cannot be rewound or its headers are not readable any more.
    pub fn rewind(&mut self) -> Result<()> {
        let Some(old) = self.reader.take() else {
            return bad("the stream was lost");
        };
        let mut inner = old.into_inner().into_inner();
        inner
            .seek(SeekFrom::Start(0))
            .map_err(|e| Error::invalid("ogg stream", format!("cannot rewind: {e}")))?;
        self.reader = Some(Self::new_reader(Box::new(inner))?);
        self.emitted = 0;
        self.pending.clear();
        Ok(())
    }

    /// Frames handed out so far in this pass: where the next [`next_chunk`](Self::next_chunk) starts.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.emitted - (self.pending.len() / usize::from(self.channels)) as u64
    }

    /// Move to exactly `frame` of the pass (past the end, to the end): rewind when going back, then decode forward, dropping what is
    /// skipped. A Vorbis stream can only be decoded from its start (each block overlaps the one before), so the cost is the decoding of
    /// the skipped part, here and not in the mixer.
    ///
    /// # Errors
    /// As [`rewind`](Self::rewind) and [`next_chunk`](Self::next_chunk).
    pub fn seek(&mut self, frame: u64) -> Result<()> {
        if frame < self.position() || self.reader.is_none() {
            self.rewind()?;
        }
        let channels = usize::from(self.channels);
        while self.position() < frame {
            if self.pending.is_empty() {
                match self.decode_packet()? {
                    Some(chunk) => self.pending = chunk,
                    None => return Ok(()),
                }
            }
            let skip = ((frame - self.position()) as usize).min(self.pending.len() / channels);
            self.pending.drain(..skip * channels);
        }
        Ok(())
    }

    /// Decode the rest of the pass (tests and tools; the game never does).
    ///
    /// # Errors
    /// A damaged stream.
    pub fn decode_all(&mut self) -> Result<Vec<f32>> {
        let mut out = Vec::new();
        while let Some(chunk) = self.next_chunk()? {
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// What the worker and the mixer share

#[derive(Default)]
struct Queue {
    /// Decoded interleaved samples not yet taken by the mixer.
    samples: VecDeque<f32>,
    /// `(rate, channels)` once the file has been opened.
    format: Option<(u32, u8)>,
    /// The pass is over and the stream does not loop.
    ended: bool,
    /// Why the stream cannot go on.
    failed: Option<String>,
    /// Frames the worker has decoded in total.
    decoded_frames: u64,
}

struct Shared {
    queue: Mutex<Queue>,
    closed: AtomicBool,
    looped: bool,
    /// Frames the mixer took.
    consumed_frames: AtomicU64,
    /// Blocks in which the mixer found the queue dry.
    underruns: AtomicU64,
    /// Frames in the mixer's window (not yet played).
    window_frames: AtomicU64,
}

/// What a caller can ask of a stream it started (it keeps this; the mixer has the [`StreamReader`]).
#[derive(Clone)]
pub struct StreamHandle {
    shared: Arc<Shared>,
}

/// A snapshot of a stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamStatus {
    /// `(rate, channels)` once the file is open.
    pub format: Option<(u32, u8)>,
    /// Frames decoded so far (all passes).
    pub decoded_frames: u64,
    /// Frames the mixer has taken.
    pub consumed_frames: u64,
    /// Frames waiting in the queue.
    pub queued_frames: u64,
    /// Frames waiting in the mixer's window.
    pub window_frames: u64,
    /// Times the mixer found the queue dry while the stream was not over.
    pub underruns: u64,
    /// A non-looping stream has played to its end.
    pub ended: bool,
    /// The stream failed (a missing file, a damaged one) and why.
    pub failed: Option<String>,
}

impl StreamHandle {
    /// What the stream is doing.
    #[must_use]
    pub fn status(&self) -> StreamStatus {
        let q = lock(&self.shared.queue);
        let channels = q.format.map_or(1, |(_, c)| u64::from(c.max(1)));
        StreamStatus {
            format: q.format,
            decoded_frames: q.decoded_frames,
            consumed_frames: self.shared.consumed_frames.load(Ordering::Relaxed),
            queued_frames: q.samples.len() as u64 / channels,
            window_frames: self.shared.window_frames.load(Ordering::Relaxed),
            underruns: self.shared.underruns.load(Ordering::Relaxed),
            ended: q.ended,
            failed: q.failed.clone(),
        }
    }

    /// Bytes of decoded audio the stream holds now (queue and window).
    #[must_use]
    pub fn buffered_bytes(&self) -> u64 {
        let s = self.status();
        let channels = s.format.map_or(1, |(_, c)| u64::from(c));
        (s.queued_frames + s.window_frames) * channels * 4
    }
}

/// The mixer's end of a stream: pulls decoded frames into a window it plays from. Created by [`StreamHub::open`].
pub struct StreamReader {
    shared: Arc<Shared>,
    format: OnceLock<(u32, u8)>,
    /// Interleaved samples from frame `origin` on.
    window: Vec<f32>,
    origin: u64,
}

impl Drop for StreamReader {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
    }
}

impl StreamReader {
    /// Whether the file starts over at its end, so that the voice has no end of its own (a level's music).
    pub(crate) fn looped(&self) -> bool {
        self.shared.looped
    }

    /// `(rate, channels)`, once the worker has opened the file; `None` before (the voice waits).
    pub(crate) fn format(&self) -> Option<(u32, u8)> {
        if let Some(f) = self.format.get() {
            return Some(*f);
        }
        let f = lock(&self.shared.queue).format?;
        let _ = self.format.set(f);
        Some(f)
    }

    /// The stream cannot go on (the file is missing or damaged).
    pub(crate) fn failed(&self) -> bool {
        lock(&self.shared.queue).failed.is_some()
    }

    /// Pull frames until the window reaches `end` (an absolute frame index, exclusive) or the queue is dry. Returns whether the stream is
    /// over (it ended and nothing is left).
    pub(crate) fn fill_to(&mut self, end: u64, channels: usize) -> bool {
        let have = self.origin + (self.window.len() / channels) as u64;
        let mut over = false;
        if have < end {
            let want = (end - have) as usize * channels;
            let mut q = lock(&self.shared.queue);
            let n = want.min(q.samples.len()) / channels * channels;
            self.window.extend(q.samples.drain(..n));
            over = q.ended && q.samples.is_empty();
            drop(q);
            self.shared
                .consumed_frames
                .fetch_add((n / channels) as u64, Ordering::Relaxed);
        }
        over
    }

    /// The absolute frame index just past the last frame in the window.
    pub(crate) fn available_end(&self, channels: usize) -> u64 {
        self.origin + (self.window.len() / channels) as u64
    }

    /// The sample of `channel` at absolute frame `frame` (which must be in the window).
    pub(crate) fn sample(&self, frame: u64, channel: usize, channels: usize) -> f32 {
        let i = (frame - self.origin) as usize * channels + channel.min(channels - 1);
        self.window[i]
    }

    /// Drop the frames before `frame` (played).
    pub(crate) fn release_before(&mut self, frame: u64, channels: usize) {
        if frame > self.origin {
            let drop_frames = ((frame - self.origin) as usize).min(self.window.len() / channels);
            self.window.drain(..drop_frames * channels);
            self.origin += drop_frames as u64;
        }
        self.shared
            .window_frames
            .store((self.window.len() / channels) as u64, Ordering::Relaxed);
    }

    /// The mixer found the stream dry in this block.
    pub(crate) fn note_underrun(&self) {
        self.shared.underruns.fetch_add(1, Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The worker

enum Message {
    Open {
        vfs: Arc<dyn Vfs>,
        path: VfsPath,
        shared: Arc<Shared>,
    },
    Source {
        source: Box<dyn ReadSeek>,
        shared: Arc<Shared>,
    },
    Shutdown,
}

struct Job {
    decoder: OggDecoder,
    shared: Arc<Shared>,
    channels: usize,
    done: bool,
}

/// The worker thread that decodes every stream. See the module documentation.
pub struct StreamHub {
    tx: Sender<Message>,
    thread: Option<JoinHandle<()>>,
    cfg: StreamConfig,
}

impl StreamHub {
    /// Start the worker.
    ///
    /// # Errors
    /// The thread cannot start.
    pub fn new(cfg: StreamConfig) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ss2-audio-stream".to_owned())
            .spawn(move || {
                crate::priority::raise(crate::priority::ThreadRole::Decoder);
                run(&rx, cfg);
            })
            .map_err(|e| Error::invalid("audio stream", format!("cannot start the thread: {e}")))?;
        Ok(Self {
            tx,
            thread: Some(thread),
            cfg,
        })
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> StreamConfig {
        self.cfg
    }

    fn shared(looped: bool) -> Arc<Shared> {
        Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            closed: AtomicBool::new(false),
            looped,
            consumed_frames: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            window_frames: AtomicU64::new(0),
        })
    }

    fn pair(shared: Arc<Shared>) -> (StreamReader, StreamHandle) {
        (
            StreamReader {
                shared: Arc::clone(&shared),
                format: OnceLock::new(),
                window: Vec::new(),
                origin: 0,
            },
            StreamHandle { shared },
        )
    }

    /// Start streaming `path` of `vfs`. Returns at once: the file is opened and read by the worker (a missing or damaged file shows in
    /// [`StreamHandle::status`] and the voice that plays the reader ends). `looped` makes the stream start over at its end.
    pub fn open(
        &self,
        vfs: Arc<dyn Vfs>,
        path: &VfsPath,
        looped: bool,
    ) -> (StreamReader, StreamHandle) {
        let shared = Self::shared(looped);
        let _ = self.tx.send(Message::Open {
            vfs,
            path: path.clone(),
            shared: Arc::clone(&shared),
        });
        Self::pair(shared)
    }

    /// Start streaming from a reader the caller opened (tests, tools).
    pub fn open_source(
        &self,
        source: Box<dyn ReadSeek>,
        looped: bool,
    ) -> (StreamReader, StreamHandle) {
        let shared = Self::shared(looped);
        let _ = self.tx.send(Message::Source {
            source,
            shared: Arc::clone(&shared),
        });
        Self::pair(shared)
    }
}

impl Drop for StreamHub {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Shutdown);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::warn!("audio: the stream thread ended with a panic");
        }
    }
}

fn start_job(source: Box<dyn ReadSeek>, shared: Arc<Shared>) -> Option<Job> {
    match OggDecoder::open(source) {
        Ok(decoder) => {
            let channels = decoder.channels();
            if channels > 2 {
                lock(&shared.queue).failed =
                    Some(format!("{channels} channels: only mono and stereo play"));
                return None;
            }
            lock(&shared.queue).format = Some((decoder.rate(), channels as u8));
            Some(Job {
                decoder,
                shared,
                channels: usize::from(channels),
                done: false,
            })
        }
        Err(e) => {
            tracing::warn!("audio: a stream cannot be opened: {e}");
            lock(&shared.queue).failed = Some(e.to_string());
            None
        }
    }
}

fn run(rx: &Receiver<Message>, cfg: StreamConfig) {
    let mut jobs: Vec<Job> = Vec::new();
    loop {
        // New streams.
        let mut idle_wait = Some(Duration::from_millis(cfg.idle_ms.max(1)));
        loop {
            let message = match idle_wait.take() {
                // Nothing to feed: sleep until there is a stream.
                Some(_) if jobs.is_empty() => match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => return,
                },
                Some(wait) if jobs.iter().all(|j| j.done || is_full(j, cfg)) => {
                    match rx.recv_timeout(wait) {
                        Ok(m) => Some(m),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                _ => rx.try_recv().ok(),
            };
            let Some(message) = message else { break };
            match message {
                Message::Shutdown => return,
                Message::Open { vfs, path, shared } => {
                    // T07-096: this one thread serves every stream: a file that makes the reader panic fails that stream and no other.
                    let kept = Arc::clone(&shared);
                    let started = catch_unwind(AssertUnwindSafe(|| match vfs.open(&path) {
                        Ok(source) => start_job(source, shared),
                        Err(e) => {
                            tracing::warn!("audio: cannot open {path}: {e}");
                            lock(&shared.queue).failed = Some(format!("cannot open {path}: {e}"));
                            None
                        }
                    }));
                    jobs.extend(started.unwrap_or_else(|panic| panic_failed(&kept, &*panic)));
                }
                Message::Source { source, shared } => {
                    let kept = Arc::clone(&shared);
                    let started = catch_unwind(AssertUnwindSafe(|| start_job(source, shared)));
                    jobs.extend(started.unwrap_or_else(|panic| panic_failed(&kept, &*panic)));
                }
            }
        }
        jobs.retain(|j| !j.shared.closed.load(Ordering::Acquire));
        for job in &mut jobs {
            if !job.done
                && !is_full(job, cfg)
                && let Err(panic) = catch_unwind(AssertUnwindSafe(|| feed(job, cfg)))
            {
                let why = ss2_core::crash::payload_message(&*panic);
                fail(
                    job,
                    &Error::invalid("ogg stream", format!("panicked: {why}")),
                );
            }
        }
    }
}

/// A stream whose file made the worker panic before its first packet: it failed, and its voice ends.
fn panic_failed(shared: &Shared, panic: &(dyn std::any::Any + Send)) -> Option<Job> {
    let why = ss2_core::crash::payload_message(panic);
    tracing::warn!("audio: a stream made the reader panic: {why}");
    let mut q = lock(&shared.queue);
    q.failed = Some(format!("panicked: {why}"));
    q.ended = true;
    None
}

fn target_frames(job: &Job, cfg: StreamConfig) -> usize {
    (u64::from(cfg.buffer_ms) * u64::from(job.decoder.rate()) / 1000).max(1) as usize
}

fn is_full(job: &Job, cfg: StreamConfig) -> bool {
    lock(&job.shared.queue).samples.len() / job.channels >= target_frames(job, cfg)
}

/// Decode up to one slice of packets for `job`.
fn feed(job: &mut Job, cfg: StreamConfig) {
    for _ in 0..cfg.slice_packets.max(1) {
        match job.decoder.next_chunk() {
            Ok(Some(chunk)) => {
                let mut q = lock(&job.shared.queue);
                q.decoded_frames += (chunk.len() / job.channels) as u64;
                q.samples.extend(chunk);
                if q.samples.len() / job.channels >= target_frames(job, cfg) {
                    return;
                }
            }
            Ok(None) => {
                if job.shared.looped {
                    // A file with no frames would loop forever without a sample: treat it as over.
                    if job.decoder.position() == 0 {
                        lock(&job.shared.queue).ended = true;
                        job.done = true;
                        return;
                    }
                    if let Err(e) = job.decoder.rewind() {
                        fail(job, &e);
                        return;
                    }
                } else {
                    lock(&job.shared.queue).ended = true;
                    job.done = true;
                    return;
                }
            }
            Err(e) => {
                fail(job, &e);
                return;
            }
        }
    }
}

fn fail(job: &mut Job, e: &Error) {
    tracing::warn!("audio: a stream failed: {e}");
    let mut q = lock(&job.shared.queue);
    q.failed = Some(e.to_string());
    q.ended = true;
    job.done = true;
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
