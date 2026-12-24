//! Stored golden audio (roadmap T06-013b): scenes whose samples cannot be computed by hand (the reverb, the band-limited resampler, a
//! moving voice with the front blend) are rendered and compared with the files in `testdata/audio/golden/`. The files hold only what this
//! crate rendered from signals made here: no game sound.
//!
//! The rendering is put through the files' own 16-bit coding before the comparison, so the machine that wrote a file differs from it by
//! nothing, and another one (CI runs this on aarch64 too) by at most the odd step of 1/32767, inside [`AudioTolerance::default`].
//!
//! After a deliberate change of the mixer: run the test first and note the difference it prints, then rewrite the files with
//! `SS2_AUDIO_REGOLDEN=1 cargo test -p ss2-audio --test golden` and say in the commit what changed the sound.

use std::path::PathBuf;

use ss2_audio::wav;
use ss2_audio::{AudioTolerance, Mixer, MixerConfig, SampleBuffer, compare, render_offline};
use ss2_audio_api::{PlayParams, SoundId, Spatial, VoiceUpdate};
use ss2_core::math::Vec3;

/// The rate the scenes are mixed at: half the engine's, to keep the files small.
const MIX: u32 = 22_050;
/// The block the scenes are rendered in.
const BLOCK: usize = 256;

fn mixer() -> Mixer {
    Mixer::new(MixerConfig {
        sample_rate: MIX,
        ..MixerConfig::default()
    })
    .unwrap()
}

fn id() -> SoundId {
    SoundId::from_raw(1).unwrap()
}

/// White noise from a fixed generator, at most `level` either way.
fn noise(frames: usize, level: f32) -> Vec<f32> {
    let mut state = 0x1234_5678_u32;
    (0..frames)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((state >> 16) as f32 / 32_768.0 - 1.0) * level
        })
        .collect()
}

/// Two sines at `rate`, one low and one near the top of what the rate holds.
fn two_tones(rate: u32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let turn = std::f32::consts::TAU * t;
            0.3 * (turn * 440.0).sin() + 0.3 * (turn * 3_100.0).sin()
        })
        .collect()
}

/// A burst of noise in an environment: the direct sound and the reverb's tail.
fn reverb() -> Vec<f32> {
    let mut m = mixer();
    m.set_environment(13);
    // Silence first, so the reverb has faded in.
    render_offline(&mut m, MIX as usize, BLOCK);
    m.add_sound(id(), SampleBuffer::new(MIX, 1, noise(1_100, 0.5)).unwrap());
    m.play(id(), &PlayParams::sfx()).unwrap();
    render_offline(&mut m, 8_800, BLOCK)
}

/// An 8 kHz sound at a pitch that lands between its samples.
fn resample() -> Vec<f32> {
    let mut m = mixer();
    m.add_sound(
        id(),
        SampleBuffer::new(8_000, 1, two_tones(8_000, 4_000)).unwrap(),
    );
    m.play(id(), &PlayParams::sfx().with_pitch(1.37)).unwrap();
    render_offline(&mut m, 8_000, BLOCK)
}

/// A voice with the front blend passing the listener, closer than and past its hot spot.
fn passing() -> Vec<f32> {
    let mut m = mixer();
    m.add_sound(id(), SampleBuffer::new(MIX, 1, noise(8_820, 0.4)).unwrap());
    let place = |x: f32| Vec3::new(x, 0.0, -1.0);
    let params = PlayParams {
        spatial: Some(Spatial {
            position: place(-8.0),
            velocity: Vec3::ZERO,
            min_distance: 2.0,
            max_distance: 12.0,
            front_blend: true,
        }),
        ..PlayParams::sfx()
    };
    let voice = m.play(id(), &params).unwrap();
    let mut out = Vec::new();
    for step in 0..32 {
        let update = VoiceUpdate {
            position: Some(place(-8.0 + step as f32 * 0.5)),
            ..VoiceUpdate::default()
        };
        m.update_voice(voice, &update).unwrap();
        out.extend(render_offline(&mut m, BLOCK, BLOCK));
    }
    out
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audio/golden")
        .join(format!("{name}.wav"))
}

/// The samples as a golden file holds them.
fn stored(samples: &[f32]) -> Vec<f32> {
    let bytes = wav::encode_pcm16(MIX, 2, samples).unwrap();
    wav::decode(&bytes).unwrap().samples
}

fn check(name: &str, rendered: &[f32]) {
    let file = path(name);
    if std::env::var_os("SS2_AUDIO_REGOLDEN").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, wav::encode_pcm16(MIX, 2, rendered).unwrap()).unwrap();
    }
    let bytes = std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let golden = wav::decode(&bytes).unwrap();
    assert_eq!((golden.rate, golden.channels), (MIX, 2), "{name}");
    let limits = AudioTolerance::default();
    let diff = compare(&stored(rendered), &golden.samples)
        .unwrap_or_else(|| panic!("{name}: {} samples", rendered.len()));
    assert!(limits.accepts(&diff), "{name}: {diff:?}");
    // The scene is loud enough for the limits to see a change of its level by half a percent.
    let quieter: Vec<f32> = rendered.iter().map(|s| s * 0.995).collect();
    let diff = compare(&stored(&quieter), &golden.samples).unwrap();
    assert!(!limits.accepts(&diff), "{name} is too quiet: {diff:?}");
}

#[test]
fn the_reverb_tail_is_the_stored_one() {
    check("reverb", &reverb());
}

#[test]
fn a_resampled_voice_is_the_stored_one() {
    check("resample", &resample());
}

#[test]
fn a_passing_voice_with_the_front_blend_is_the_stored_one() {
    check("passing", &passing());
}
