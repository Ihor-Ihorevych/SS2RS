//! Tests of the audio engine (roadmap T06-001) on the headless null device: what reaches the device is what the mixer made, the
//! sample rate is converted without changing the tone, a lost device is survived and replaced, and the thread shuts down quietly.
//! Nothing here needs sound hardware.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ss2_audio::{
    AudioEngine, DeviceCounters, DeviceError, DeviceHealth, DeviceRequest, DeviceState,
    EngineConfig, NullDevice, OpenedDevice, OutputBackend, SampleBuffer, StreamConfig, StreamHub,
};
use ss2_audio_api::{Bus, Listener, PlayParams, SoundId, Spatial, VoiceId};
use ss2_core::math::Vec3;

/// Equal-power centre: cos(45 degrees) on each side.
const CENTRE: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn id(n: u32) -> SoundId {
    SoundId::from_raw(n).unwrap()
}

/// A mono sound of `freq` Hz at `rate` for `seconds`, starting at its peak so that its first frame is unmistakable.
fn tone(rate: u32, freq: f64, amp: f32, seconds: f64) -> SampleBuffer {
    let frames = (f64::from(rate) * seconds) as usize;
    let samples = (0..frames)
        .map(|n| {
            amp * (2.0 * std::f64::consts::PI * freq * n as f64 / f64::from(rate)).cos() as f32
        })
        .collect();
    SampleBuffer::new(rate, 1, samples).unwrap()
}

/// The same as a sine that starts and ends at zero (a whole number of periods), so that the sound's own start and end are not steps.
fn sine(rate: u32, freq: f64, amp: f32, seconds: f64) -> SampleBuffer {
    let frames = (f64::from(rate) * seconds) as usize;
    let samples = (0..frames)
        .map(|n| {
            amp * (2.0 * std::f64::consts::PI * freq * n as f64 / f64::from(rate)).sin() as f32
        })
        .collect();
    SampleBuffer::new(rate, 1, samples).unwrap()
}

