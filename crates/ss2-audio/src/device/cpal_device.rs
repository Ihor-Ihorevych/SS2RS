//! The real output device on top of `cpal` (WASAPI, CoreAudio, ALSA, ...), built with the `device` feature.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

use super::{
    DeviceCounters, DeviceError, DeviceHealth, DeviceRequest, OpenedDevice, OutputBackend,
};
use crate::ring::RingReader;
use crate::speakers::read_frames;

/// A device that has not run its callback for this long is considered stalled (a driver that hung, a device that went away
/// without saying so).
const STALL: Duration = Duration::from_secs(3);

struct CpalFlags {
    lost: AtomicBool,
    reason: Mutex<String>,
}

/// An output device through `cpal` (WASAPI, CoreAudio, ALSA, ...), the default one or one asked for by name, opened at its own preferred rate and channel layout
/// so the system does not convert behind our back.
#[derive(Default)]
pub struct CpalBackend {
    stream: Option<cpal::Stream>,
    flags: Option<Arc<CpalFlags>>,
    counters: Option<Arc<DeviceCounters>>,
    seen_callbacks: u64,
    seen_at: Option<Instant>,
}

impl CpalBackend {
    /// A backend that opens the output device a [`DeviceRequest`] names when asked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the host has an output device at all (for a start-up message; opening is what decides).
    pub fn default_device_name() -> Option<String> {
        let device = cpal::default_host().default_output_device()?;
        device_name(&device)
    }

    /// The names of the host's output devices, each once, in the host's order. Asks the system every time.
    pub fn output_device_names() -> Vec<String> {
        let Ok(devices) = cpal::default_host().output_devices() else {
            return Vec::new();
        };
        let mut names: Vec<String> = Vec::new();
        for name in devices.filter_map(|d| device_name(&d)) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }
}

fn device_name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_owned())
}

/// Whether a stream error leaves the stream alive: a glitch, or a host that follows the new default device by itself.
/// Everything else, a changed default device on WASAPI included (`StreamInvalidated`), is a lost device: the engine closes
/// it and opens again.
fn keeps_stream(kind: cpal::ErrorKind) -> bool {
    matches!(
        kind,
        cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
    )
}

/// Fill the device's buffer from the ring ([`read_frames`]: stereo, 5.1 or 7.1 by the channel count), a dry ring padded with
/// silence. No allocation, no lock.
fn fill_buffer<T: Sample + FromSample<f32>>(
    data: &mut [T],
    channels: usize,
    reader: &mut RingReader,
    counters: &DeviceCounters,
) {
    let frames = data.len() / channels;
    let mut places = data.chunks_exact_mut(channels);
    let got = read_frames(reader, channels, frames, |frame| {
        if let Some(place) = places.next() {
            for (i, sample) in place.iter_mut().enumerate() {
                *sample = frame.get(i).map_or(T::EQUILIBRIUM, |v| T::from_sample(*v));
            }
        }
    });
    for s in &mut data[got * channels..] {
        *s = T::EQUILIBRIUM;
    }
    counters.callbacks.fetch_add(1, Ordering::Relaxed);
    counters
        .frames_played
        .fetch_add(got as u64, Ordering::Relaxed);
    if got < frames {
        counters.underruns.fetch_add(1, Ordering::Relaxed);
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut reader: RingReader,
    counters: Arc<DeviceCounters>,
    flags: Arc<CpalFlags>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = usize::from(config.channels.max(1));
    let errors = Arc::clone(&counters);
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let at = info.timestamp();
            if let Some(delay) = at.playback.checked_duration_since(at.callback) {
                counters
                    .delay_us
                    .store(delay.as_micros() as u64, Ordering::Relaxed);
            }
            fill_buffer(data, channels, &mut reader, &counters);
        },
        move |err: cpal::Error| {
            if keeps_stream(err.kind()) {
                if err.kind() == cpal::ErrorKind::Xrun {
                    errors.late.fetch_add(1, Ordering::Relaxed);
                }
                tracing::debug!("audio device: {err}");
                return;
            }
            if let Ok(mut reason) = flags.reason.lock() {
                *reason = err.to_string();
            }
            flags.lost.store(true, Ordering::Release);
        },
        None,
    )
}

impl OutputBackend for CpalBackend {
    fn open(
        &mut self,
        request: &DeviceRequest,
        reader: RingReader,
    ) -> Result<OpenedDevice, DeviceError> {
        self.close();
        let describe = |what: &str, e: cpal::Error| DeviceError(format!("{what}: {e}"));
        let host = cpal::default_host();
        // Only a stream on the default device is told by cpal when the default changes.
        let device = match &request.device {
            None => host
                .default_output_device()
                .ok_or_else(|| DeviceError("there is no audio output device".to_owned()))?,
            Some(wanted) => host
                .output_devices()
                .map_err(|e| describe("cannot list the output devices", e))?
                .find(|d| device_name(d).as_ref() == Some(wanted))
                .ok_or_else(|| DeviceError(format!("there is no output device {wanted:?}")))?,
        };
        let name = device_name(&device).unwrap_or_else(|| "unnamed device".to_owned());
        let supported = device
            .default_output_config()
            .map_err(|e| describe("cannot read the device's configuration", e))?;
        let format = supported.sample_format();
        let mut config = supported.config();
        let mut buffer_frames = None;
        if request.buffer_frames > 0
            && let cpal::SupportedBufferSize::Range { min, max } = *supported.buffer_size()
        {
            let n = request.buffer_frames.clamp(min, max);
            config.buffer_size = cpal::BufferSize::Fixed(n);
            buffer_frames = Some(n);
        }
        let flags = Arc::new(CpalFlags {
            lost: AtomicBool::new(false),
            reason: Mutex::new(String::new()),
        });
        // The reader moves into the callback, so a refused buffer size cannot be retried here: the engine opens again with
        // `buffer_frames: 0` (the driver's own size) when this fails.
        let counters = Arc::clone(&request.counters);
        counters.delay_us.store(0, Ordering::Relaxed);
        let built = match format {
            SampleFormat::F32 => {
                build_stream::<f32>(&device, config, reader, counters, flags.clone())
            }
            SampleFormat::I16 => {
                build_stream::<i16>(&device, config, reader, counters, flags.clone())
            }
            SampleFormat::U16 => {
                build_stream::<u16>(&device, config, reader, counters, flags.clone())
            }
            SampleFormat::I32 => {
                build_stream::<i32>(&device, config, reader, counters, flags.clone())
            }
            SampleFormat::F64 => {
                build_stream::<f64>(&device, config, reader, counters, flags.clone())
            }
            other => {
                return Err(DeviceError(format!(
                    "the device's sample format {other} is not supported"
                )));
            }
        };
        let stream = built.map_err(|e| describe("cannot open the output stream", e))?;
        self.stream = Some(stream);
        self.flags = Some(flags);
        self.counters = Some(Arc::clone(&request.counters));
        self.seen_callbacks = 0;
        self.seen_at = Some(Instant::now());
        Ok(OpenedDevice {
            name,
            sample_rate: config.sample_rate,
            channels: config.channels,
            buffer_frames,
        })
    }

