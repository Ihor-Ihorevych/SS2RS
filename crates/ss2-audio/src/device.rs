//! The output devices (T06-001): a trait the mixer thread talks to, the real one on top of `cpal`, and a **null device** for servers
//! and tests that needs no sound hardware.
//!
//! A backend is told to *open*: it learns the device's rate and channel count, takes the **reader** end of the frame ring and
//! plays what is in it (a real device from its own callback thread, the null device from the mixer thread's `poll`). The mixer
//! thread asks each tick whether the device is still alive ([`DeviceHealth`]); a lost one is closed and opened again later, maybe
//! at another rate, with a new ring.
//!
//! The device callback of [`CpalBackend`] **never allocates and never takes a lock**: it reads the ring (atomics), converts to the
//! device's sample format and channel layout in place, and bumps counters. It pads with silence when the ring runs dry and counts
//! that as an underrun, which the mixer thread answers with a longer latency.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::ring::RingReader;
use crate::speakers::read_frames;

/// Why a device could not be opened or was lost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceError(pub String);

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DeviceError {}

/// Counters the device side bumps and the mixer thread reads (relaxed atomics: they are statistics).
#[derive(Debug, Default)]
pub struct DeviceCounters {
    /// Callbacks in which the ring did not hold what the device asked for.
    pub underruns: AtomicU64,
    /// Times the device had played all it held before its callback ran again: the system woke the callback too late, however full
    /// the ring was (T06-026). As far as the audio API says so: PipeWire behind ALSA often does not.
    pub late: AtomicU64,
    /// Data callbacks run (the null device counts its polls).
    pub callbacks: AtomicU64,
    /// Frames handed to the device.
    pub frames_played: AtomicU64,
    /// The time from the last data callback to the moment its first frame plays, as the audio API predicts it, in
    /// microseconds; 0 when the API has said nothing.
    pub delay_us: AtomicU64,
}

/// What the mixer thread asks of a device.
#[derive(Clone, Debug)]
pub struct DeviceRequest {
    /// The device buffer size to ask for, in frames at the device's rate; the device may clamp it or ignore it. 0: the driver's.
    pub buffer_frames: u32,
    /// The name of the output device to open (as [`CpalBackend::output_device_names`] lists it); `None`: the system's default.
    /// A device of that name that is not there is an error: the engine then asks again for the default.
    pub device: Option<String>,
    /// Where the device side reports.
    pub counters: Arc<DeviceCounters>,
}

/// What an opened device is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedDevice {
    /// The device's name, for the log.
    pub name: String,
    /// Frames per second the device plays at: the ring must be filled at this rate.
    pub sample_rate: u32,
    /// Channels of the device: 6 and 8 are fed as 5.1 and 7.1 ([`Speakers`](crate::Speakers)), one gets the mean of left and
    /// right, any other count takes stereo on the first two.
    pub channels: u16,
    /// The buffer size in frames it was opened with, when known.
    pub buffer_frames: Option<u32>,
}

/// Whether an opened device is still there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceHealth {
    /// Playing.
    Running,
    /// Gone (unplugged, driver reset, stream invalidated, stalled): close it and open again.
    Lost(String),
}

/// An output device. Used from the mixer thread only; the callback side lives behind it.
pub trait OutputBackend {
    /// Open the default output device, ready to consume `reader` at the rate it returns once [`start`](Self::start)ed.
    ///
    /// # Errors
    /// [`DeviceError`] when there is no device, it is busy, or no configuration works.
    fn open(
        &mut self,
        request: &DeviceRequest,
        reader: RingReader,
    ) -> Result<OpenedDevice, DeviceError>;

    /// Start playing (after [`open`](Self::open), once the ring holds the first blocks, so the device does not start on an empty ring).
    ///
    /// # Errors
    /// [`DeviceError`] when the device cannot be started.
    fn start(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }

    /// Called once per mixer tick while open: check the device (and, for a device that has no thread of its own, play).
    fn poll(&mut self) -> DeviceHealth;

    /// Stop and release the device (and the reader).
    fn close(&mut self);