/// Wait for `cond` (polled every 2 ms), panicking with `what` after `secs`.
fn wait_for(secs: f64, what: &str, mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while !cond() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Let a manual device play until it has captured `frames` frames.
///
/// The pace is one 256-frame block per poll, so the time this takes is set by how long the
/// runner's 2 ms sleep really lasts: 192,000 frames at 96 kHz are 750 polls, which a loaded macOS
/// runner (sleeps of 13 ms and more) did not finish in 10 s. The limit only has to catch a hang.
fn play_until(dev: &NullDevice, frames: usize) {
    wait_for(120.0, "the device to capture enough frames", || {
        dev.consume(256);
        dev.captured_frames() >= frames
    });
}

fn first_sound_frame(captured: &[f32]) -> usize {
    captured
        .as_chunks::<2>()
        .0
        .iter()
        .position(|f| f[0] != 0.0 || f[1] != 0.0)
        .expect("the captured audio is not silent")
}

/// One-bin DFT level of `freq` in the left channel of interleaved stereo.
fn level_at(samples: &[f32], rate: u32, freq: f64) -> f64 {
    let frames = samples.len() / 2;
    let (mut re, mut im) = (0.0, 0.0);
    for n in 0..frames {
        let a = 2.0 * std::f64::consts::PI * freq * n as f64 / f64::from(rate);
        let s = f64::from(samples[2 * n]);
        re += s * a.cos();
        im += s * a.sin();
    }
    2.0 * (re * re + im * im).sqrt() / frames as f64
}

fn started(device: &NullDevice) -> AudioEngine {
    let engine = AudioEngine::start_null(EngineConfig::default(), device).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    engine
}

#[test]
fn what_the_mixer_makes_reaches_the_device_unchanged_at_the_mixing_rate() {
    let dev = NullDevice::manual(44_100);
    dev.set_capture(true);
    let engine = started(&dev);
    let source = tone(44_100, 440.0, 0.5, 1.0);
    engine.add_sound(id(1), source.clone());
    let voice = engine.play(id(1), &PlayParams::sfx()).unwrap();
    assert!(engine.is_playing(voice), "queued counts as playing");
    play_until(&dev, 20_000);
    let out = dev.captured();
    let onset = first_sound_frame(&out);
    // The first block of a new voice fades in; from the second on every frame is the source times the centre gain.
    for n in 512..8_000 {
        let want = source.samples.get(n).unwrap() * CENTRE;
        let (l, r) = (out[2 * (onset + n)], out[2 * (onset + n) + 1]);
        assert!(
            (l - want).abs() < 1e-6 && (r - want).abs() < 1e-6,
            "frame {n}: {l} {r} against {want}"
        );
    }
    let status = engine.status();
    assert!(matches!(
        status.device,
        DeviceState::Open {
            sample_rate: 44_100,
            channels: 2,
            ..
        }
    ));
    assert_eq!((status.device_opens, status.device_losses), (1, 0));
    engine.shutdown();
}

#[test]
fn a_tone_keeps_its_frequency_and_level_when_the_device_runs_at_another_rate() {
    for device_rate in [48_000u32, 96_000, 22_050] {
        let dev = NullDevice::manual(device_rate);
        dev.set_capture(true);
        let engine = started(&dev);
        // 1 kHz at 44.1 kHz, looped, so there is as much of it as the test wants.
        engine.add_sound(id(1), tone(44_100, 1_000.0, 0.8, 0.5));
        engine
            .play(id(1), &PlayParams::sfx().looped().with_volume(1.0))
            .unwrap();
        play_until(&dev, device_rate as usize * 2);
        let out = dev.captured();
        let onset = first_sound_frame(&out);
        // Two seconds of the steady state after the first block's fade-in, at the device rate.
        let from = onset + 2_000;
        let steady = &out[2 * from..2 * (from + device_rate as usize)];
        // A loop of 22,050 frames joins its end to its start: 1 kHz in 0.5 s is exactly 500 periods, so the join is seamless.
        let level = level_at(steady, device_rate, 1_000.0);
        let want = 0.8 * f64::from(CENTRE);
        assert!(
            (level - want).abs() < 0.004,
            "{device_rate} Hz: level {level} against {want}"
        );
        assert!(
            level_at(steady, device_rate, 1_500.0) < 0.01
                && level_at(steady, device_rate, 700.0) < 0.01,
            "{device_rate} Hz: energy next to the tone"
        );
        // No click: the biggest step of a 1 kHz sine is far below this, and a seam or a dropout would be above it.
        let step = steady
            .as_chunks::<2>()
            .0
            .iter()
            .zip(steady.as_chunks::<2>().0.iter().skip(1))
            .map(|(a, b)| (b[0] - a[0]).abs())
            .fold(0.0f32, f32::max);
        let limit =
            2.0 * (std::f32::consts::PI * 1_000.0 / device_rate as f32).sin() * 0.8 * CENTRE * 1.02;
        assert!(step < limit, "{device_rate} Hz: step {step} over {limit}");
        engine.shutdown();
    }
}

#[test]
fn a_one_shot_ends_by_itself_and_a_stop_fades_without_a_click() {
    let dev = NullDevice::manual(44_100);
    dev.set_capture(true);
    let engine = started(&dev);
    engine.add_sound(id(1), sine(44_100, 300.0, 0.6, 0.1));
    engine.add_sound(id(2), sine(44_100, 300.0, 0.6, 5.0));
    let short = engine.play(id(1), &PlayParams::sfx()).unwrap();
    let long = engine.play(id(2), &PlayParams::sfx()).unwrap();
    wait_for(10.0, "the one-shot to end", || {
        dev.consume(256);
        !engine.is_playing(short)
    });
    assert!(engine.is_playing(long));
    engine.stop(long, 0.0);
    wait_for(10.0, "the stop", || {
        dev.consume(256);
        !engine.is_playing(long)
    });
    // Let it play on into silence, then look at the whole capture for steps.
    let before = dev.captured_frames();
    play_until(&dev, before + 4_000);
    let out = dev.captured();
    let worst = out
        .as_chunks::<2>()
        .0
        .iter()
        .zip(out.as_chunks::<2>().0.iter().skip(1))
        .map(|(a, b)| (b[0] - a[0]).abs())
        .fold(0.0f32, f32::max);
    // The loudest step of 300 Hz at 0.6 * 0.707 * 2 voices is about 0.036; a cut would be ten times that.
    assert!(worst < 0.06, "step {worst}");
    let tail = &out[out.len() - 2 * 500..];
    assert!(
        tail.iter().all(|s| s.abs() < 1e-3),
        "silence after the stop"
    );
    engine.shutdown();
}

#[test]
fn a_lost_device_is_survived_voices_keep_time_and_a_new_device_at_another_rate_takes_over() {
    let dev = NullDevice::manual(44_100);
    dev.set_capture(true);
    let engine = started(&dev);
    engine.add_sound(id(1), tone(44_100, 440.0, 0.8, 1.0));
    engine.add_sound(id(2), tone(44_100, 440.0, 0.8, 0.25));
    let looped = engine.play(id(1), &PlayParams::sfx().looped()).unwrap();
    play_until(&dev, 5_000);
    assert_eq!(engine.status().device_opens, 1);

    // Pull the plug, and keep it out.
    dev.lose();
    dev.set_available(false);
    wait_for(5.0, "the loss to be noticed", || {
        matches!(engine.status().device, DeviceState::Closed { .. })
    });
    assert_eq!(engine.status().device_losses, 1);
    // With no device a one-shot still ends on time (a quarter of a second of the wall clock), and a loop is still there.
    let started_at = Instant::now();
    let shot = engine.play(id(2), &PlayParams::sfx()).unwrap();
    assert!(engine.is_playing(shot));
    wait_for(5.0, "the one-shot to end with no device", || {
        !engine.is_playing(shot)
    });
    let took = started_at.elapsed();
    assert!(
        took > Duration::from_millis(200) && took < Duration::from_millis(1_500),
        "a 250 ms sound took {took:?} with no device"
    );
    assert!(engine.is_playing(looped));
    let rendered_while_closed = engine.status().rendered_frames;
    assert!(rendered_while_closed > 0);

    // Plug a different device in: another rate.
    let frames_before = dev.captured_frames();
    dev.set_rate(48_000);
    dev.set_available(true);
    wait_for(10.0, "the device to be opened again", || {
        engine.status().device_opens == 2
    });
    let status = engine.status();
    assert!(matches!(
        status.device,
        DeviceState::Open {
            sample_rate: 48_000,
            ..
        }
    ));
    play_until(&dev, frames_before + 48_000 + 2_000);
    let out = dev.captured();
    let after = &out[2 * frames_before..];
    // It fades in (nothing starts with a jump), and then the loop is the same tone at the new rate.
    assert!(
        after[..2 * 4].iter().all(|s| s.abs() < 0.05),
        "starts quiet: {:?}",
        &after[..8]
    );
    let steady = &after[2 * 3_000..2 * (3_000 + 40_000)];
    let level = level_at(steady, 48_000, 440.0);
    assert!(
        (level - 0.8 * f64::from(CENTRE)).abs() < 0.01,
        "the loop continues at {level}"
    );
    engine.shutdown();
}

#[test]
fn no_device_at_all_runs_silent_and_keeps_trying() {
    let dev = NullDevice::manual(48_000);
    dev.set_available(false);
    let engine = started(&dev);
    assert!(matches!(engine.status().device, DeviceState::Closed { .. }));
    engine.add_sound(id(1), tone(44_100, 440.0, 0.5, 0.1));
    let v = engine.play(id(1), &PlayParams::sfx()).unwrap();
    wait_for(5.0, "the sound to end", || !engine.is_playing(v));
    dev.set_available(true);
    wait_for(10.0, "the device to appear", || {
        matches!(engine.status().device, DeviceState::Open { .. })
    });
    engine.shutdown();
}

/// A backend that lets a test bump the underrun counter as a starved sound card would.
struct Starving {
    counters: Arc<Mutex<Option<Arc<DeviceCounters>>>>,
    _reader: Option<ss2_audio::ring::RingReader>,
}

impl OutputBackend for Starving {
    fn open(
        &mut self,
        request: &DeviceRequest,
        reader: ss2_audio::ring::RingReader,
    ) -> Result<OpenedDevice, DeviceError> {
        *self.counters.lock().unwrap() = Some(Arc::clone(&request.counters));
        self._reader = Some(reader);
        Ok(OpenedDevice {
            name: "starving".to_owned(),
            sample_rate: 48_000,
            channels: 2,
            buffer_frames: None,
        })
    }
    fn poll(&mut self) -> DeviceHealth {
        DeviceHealth::Running
    }
    fn close(&mut self) {
        self._reader = None;
    }
    fn drains_by_itself(&self) -> bool {
        false
    }
}

#[test]
fn underruns_lengthen_the_mix_ahead_a_step_at_a_time_up_to_a_cap() {
    let counters = Arc::new(Mutex::new(None));
    let for_backend = Arc::clone(&counters);
    let cfg = EngineConfig {
        max_latency_ms: 60.0,
        ..EngineConfig::default()
    };
    let engine = AudioEngine::start(cfg, move || {
        Box::new(Starving {
            counters: for_backend,
            _reader: None,
        })
    })
    .unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    let bump = || {
        let c = counters.lock().unwrap().clone().unwrap();
        c.underruns.fetch_add(1, Ordering::Relaxed);
    };
    assert_eq!(engine.status().latency_ms, 40.0);
    // Underruns while the device is still starting up (the first half second) do not count.
    bump();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(engine.status().latency_ms, 40.0);
    std::thread::sleep(Duration::from_millis(500));
    bump();
    wait_for(2.0, "10 ms more", || engine.status().latency_ms == 50.0);
    // Several in a burst are one step.
    bump();
    bump();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(engine.status().latency_ms, 50.0);
    std::thread::sleep(Duration::from_millis(500));
    bump();
    wait_for(2.0, "the cap", || engine.status().latency_ms == 60.0);
    std::thread::sleep(Duration::from_millis(600));
    bump();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(engine.status().latency_ms, 60.0, "capped");
    assert!(engine.status().underruns >= 5);
    engine.shutdown();
}

/// T06-091: a level load (the sound is held) and the second after it is over starve the mixer thread on a phone: that must not leave
/// the mix-ahead at its cap for the rest of the session.
#[test]
fn underruns_while_the_sound_is_held_and_just_after_do_not_lengthen_the_mix_ahead() {
    let counters = Arc::new(Mutex::new(None));
    let for_backend = Arc::clone(&counters);
    let engine = AudioEngine::start(EngineConfig::default(), move || {
        Box::new(Starving {
            counters: for_backend,
            _reader: None,
        })
    })
    .unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    let bump = || {
        let c = counters.lock().unwrap().clone().unwrap();
        c.underruns.fetch_add(1, Ordering::Relaxed);
    };
    std::thread::sleep(Duration::from_millis(700));
    engine.set_suspended(true);
    std::thread::sleep(Duration::from_millis(100));
    for _ in 0..4 {
        bump();
        std::thread::sleep(Duration::from_millis(600));
    }
    assert_eq!(engine.status().latency_ms, 40.0, "held: not counted");
    engine.set_suspended(false);
    std::thread::sleep(Duration::from_millis(100));
    bump();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(engine.status().latency_ms, 40.0, "just back: not counted");
    // A second after the sound is back, the machine's load counts again.
    std::thread::sleep(Duration::from_millis(1_100));
    bump();
    wait_for(2.0, "10 ms more", || engine.status().latency_ms == 50.0);
    assert!(engine.status().underruns >= 6);
    engine.shutdown();
}

/// A device that opens with the buffer it is asked for and remembers each opening; a test counts its late calls.
#[derive(Clone, Default)]
struct Buffered {
    opened: Arc<Mutex<Vec<DeviceRequest>>>,
    /// The biggest buffer it gives, if it has one.
    most: Option<u32>,
}

impl Buffered {
    fn sizes(&self) -> Vec<u32> {
        let opened = self.opened.lock().unwrap();
        opened.iter().map(|o| o.buffer_frames).collect()
    }

    fn call_late(&self, times: u64) {
        let opened = self.opened.lock().unwrap();
        let counters = &opened.last().unwrap().counters;
        counters.late.fetch_add(times, Ordering::Relaxed);
    }
}

impl OutputBackend for Buffered {
    fn open(
        &mut self,
        request: &DeviceRequest,
        _reader: ss2_audio::ring::RingReader,
    ) -> Result<OpenedDevice, DeviceError> {
        self.opened.lock().unwrap().push(request.clone());
        Ok(OpenedDevice {
            name: "buffered".to_owned(),
            sample_rate: 48_000,
            channels: 2,
            buffer_frames: Some(request.buffer_frames.min(self.most.unwrap_or(u32::MAX))),
        })
    }
    fn poll(&mut self) -> DeviceHealth {
        DeviceHealth::Running
    }
    fn close(&mut self) {}
    fn drains_by_itself(&self) -> bool {
        false
    }
}

#[test]
fn a_device_called_too_late_is_opened_again_with_twice_the_buffer_up_to_a_cap() {
    let dev = Buffered::default();
    let for_engine = dev.clone();
    let cfg = EngineConfig {
        device_buffer_frames: 512,
        max_device_buffer_frames: 2048,
        ..EngineConfig::default()
    };
    let engine = AudioEngine::start(cfg, move || Box::new(for_engine)).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    assert_eq!(engine.status().latency_ms, 40.0);
    std::thread::sleep(Duration::from_millis(600));
    // One hiccup is no reason to interrupt the sound.
    dev.call_late(1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dev.sizes(), [512]);
    dev.call_late(5);
    wait_for(2.0, "a bigger buffer", || dev.sizes() == [512, 1024]);
    std::thread::sleep(Duration::from_millis(600));
    dev.call_late(5);
    wait_for(2.0, "the biggest", || dev.sizes() == [512, 1024, 2048]);
    std::thread::sleep(Duration::from_millis(600));
    dev.call_late(5);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dev.sizes(), [512, 1024, 2048], "no further");
    let status = engine.status();
    assert_eq!((status.late, status.device_losses), (16, 0));
    engine.shutdown();
}