    fn start(&mut self) -> Result<(), DeviceError> {
        match &self.stream {
            Some(stream) => stream
                .play()
                .map_err(|e| DeviceError(format!("cannot start the output stream: {e}"))),
            None => Err(DeviceError("the device is not open".to_owned())),
        }
    }

    fn poll(&mut self) -> DeviceHealth {
        let (Some(flags), Some(counters)) = (&self.flags, &self.counters) else {
            return DeviceHealth::Lost("the device is not open".to_owned());
        };
        if flags.lost.load(Ordering::Acquire) {
            let reason = flags.reason.lock().map(|r| r.clone()).unwrap_or_default();
            return DeviceHealth::Lost(reason);
        }
        let now = Instant::now();
        let calls = counters.callbacks.load(Ordering::Relaxed);
        if calls != self.seen_callbacks {
            self.seen_callbacks = calls;
            self.seen_at = Some(now);
        } else if self
            .seen_at
            .is_some_and(|at| now.duration_since(at) > STALL)
        {
            return DeviceHealth::Lost("the device stopped asking for audio".to_owned());
        }
        DeviceHealth::Running
    }

    fn close(&mut self) {
        // Dropping the stream stops it (and drops the reader with the callback).
        self.stream = None;
        self.flags = None;
        self.counters = None;
    }

    fn device_lister(&self) -> Option<super::DeviceLister> {
        Some(std::sync::Arc::new(Self::output_device_names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::frame_ring;

    #[test]
    fn the_callback_fills_stereo_mono_and_surround_buffers_in_every_sample_format() {
        let c = Arc::new(DeviceCounters::default());
        let (mut w, mut r) = frame_ring(8);
        w.push(&[0.5, -0.5, 0.25, 0.75]);
        let mut stereo = [9.0f32; 6];
        fill_buffer(&mut stereo, 2, &mut r, &c);
        assert_eq!(
            stereo,
            [0.5, -0.5, 0.25, 0.75, 0.0, 0.0],
            "padded with silence"
        );
        assert_eq!(c.underruns.load(Ordering::Relaxed), 1);
        assert_eq!(c.frames_played.load(Ordering::Relaxed), 2);

        w.push(&[0.5, -0.25]);
        let mut mono = [9.0f32; 2];
        fill_buffer(&mut mono, 1, &mut r, &c);
        assert_eq!(mono, [0.125, 0.0], "one channel gets the mean");

        w.push(&[0.5, -0.5]);
        let mut quad = [9.0f32; 4];
        fill_buffer(&mut quad, 4, &mut r, &c);
        assert_eq!(quad, [0.5, -0.5, 0.0, 0.0]);

        // 5.1: the ring holds a front and a rear frame for each device frame.
        w.push(&[0.5, -0.5, 0.25, -0.25]);
        let mut surround = [9.0f32; 6];
        fill_buffer(&mut surround, 6, &mut r, &c);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(surround, [0.5, -0.5, 0.0, 0.0, 0.25, -0.25]);
        #[cfg(target_os = "linux")]
        assert_eq!(surround, [0.5, -0.5, 0.25, -0.25, 0.0, 0.0]);

        w.push(&[1.0, -1.0, 0.0, 0.5]);
        let mut pcm = [7i16; 6];
        fill_buffer(&mut pcm, 2, &mut r, &c);
        assert_eq!(pcm[0], i16::MAX);
        assert!(pcm[1] <= -i16::MAX && pcm[2] == 0 && (pcm[3] - 16384).abs() <= 1);
        assert_eq!(&pcm[4..], &[0, 0]);

        w.push(&[0.0, 0.0]);
        let mut unsigned = [1u16; 2];
        fill_buffer(&mut unsigned, 2, &mut r, &c);
        assert_eq!(
            unsigned,
            [32768, 32768],
            "silence is the middle of an unsigned sample"
        );
    }

    #[test]
    fn a_changed_default_device_is_a_lost_stream_and_a_glitch_is_not() {
        assert!(!keeps_stream(cpal::ErrorKind::StreamInvalidated));
        assert!(!keeps_stream(cpal::ErrorKind::DeviceNotAvailable));
        assert!(keeps_stream(cpal::ErrorKind::Xrun));
        assert!(keeps_stream(cpal::ErrorKind::DeviceChanged));
    }
}