    /// Whether the device plays what is in the ring without being polled (a real one does; a manually paced test device does not),
    /// so that shutdown knows whether waiting for the ring to drain is useful.
    fn drains_by_itself(&self) -> bool {
        true
    }

    /// How to list the names of the output devices that can be asked for, from any thread; `None` when the backend cannot say. The
    /// engine uses it to see that a chosen device that was not there at the start is there now (T06-091).
    fn device_lister(&self) -> Option<DeviceLister> {
        None
    }
}

/// A way to list the names of the output devices (see [`OutputBackend::device_lister`]).
pub type DeviceLister = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

// ------------------------------------------------------------------------------------------------------------------------
// The null device
// ------------------------------------------------------------------------------------------------------------------------

#[derive(Debug)]
struct NullState {
    rate: u32,
    realtime: bool,
    available: bool,
    lost: bool,
    demand: usize,
    capture: bool,
    capture_limit_frames: usize,
    captured: Vec<f32>,
    opens: usize,
    drained_frames: u64,
    /// The named devices this null "system" has besides its default.
    devices: Vec<String>,
    channels: u16,
    delay: Duration,
}

/// A headless output: it "plays" by taking frames from the ring and, if asked, keeping them. Cloning gives another handle to the
/// same device, so a test (or a server) keeps one while the engine owns the backend made from it.
///
/// Two paces: **realtime** drains at the device rate by the wall clock, like a sound card would (a server with no audio hardware,
/// `--play-sound` with capture); **manual** drains only what [`consume`](Self::consume) asks for, so a test decides exactly when
/// and how much the "device" takes.
///
/// A test can pull the plug: [`lose`](Self::lose) makes the next health check report the device lost, and
/// [`set_available(false)`](Self::set_available) makes opening fail, until it is plugged back in (possibly at another
/// [`rate`](Self::set_rate)).
#[derive(Clone, Debug)]
pub struct NullDevice {
    state: Arc<Mutex<NullState>>,
}

impl NullDevice {
    fn with(rate: u32, realtime: bool) -> Self {
        Self {
            state: Arc::new(Mutex::new(NullState {
                rate,
                realtime,
                available: true,
                lost: false,
                demand: 0,
                capture: false,
                // Ten minutes of 48 kHz audio: a runaway capture must not eat the machine.
                capture_limit_frames: 48_000 * 600,
                captured: Vec::new(),
                opens: 0,
                drained_frames: 0,
                devices: Vec::new(),
                channels: 2,
                delay: Duration::ZERO,
            })),
        }
    }

    /// A device that plays in real time at `rate` frames per second and keeps nothing (unless [`set_capture`](Self::set_capture)).
    pub fn realtime(rate: u32) -> Self {
        Self::with(rate, true)
    }

    /// A device that takes only what [`consume`](Self::consume) asks for.
    pub fn manual(rate: u32) -> Self {
        Self::with(rate, false)
    }

    fn lock(&self) -> MutexGuard<'_, NullState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Let a manual device take `frames` more frames (as the engine produces them).
    pub fn consume(&self, frames: usize) {
        self.lock().demand += frames;
    }

    /// The channels the device opens with next (2 at first; 6 and 8 are surround).
    pub fn set_channels(&self, channels: u16) {
        self.lock().channels = channels.max(1);
    }

    /// The callback-to-playback delay the device claims, as a real audio API does (none at first).
    pub fn set_delay(&self, delay: Duration) {
        self.lock().delay = delay;
    }

    /// Keep what is played (interleaved in the device's channels at its rate), up to ten minutes of 48 kHz stereo.
    pub fn set_capture(&self, on: bool) {
        self.lock().capture = on;
    }

    /// Everything captured so far (a copy).
    pub fn captured(&self) -> Vec<f32> {
        self.lock().captured.clone()
    }

    /// How many frames have been captured.
    pub fn captured_frames(&self) -> usize {
        let s = self.lock();
        s.captured.len() / usize::from(s.channels)
    }

    /// Frames taken from the ring since creation (captured or not).
    pub fn played_frames(&self) -> u64 {
        self.lock().drained_frames
    }