#[test]
fn a_device_that_gives_no_bigger_buffer_is_not_opened_over_and_over() {
    let dev = Buffered {
        most: Some(512),
        ..Buffered::default()
    };
    let for_engine = dev.clone();
    let cfg = EngineConfig {
        device_buffer_frames: 512,
        max_device_buffer_frames: 2048,
        ..EngineConfig::default()
    };
    let engine = AudioEngine::start(cfg, move || Box::new(for_engine)).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    std::thread::sleep(Duration::from_millis(600));
    dev.call_late(5);
    wait_for(2.0, "the one try", || dev.sizes() == [512, 1024]);
    std::thread::sleep(Duration::from_millis(600));
    dev.call_late(5);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dev.sizes(), [512, 1024]);
    engine.shutdown();
}

#[test]
fn the_mix_ahead_holds_all_the_device_can_take_at_once() {
    // Two buffers of 2,048 frames at 48 kHz are 85.3 ms: a device that empties both finds them mixed.
    let dev = Buffered::default();
    let for_engine = dev.clone();
    let cfg = EngineConfig {
        device_buffer_frames: 2048,
        ..EngineConfig::default()
    };
    let engine = AudioEngine::start(cfg, move || Box::new(for_engine)).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    let status = engine.status();
    assert!(
        (85.4..=100.0).contains(&status.latency_ms),
        "{} ms mixed ahead",
        status.latency_ms
    );
    assert!(status.rendered_frames >= 4096 * 44_100 / 48_000);
    engine.shutdown();
}

