//! Tests that need a real output device (roadmap T06-001): the engine opens the default device and what it sends is what the
//! operating system's mixer receives. They are `#[ignore]`d so that CI and machines without sound skip them; run them with
//! `cargo test --release -p ss2-audio --test hardware -- --ignored --nocapture --test-threads=1` (`SS2_DATA_DIR` for the second).
//!
//! "What the system receives" is measured by **WASAPI loopback**: `cpal` opens an output device as an input stream, which records the
//! system mix just before the sound card's driver (before the master volume, so it works with the speakers muted). Windows only.
//!
//! The loopback is not a transparent tap: on the machine this was written on, Windows applies a dynamics effect before the
//! tap (a sine came back 12 % louder, a loud transient was lifted and clipped at 1.0). So nothing here compares the recording with
//! the numbers the engine made; each test records **the same samples sent straight through `cpal`, without the engine**, in the
//! same session, and compares the engine's recording with that one.

#![cfg(windows)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ss2_audio::{AudioEngine, DeviceState, EngineConfig, NullDevice, SampleBuffer};
use ss2_audio_api::{PlayParams, SoundId};

struct Loopback {
    device: cpal::Device,
    rate: u32,
    channels: usize,
    config: cpal::StreamConfig,
}

impl Loopback {
    fn new() -> Self {
        let device = cpal::default_host()
            .default_output_device()
            .expect("no default output device");
        let mix = device.default_output_config().expect("no output config");
        assert_eq!(
            mix.sample_format(),
            cpal::SampleFormat::F32,
            "these tests read the loopback as f32"
        );
        Self {
            rate: mix.sample_rate(),
            channels: usize::from(mix.channels()),
            config: mix.config(),
            device,
        }
    }

    /// Record the left channel of the system mix while `play` runs, plus half a second before and after.
    fn record(&self, play: impl FnOnce()) -> Vec<f32> {
        let channels = self.channels;
        let recorded = Arc::new(Mutex::new(Vec::<f32>::with_capacity(
            self.rate as usize * 30,
        )));
        let sink = Arc::clone(&recorded);
        let stream = self
            .device
            .build_input_stream(
                self.config,
                move |data: &[f32], _| {
                    sink.lock()
                        .unwrap()
                        .extend(data.chunks_exact(channels).map(|f| f[0]));
                },
                |e| eprintln!("loopback: {e}"),
                None,
            )
            .expect("cannot open the loopback");
        stream.play().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        play();
        std::thread::sleep(Duration::from_millis(500));
        drop(stream);
        recorded.lock().unwrap().clone()
    }

    /// Send `samples` (mono, at the device rate) straight to the device, without the engine, and wait for them to play.
    fn play_directly(&self, samples: Vec<f32>) {
        let channels = self.channels;
        let seconds = samples.len() as f64 / f64::from(self.rate);
        let mut at = 0usize;
        let stream = self
            .device
            .build_output_stream(
                self.config,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_exact_mut(channels) {
                        frame.fill(samples.get(at).copied().unwrap_or(0.0));
                        at += 1;
                    }
                },
                |e| eprintln!("direct stream: {e}"),
                None,
            )
            .expect("cannot open the direct stream");
        stream.play().unwrap();
        std::thread::sleep(Duration::from_secs_f64(seconds + 0.4));
    }
}

fn level_at(samples: &[f32], rate: u32, freq: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, s) in samples.iter().enumerate() {
        let a = 2.0 * std::f64::consts::PI * freq * n as f64 / f64::from(rate);
        re += f64::from(*s) * a.cos();
        im += f64::from(*s) * a.sin();
    }
    2.0 * (re * re + im * im).sqrt() / samples.len() as f64
}

/// The part of `x` that best matches `reference` (the same length), and how well (the correlation): a coarse search over every 4th
/// start using every 8th sample, then a fine one around the best.
fn align<'a>(x: &'a [f32], reference: &[f32]) -> (&'a [f32], f64) {
    let n = reference.len();
    let corr = |at: usize, step: usize| -> f64 {
        let (mut dot, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
        for i in (0..n).step_by(step) {
            let (a, b) = (f64::from(reference[i]), f64::from(x[at + i]));
            dot += a * b;
            aa += a * a;
            bb += b * b;
        }
        dot / (aa * bb).sqrt().max(1e-12)
    };
    let (mut best, mut best_at) = (f64::MIN, 0usize);
    for at in (0..x.len() - n).step_by(4) {
        let c = corr(at, 8);
        if c > best {
            (best, best_at) = (c, at);
        }
    }
    let (mut fine, mut fine_at) = (f64::MIN, best_at);
    for at in best_at.saturating_sub(8)..(best_at + 8).min(x.len() - n) {
        let c = corr(at, 1);
        if c > fine {
            (fine, fine_at) = (c, at);
        }
    }
    (&x[fine_at..fine_at + n], fine)
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|s| f64::from(s * s)).sum::<f64>() / x.len() as f64).sqrt()
}