    /// Pull the plug: the next health check reports the device lost. Opening works again only after
    /// [`set_available(true)`](Self::set_available) was not turned off; to keep it away, turn it off too.
    pub fn lose(&self) {
        self.lock().lost = true;
    }

    /// Whether opening works. While it does not, every open fails (the device is unplugged).
    pub fn set_available(&self, available: bool) {
        self.lock().available = available;
    }

    /// The rate the device opens at next (a device that comes back with another rate).
    pub fn set_rate(&self, rate: u32) {
        self.lock().rate = rate;
    }

    /// The named devices that can be asked for besides the default (none at first).
    pub fn set_devices(&self, names: &[&str]) {
        self.lock().devices = names.iter().map(|n| (*n).to_owned()).collect();
    }

    /// The named devices, as [`set_devices`](Self::set_devices) gave them.
    pub fn device_names(&self) -> Vec<String> {
        self.lock().devices.clone()
    }

    /// How many times the device was opened.
    pub fn opens(&self) -> usize {
        self.lock().opens
    }

    /// A backend for the engine to own.
    pub fn backend(&self) -> NullBackend {
        NullBackend {
            device: self.clone(),
            reader: None,
            last: None,
            owed: 0.0,
            counters: None,
        }
    }
}

/// The [`OutputBackend`] of a [`NullDevice`].
pub struct NullBackend {
    device: NullDevice,
    reader: Option<RingReader>,
    last: Option<Instant>,
    owed: f64,
    counters: Option<Arc<DeviceCounters>>,
}

impl OutputBackend for NullBackend {
    fn open(
        &mut self,
        request: &DeviceRequest,
        reader: RingReader,
    ) -> Result<OpenedDevice, DeviceError> {
        let mut s = self.device.lock();
        if !s.available {
            return Err(DeviceError("the null device is unplugged".to_owned()));
        }
        if let Some(name) = &request.device
            && !s.devices.contains(name)
        {
            return Err(DeviceError(format!("there is no output device {name:?}")));
        }
        s.lost = false;
        s.opens += 1;
        let (rate, channels, delay) = (s.rate, s.channels, s.delay);
        drop(s);
        request
            .counters
            .delay_us
            .store(delay.as_micros() as u64, Ordering::Relaxed);
        self.reader = Some(reader);
        self.last = Some(Instant::now());
        self.owed = 0.0;
        self.counters = Some(Arc::clone(&request.counters));
        Ok(OpenedDevice {
            name: request
                .device
                .clone()
                .unwrap_or_else(|| "null device".to_owned()),
            sample_rate: rate,
            channels,
            buffer_frames: None,
        })
    }

    fn poll(&mut self) -> DeviceHealth {
        let now = Instant::now();
        let mut s = self.device.lock();
        if s.lost {
            return DeviceHealth::Lost("the null device was unplugged".to_owned());
        }
        let Some(reader) = self.reader.as_mut() else {
            return DeviceHealth::Lost("the null device is not open".to_owned());
        };
        let wanted = if s.realtime {
            let last = self.last.replace(now).unwrap_or(now);
            self.owed += now.duration_since(last).as_secs_f64() * f64::from(s.rate);
            let whole = self.owed.floor();
            self.owed -= whole;
            whole as usize
        } else {
            std::mem::take(&mut s.demand)
        };
        let capture = s.capture;
        let channels = usize::from(s.channels);
        let limit = s.capture_limit_frames * 2;
        let room = limit.saturating_sub(s.captured.len());
        let mut kept = Vec::new();
        let got = read_frames(reader, channels, wanted, |frame| {
            if capture {
                kept.extend((0..channels).map(|i| frame.get(i).copied().unwrap_or(0.0)));
            }
        });
        if capture {
            kept.truncate(room - room % channels);
            s.captured.extend_from_slice(&kept);
        }
        s.drained_frames += got as u64;
        if let Some(c) = &self.counters {
            c.callbacks.fetch_add(1, Ordering::Relaxed);
            c.frames_played.fetch_add(got as u64, Ordering::Relaxed);
            if s.realtime && got < wanted {
                c.underruns.fetch_add(1, Ordering::Relaxed);
            }
        }
        // A manual device keeps the demand it could not meet yet (the engine had not produced it).
        if !s.realtime && got < wanted {
            s.demand += wanted - got;
        }
        DeviceHealth::Running
    }