#[test]
fn the_ring_is_kept_at_the_target_latency_and_no_further() {
    // A device that never consumes holds the engine at its target: 40 ms of a 48 kHz device is 1,920 frames.
    let counters = Arc::new(Mutex::new(None));
    let engine = AudioEngine::start(EngineConfig::default(), move || {
        Box::new(Starving {
            counters,
            _reader: None,
        })
    })
    .unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    std::thread::sleep(Duration::from_millis(100));
    let rendered = engine.status().rendered_frames;
    // 40 ms at the mixing rate is 1,764 frames; blocks are 256, so it stops within one block of that.
    assert!(
        (1_764..=1_764 + 256 + 256).contains(&(rendered as usize)),
        "{rendered} frames mixed ahead"
    );
    engine.shutdown();
}

#[test]
fn a_realtime_headless_device_plays_in_time_and_shutdown_ends_without_a_click() {
    let dev = NullDevice::realtime(48_000);
    dev.set_capture(true);
    let engine = started(&dev);
    engine.add_sound(id(1), sine(44_100, 500.0, 0.4, 0.2));
    engine.add_sound(id(2), sine(44_100, 500.0, 0.4, 10.0));
    let shot = engine.play(id(1), &PlayParams::sfx()).unwrap();
    let held = engine.play(id(2), &PlayParams::sfx()).unwrap();
    let t0 = Instant::now();
    wait_for(5.0, "the one-shot to end", || !engine.is_playing(shot));
    // 0.2 s of sound plus up to 40 ms of mix-ahead before it is "finished" in the mixer: ends on time, not early or late.
    let took = t0.elapsed();
    assert!(
        took > Duration::from_millis(120) && took < Duration::from_millis(800),
        "{took:?}"
    );
    assert!(engine.is_playing(held));
    let shutdown_at = Instant::now();
    engine.shutdown();
    assert!(shutdown_at.elapsed() < Duration::from_secs(2));
    // The recording is steady up to its last frame and ends in silence: shutdown faded it.
    let out = dev.captured();
    let frames = out.len() / 2;
    assert!(frames > 48_000 / 10, "{frames} frames recorded");
    let worst = out
        .as_chunks::<2>()
        .0
        .iter()
        .zip(out.as_chunks::<2>().0.iter().skip(1))
        .map(|(a, b)| (b[0] - a[0]).abs())
        .fold(0.0f32, f32::max);
    // 500 Hz at 0.8 * 0.707 * 2: steps up to about 0.05; the first frame of a voice and the end are the places a click would be.
    assert!(worst < 0.07, "largest step in the recording {worst}");
    assert!(
        out[out.len() - 2..].iter().all(|s| s.abs() < 0.01),
        "ends in silence: {:?}",
        &out[out.len() - 2..]
    );
}