#[test]
#[ignore = "needs a real output device"]
fn a_tone_played_by_the_engine_arrives_at_the_system_mixer_like_the_same_tone_sent_directly() {
    let lb = Loopback::new();
    let rate = lb.rate;
    // The tone the engine makes from a mono 1 kHz source of amplitude 0.8 on the 2D centre pan: 0.8 * 0.7071.
    let amp = 0.8 * std::f64::consts::FRAC_1_SQRT_2;
    let direct: Vec<f32> = (0..rate * 2)
        .map(|n| {
            (amp * (2.0 * std::f64::consts::PI * 1_000.0 * f64::from(n) / f64::from(rate)).sin())
                as f32
        })
        .collect();
    let reference = lb.record(|| lb.play_directly(direct));
    let loud = reference.iter().position(|s| s.abs() > 0.2).unwrap();
    let reference_level = level_at(
        &reference[loud + rate as usize / 2..loud + rate as usize / 2 + rate as usize],
        rate,
        1_000.0,
    );

    // 1 kHz at 44.1 kHz (the mixing rate), a whole second of whole periods so that the loop joins seamlessly.
    let tone: Vec<f32> = (0..44_100)
        .map(|n| {
            0.8 * (2.0 * std::f64::consts::PI * 1_000.0 * f64::from(n) / 44_100.0).sin() as f32
        })
        .collect();
    let sound = SoundId::from_raw(1).unwrap();
    let mut underruns = 0;
    let mut device_name = String::new();
    let engine_rec = lb.record(|| {
        let engine = AudioEngine::start_default(EngineConfig::default()).unwrap();
        assert!(engine.wait_ready(Duration::from_secs(10)));
        let DeviceState::Open {
            name, sample_rate, ..
        } = engine.status().device
        else {
            panic!("the engine has no device: {:?}", engine.status().device);
        };
        assert_eq!(sample_rate, rate);
        device_name = name;
        engine.add_sound(sound, SampleBuffer::new(44_100, 1, tone).unwrap());
        let voice = engine.play(sound, &PlayParams::ui().looped()).unwrap();
        std::thread::sleep(Duration::from_millis(2_500));
        engine.stop(voice, 20.0);
        std::thread::sleep(Duration::from_millis(300));
        underruns = engine.status().underruns;
        engine.shutdown();
    });
    let loud = engine_rec
        .iter()
        .position(|s| s.abs() > 0.2)
        .expect("nothing reached the system mixer");
    let steady = &engine_rec[loud + rate as usize / 2..loud + rate as usize / 2 + rate as usize];
    let level = level_at(steady, rate, 1_000.0);
    let beside = level_at(steady, rate, 1_500.0);
    println!(
        "{device_name} at {rate} Hz: engine {level:.4} against direct {reference_level:.4} at 1 kHz, {beside:.5} at 1.5 kHz; underruns {underruns}"
    );
    assert!(
        (level / reference_level - 1.0).abs() < 0.02,
        "the engine's tone is at {level}, the same tone sent directly at {reference_level}"
    );
    assert!(beside < 0.01 * reference_level);
    assert_eq!(underruns, 0, "the device ran dry");
}

/// A real sound of the install (a shotgun shot) through decode, mixer, resampler and the real device, recorded at the system mixer,
/// against the samples the headless device renders for it sent straight to the same device.
#[test]
#[ignore = "needs a real output device and SS2_DATA_DIR"]
fn a_game_sound_reaches_the_system_mixer_as_the_headless_device_renders_it() {
    use ss2_vfs::{Vfs, VfsPath};
    let Some(dir) = std::env::var_os("SS2_DATA_DIR") else {
        eprintln!("SS2_DATA_DIR is not set: skipped");
        return;
    };
    let vfs = ss2_vfs::mount_install(dir).unwrap();
    let path =
        VfsPath::new("content/serioussam2/sounds/weapons/autoshotgun/autoshotgun_fire05.wav")
            .unwrap();
    let pcm = ss2_audio::decode::decode(&vfs.read(&path).unwrap()).unwrap();
    let buffer =
        SampleBuffer::new(pcm.rate, u8::try_from(pcm.channels).unwrap(), pcm.samples).unwrap();
    let sound = SoundId::from_raw(1).unwrap();
    let lb = Loopback::new();

    // What the engine makes of it, on the headless device at the real device's rate.
    let null = NullDevice::manual(lb.rate);
    null.set_capture(true);
    let engine = AudioEngine::start_null(EngineConfig::default(), &null).unwrap();
    engine.add_sound(sound, buffer.clone());
    let voice = engine.play(sound, &PlayParams::ui()).unwrap();
    while engine.is_playing(voice) {
        null.consume(1024);
        std::thread::sleep(Duration::from_millis(1));
    }
    engine.shutdown();
    let rendered: Vec<f32> = null
        .captured()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[0])
        .collect();
    let first = rendered.iter().position(|s| s.abs() > 0.05).unwrap();
    let shot = rendered[first..first + lb.rate as usize].to_vec();

    let reference = lb.record(|| lb.play_directly(rendered.clone()));
    let mut underruns = 0;
    let engine_rec = lb.record(|| {
        let engine = AudioEngine::start_default(EngineConfig::default()).unwrap();
        assert!(engine.wait_ready(Duration::from_secs(10)));
        engine.add_sound(sound, buffer);
        let voice = engine.play(sound, &PlayParams::ui()).unwrap();
        while engine.is_playing(voice) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(400));
        underruns = engine.status().underruns;
        engine.shutdown();
    });
    let (ref_shot, ref_corr) = align(&reference, &shot);
    let (eng_shot, eng_corr) = align(&engine_rec, &shot);
    let corr_between = {
        let (mut dot, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
        for (a, b) in ref_shot.iter().zip(eng_shot) {
            dot += f64::from(*a) * f64::from(*b);
            aa += f64::from(a * a);
            bb += f64::from(b * b);
        }
        dot / (aa * bb).sqrt()
    };
    println!(
        "shot of {} frames: sent directly matches the render at {ref_corr:.4}, through the engine at {eng_corr:.4}; the two recordings \
         correlate at {corr_between:.4}, rms {:.4} against {:.4}; underruns {underruns}",
        shot.len(),
        rms(eng_shot),
        rms(ref_shot)
    );
    assert!(corr_between > 0.98, "the recordings differ: {corr_between}");
    assert!((rms(eng_shot) / rms(ref_shot) - 1.0).abs() < 0.05);
    assert_eq!(underruns, 0);
}