    fn close(&mut self) {
        self.reader = None;
    }

    fn drains_by_itself(&self) -> bool {
        self.device.lock().realtime
    }

    fn device_lister(&self) -> Option<DeviceLister> {
        let device = self.device.clone();
        Some(Arc::new(move || device.device_names()))
    }
}

// ------------------------------------------------------------------------------------------------------------------------
// The real device (the `device` feature; a build without it, such as the dedicated server's, has a stand-in that never opens)
// ------------------------------------------------------------------------------------------------------------------------

#[cfg(feature = "device")]
mod cpal_device;
#[cfg(feature = "device")]
pub use cpal_device::CpalBackend;
#[cfg(not(feature = "device"))]
mod no_device;
#[cfg(not(feature = "device"))]
pub use no_device::CpalBackend;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::frame_ring;
    use std::time::Duration;

    fn counters() -> Arc<DeviceCounters> {
        Arc::new(DeviceCounters::default())
    }

    #[test]
    fn a_manual_null_device_takes_only_what_it_is_told_to_and_captures_it() {
        let dev = NullDevice::manual(48_000);
        dev.set_capture(true);
        let mut backend = dev.backend();
        let (mut w, r) = frame_ring(100);
        let opened = backend
            .open(
                &DeviceRequest {
                    buffer_frames: 0,
                    device: None,
                    counters: counters(),
                },
                r,
            )
            .unwrap();
        assert_eq!((opened.sample_rate, opened.channels), (48_000, 2));
        w.push(&(0..20).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(backend.poll(), DeviceHealth::Running);
        assert_eq!(dev.captured_frames(), 0, "nothing asked for yet");
        dev.consume(4);
        backend.poll();
        assert_eq!(dev.captured(), (0..8).map(|i| i as f32).collect::<Vec<_>>());
        // Asked for more than is there: the rest stays owed and is taken when it arrives.
        dev.consume(10);
        backend.poll();
        assert_eq!(dev.captured_frames(), 10);
        w.push(&[0.0; 8]);
        backend.poll();
        assert_eq!(dev.captured_frames(), 14);
        assert_eq!(dev.played_frames(), 14);
    }

    #[test]
    fn an_unplugged_null_device_is_reported_lost_and_refuses_to_open_until_it_is_back() {
        let dev = NullDevice::manual(44_100);
        let mut backend = dev.backend();
        let req = DeviceRequest {
            buffer_frames: 0,
            device: None,
            counters: counters(),
        };
        let (_w, r) = frame_ring(8);
        backend.open(&req, r).unwrap();
        dev.lose();
        dev.set_available(false);
        assert!(matches!(backend.poll(), DeviceHealth::Lost(_)));
        backend.close();
        let (_w, r) = frame_ring(8);
        assert!(backend.open(&req, r).is_err());
        dev.set_available(true);
        dev.set_rate(48_000);
        let (_w, r) = frame_ring(8);
        assert_eq!(backend.open(&req, r).unwrap().sample_rate, 48_000);
        assert_eq!(backend.poll(), DeviceHealth::Running);
        assert_eq!(dev.opens(), 2);
    }

    #[test]
    fn a_realtime_null_device_drains_by_the_clock() {
        let dev = NullDevice::realtime(1_000);
        let mut backend = dev.backend();
        let c = counters();
        let (mut w, r) = frame_ring(2_000);
        backend
            .open(
                &DeviceRequest {
                    buffer_frames: 0,
                    device: None,
                    counters: Arc::clone(&c),
                },
                r,
            )
            .unwrap();
        w.push(&[0.0; 2 * 1_000]);
        std::thread::sleep(Duration::from_millis(120));
        backend.poll();
        let played = dev.played_frames();
        assert!(
            (60..=400).contains(&played),
            "{played} frames in about 120 ms at 1 kHz"
        );
    }
}