#[test]
fn the_handle_checks_what_it_is_given_and_mirrors_the_buses() {
    let dev = NullDevice::manual(48_000);
    let engine = started(&dev);
    assert!(
        engine.play(id(9), &PlayParams::sfx()).is_err(),
        "a sound that was never added"
    );
    engine.add_sound(id(1), tone(44_100, 440.0, 0.5, 0.1));
    assert!(
        engine
            .play(id(1), &PlayParams::sfx().with_volume(f32::NAN))
            .is_err()
    );
    let a = engine.play(id(1), &PlayParams::sfx()).unwrap();
    let b = engine.play(id(1), &PlayParams::sfx()).unwrap();
    assert!(b.0 > a.0 && a.0 >= 1, "ids grow");
    assert_eq!(engine.bus_volume(Bus::Music), 1.0);
    engine.set_bus_volume(Bus::Music, 0.25);
    engine.set_bus_volume(Bus::Sfx, 7.0);
    engine.set_bus_volume(Bus::Ui, f32::NAN);
    assert_eq!(engine.bus_volume(Bus::Music), 0.25);
    assert_eq!(engine.bus_volume(Bus::Sfx), 1.0);
    assert_eq!(engine.bus_volume(Bus::Ui), 1.0);
    // A stale or made-up voice id is harmless.
    engine.stop(VoiceId(9_999), 0.0);
    assert!(!engine.is_playing(VoiceId(9_999)));
    // The bus volume reaches the mix: music at 0.25 comes out at a quarter.
    dev.set_capture(true);
    engine.add_sound(
        id(2),
        SampleBuffer::new(44_100, 1, vec![0.8; 44_100]).unwrap(),
    );
    engine
        .play(id(2), &PlayParams::sfx().on_bus(Bus::Music).looped())
        .unwrap();
    play_until(&dev, 12_000);
    let out = dev.captured();
    let last = &out[out.len() - 4..];
    // Quiet sfx voices (id 1, 0.1 s) are over by now.
    // (the music bus is not panned: no centre loss)
    let want = 0.8 * 0.25;
    assert!((last[0] - want).abs() < 1e-3, "{last:?} against {want}");
    engine.shutdown();
}

#[test]
fn the_configuration_is_checked_and_the_original_voice_limit_is_clamped() {
    let dev = NullDevice::manual(48_000);
    for bad in [
        EngineConfig {
            block_frames: 0,
            ..EngineConfig::default()
        },
        EngineConfig {
            latency_ms: f32::NAN,
            ..EngineConfig::default()
        },
        EngineConfig {
            max_latency_ms: 10.0,
            ..EngineConfig::default()
        },
    ] {
        assert!(AudioEngine::start_null(bad, &dev).is_err(), "{bad:?}");
    }
    let d = EngineConfig::default();
    assert_eq!((d.mixer.sample_rate, d.mixer.max_voices), (44_100, 25));
    assert_eq!(d.with_original_voice_limit(3).mixer.max_voices, 10);
    assert_eq!(d.with_original_voice_limit(30).mixer.max_voices, 30);
    assert_eq!(d.with_original_voice_limit(500).mixer.max_voices, 50);
}

/// A backend whose device takes its time to open, as a real sound card can.
struct Slow;

impl OutputBackend for Slow {
    fn open(
        &mut self,
        _request: &DeviceRequest,
        _reader: ss2_audio::ring::RingReader,
    ) -> Result<OpenedDevice, DeviceError> {
        std::thread::sleep(Duration::from_millis(400));
        Ok(OpenedDevice {
            name: "slow".to_owned(),
            sample_rate: 44_100,
            channels: 2,
            buffer_frames: None,
        })
    }
    fn poll(&mut self) -> DeviceHealth {
        DeviceHealth::Running
    }
    fn close(&mut self) {}
}

#[test]
fn start_up_does_not_wait_for_a_slow_device_and_commands_queue_until_it_is_open() {
    let t0 = Instant::now();
    let engine = AudioEngine::start(EngineConfig::default(), || Box::new(Slow)).unwrap();
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "start took {:?}",
        t0.elapsed()
    );
    // Asking for sound before the device is there is fine.
    engine.add_sound(id(1), tone(44_100, 440.0, 0.5, 1.0));
    let voice = engine.play(id(1), &PlayParams::sfx()).unwrap();
    assert!(engine.is_playing(voice));
    assert!(matches!(engine.status().device, DeviceState::Closed { .. }));
    assert!(engine.wait_ready(Duration::from_secs(5)));
    assert!(matches!(engine.status().device, DeviceState::Open { .. }));
    assert_eq!(engine.status().device_opens, 1);
    // The voice was asked for before the device opened: the first status refresh after the open must not mistake it for one that ended.
    assert!(engine.is_playing(voice));
    engine.shutdown();
}

#[test]
fn a_chosen_device_is_opened_once_and_one_that_is_gone_falls_back_to_the_default() {
    let device = NullDevice::manual(48_000);
    device.set_devices(&["Headset", "Speakers"]);
    let engine = started(&device);
    assert_eq!(engine.output_devices(), ["Headset", "Speakers"]);
    let name = |engine: &AudioEngine| match engine.status().device {
        DeviceState::Open { name, .. } => name,
        DeviceState::Closed { reason } => reason,
    };
    engine.set_output_device(Some("Headset".to_owned()));
    wait_for(5.0, "the headset", || name(&engine) == "Headset");
    assert_eq!(device.opens(), 2);
    assert_eq!(engine.status().device_losses, 0, "a choice is not a loss");
    // The same choice again opens nothing.
    engine.set_output_device(Some("Headset".to_owned()));
    engine.set_output_device(Some("Unplugged".to_owned()));
    wait_for(5.0, "the default", || name(&engine) == "null device");
    assert_eq!(device.opens(), 3);
    engine.set_output_device(Some("Speakers".to_owned()));
    wait_for(5.0, "the speakers", || name(&engine) == "Speakers");
}

/// T06-091: a device that was chosen and was not there is gone back to when it appears, not only when the choice is made again.
#[test]
fn a_chosen_device_that_was_absent_is_opened_when_it_appears() {
    let device = NullDevice::manual(48_000);
    let engine = started(&device);
    let name = |engine: &AudioEngine| match engine.status().device {
        DeviceState::Open { name, .. } => name,
        DeviceState::Closed { reason } => reason,
    };
    engine.set_output_device(Some("Headset".to_owned()));
    wait_for(5.0, "the default again", || device.opens() == 2);
    assert_eq!(name(&engine), "null device");
    let opens = device.opens();
    // Nothing is looked for while it is not there: no opens however long it takes.
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(device.opens(), opens);
    device.set_devices(&["Headset"]);
    wait_for(15.0, "the headset", || name(&engine) == "Headset");
    assert_eq!(device.opens(), opens + 1, "one reopening, not a loop");
    assert_eq!(engine.status().device_losses, 0, "a return is not a loss");
    // On the chosen device nothing is looked for any more.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(device.opens(), opens + 1);
    engine.shutdown();
}

#[test]
fn a_streamed_voice_goes_on_from_its_place_across_a_change_of_device() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audio/vorbis_stereo.ogg");
    let bytes = std::fs::read(&path).unwrap();
    let dev = NullDevice::manual(44_100);
    let engine = started(&dev);
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, stream) = hub.open_source(Box::new(std::io::Cursor::new(bytes)), true);
    let voice = engine.play_stream(reader, &PlayParams::sfx()).unwrap();
    let consumed = || stream.status().consumed_frames;
    wait_for(10.0, "the stream to play", || {
        dev.consume(256);
        consumed() > 4_000
    });
    let before = consumed();
    dev.lose();
    dev.set_available(false);
    wait_for(10.0, "the loss", || engine.status().device_losses == 1);
    // With no device the voice keeps time by the clock.
    wait_for(10.0, "the stream to go on", || consumed() > before + 4_000);
    let without = consumed();
    dev.set_rate(48_000);
    dev.set_available(true);
    wait_for(10.0, "the new device", || engine.status().device_opens == 2);
    wait_for(10.0, "the stream on the new device", || {
        dev.consume(256);
        consumed() > without + 4_000
    });
    assert!(engine.is_playing(voice));
}

#[test]
fn a_surround_device_gets_a_sound_from_behind_on_its_rear_speakers() {
    let dev = NullDevice::manual(48_000);
    dev.set_channels(6);
    dev.set_capture(true);
    dev.set_delay(Duration::from_millis(12));
    let engine = started(&dev);
    assert_eq!(engine.status().output_delay_ms, Some(12.0));
    let listener = Listener::default();
    engine.add_sound(id(1), tone(44_100, 440.0, 0.5, 2.0));
    let behind = PlayParams {
        spatial: Some(Spatial {
            position: listener.position - listener.forward * 3.0,
            velocity: Vec3::ZERO,
            min_distance: 5.0,
            max_distance: 10.0,
            front_blend: false,
        }),
        ..PlayParams::sfx()
    };
    engine.play(id(1), &behind).unwrap();
    wait_for(120.0, "the device to capture enough frames", || {
        dev.consume(256);
        dev.captured_frames() >= 24_000
    });
    let out = dev.captured();
    let peaks: Vec<f32> = (0..6)
        .map(|c| {
            out.as_chunks::<6>()
                .0
                .iter()
                .fold(0.0f32, |m, f| m.max(f[c].abs()))
        })
        .collect();
    // The two rear channels of the device (ALSA has them before the centre).
    let rear = if cfg!(target_os = "linux") {
        [2, 3]
    } else {
        [4, 5]
    };
    for (channel, peak) in peaks.iter().enumerate() {
        if rear.contains(&channel) {
            assert!(*peak > 0.3, "channel {channel}: {peak}");
        } else {
            assert_eq!(*peak, 0.0, "channel {channel}");
        }
    }
    engine.shutdown();
}

/// A device that panics in its health check the given number of times (a driver or a mixing bug that unwinds the mixer thread).
struct Panicking {
    inner: ss2_audio::NullBackend,
    panics: Arc<std::sync::atomic::AtomicU32>,
}

impl OutputBackend for Panicking {
    fn open(
        &mut self,
        request: &DeviceRequest,
        reader: ss2_audio::ring::RingReader,
    ) -> Result<OpenedDevice, DeviceError> {
        self.inner.open(request, reader)
    }
    fn start(&mut self) -> Result<(), DeviceError> {
        self.inner.start()
    }
    fn poll(&mut self) -> DeviceHealth {
        let left = self.panics.load(Ordering::Relaxed);
        if left > 0 {
            self.panics.store(left - 1, Ordering::Relaxed);
            panic!("the driver fell over");
        }
        self.inner.poll()
    }
    fn close(&mut self) {
        self.inner.close();
    }
    fn drains_by_itself(&self) -> bool {
        self.inner.drains_by_itself()
    }
}

fn started_panicking(
    device: &NullDevice,
    panics: &Arc<std::sync::atomic::AtomicU32>,
) -> AudioEngine {
    let backend = device.backend();
    let panics = Arc::clone(panics);
    let engine = AudioEngine::start(EngineConfig::default(), move || {
        Box::new(Panicking {
            inner: backend,
            panics,
        }) as Box<dyn OutputBackend>
    })
    .unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    engine
}

/// T07-096: a panic in the mixer thread does not end the sound. The mixer is made anew with its sounds, the music and the looped
/// sounds go on, a one-shot is lost, the device is opened again, and the status says that it happened.
#[test]
fn a_panic_in_the_mixer_thread_is_survived_with_the_music_and_the_loops_going_on() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audio/vorbis_stereo.ogg");
    let bytes = std::fs::read(&path).unwrap();
    let dev = NullDevice::manual(44_100);
    let panics = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let engine = started_panicking(&dev, &panics);
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, stream) = hub.open_source(Box::new(std::io::Cursor::new(bytes)), true);
    engine.add_sound(id(1), tone(44_100, 440.0, 0.5, 1.0));
    engine.add_sound(id(2), tone(44_100, 440.0, 0.5, 5.0));
    let music = engine.play_stream(reader, &PlayParams::sfx()).unwrap();
    let looped = engine.play(id(1), &PlayParams::sfx().looped()).unwrap();
    let shot = engine.play(id(2), &PlayParams::sfx()).unwrap();
    let consumed = || stream.status().consumed_frames;
    wait_for(10.0, "the stream to play", || {
        dev.consume(256);
        consumed() > 4_000
    });
    assert_eq!(engine.status().restarts, 0);

    panics.store(1, Ordering::Relaxed);
    wait_for(10.0, "the restart", || engine.status().restarts == 1);
    wait_for(10.0, "the device to be opened again", || {
        engine.status().device_opens == 2
    });
    let status = engine.status();
    assert!(status.gave_up.is_none(), "{status:?}");
    assert!(engine.is_playing(music) && engine.is_playing(looped));
    assert!(!engine.is_playing(shot), "a one-shot is not carried over");
    // The music moves on after the restart, and a sound added before it can still be played.
    let before = consumed();
    wait_for(10.0, "the music to go on", || {
        dev.consume(256);
        consumed() > before + 4_000
    });
    let again = engine.play(id(2), &PlayParams::sfx()).unwrap();
    wait_for(5.0, "the sound to play", || {
        dev.consume(256);
        engine.status().mixer.audible >= 3
    });
    assert!(engine.is_playing(again));
    engine.shutdown();
}

/// A mixer thread that panics again and again is not made anew for ever: after three restarts in a minute the engine says why and
/// stays silent, and nothing hangs or panics for the game.
#[test]
fn a_mixer_that_keeps_panicking_is_given_up_with_a_reason_and_the_game_goes_on() {
    let dev = NullDevice::manual(44_100);
    let panics = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let engine = started_panicking(&dev, &panics);
    engine.add_sound(id(1), tone(44_100, 440.0, 0.5, 1.0));
    panics.store(1_000, Ordering::Relaxed);
    wait_for(20.0, "the engine to give up", || {
        engine.status().gave_up.is_some()
    });
    let status = engine.status();
    assert_eq!(status.restarts, 3, "{status:?}");
    let reason = status.gave_up.unwrap();
    assert!(reason.contains("the driver fell over"), "{reason}");
    // The calls of the game are still answered; they do nothing.
    engine.set_bus_volume(Bus::Music, 0.5);
    let _ = engine.play(id(1), &PlayParams::sfx());
    engine.shutdown();
}
