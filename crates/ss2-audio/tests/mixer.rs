//! Tests of the mixer core (roadmap T06-006, T06-013, T06-017), with analytic expectations: the samples a mixer must produce can be
//! computed by hand for constant and sine sources.

use ss2_audio::wav;
use ss2_audio::{
    AudioTolerance, Ducking, Mixer, MixerConfig, SampleBuffer, Speakers, compare, render_offline,
};
use ss2_audio_api::{Bus, Listener, PlayParams, Priority, SoundId, Spatial, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;

const RATE: u32 = 48_000;
/// Equal-power centre: cos(45 degrees) on each side.
const CENTRE: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// A 2D voice on the music bus is not panned: the track is played as it is.
const MUSIC_CENTRE: f32 = 1.0;

fn id(n: u32) -> SoundId {
    SoundId::from_raw(n).unwrap()
}

fn constant(value: f32, frames: usize) -> SampleBuffer {
    SampleBuffer::new(RATE, 1, vec![value; frames]).unwrap()
}

fn mixer_with(max_voices: usize) -> Mixer {
    Mixer::new(MixerConfig {
        max_voices,
        ..MixerConfig::default()
    })
    .unwrap()
}

fn render(m: &mut Mixer, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    m.render(&mut out);
    out
}

fn at(position: Vec3) -> PlayParams {
    PlayParams {
        spatial: Some(Spatial {
            position,
            velocity: Vec3::ZERO,
            min_distance: 2.0,
            max_distance: 10.0,
            front_blend: false,
        }),
        ..PlayParams::sfx()
    }
}

fn near(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

// ---- one voice ------------------------------------------------------------------------------

#[test]
fn a_2d_voice_is_centred_with_equal_power_and_fades_in_over_its_first_block() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 48_000));
    m.play(id(1), &PlayParams::sfx()).unwrap();
    let first = render(&mut m, 480);
    assert!(
        first[0].abs() < 0.01,
        "the first sample starts near zero (no click): {}",
        first[0]
    );
    assert!(
        near(first[2 * 479], 0.5 * CENTRE, 1e-3),
        "and has reached its gain by the end of the block: {}",
        first[2 * 479]
    );
    let second = render(&mut m, 480);
    assert!(
        second.iter().all(|s| near(*s, 0.5 * CENTRE, 1e-5)),
        "steady afterwards: {} {}",
        second[0],
        second[1]
    );
    assert!(near(second[0], second[1], 0.0), "both channels equal");
}

#[test]
fn a_sine_comes_out_as_the_sine_scaled_by_the_centre_gain() {
    let frames = 4_800;
    let sine: Vec<f32> = (0..frames)
        .map(|n| 0.8 * (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / RATE as f32).sin())
        .collect();
    let mut m = mixer_with(8);
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, sine.clone()).unwrap());
    m.play(id(1), &PlayParams::sfx()).unwrap();
    let out = render_offline(&mut m, frames, 480);
    // After the first block (the fade-in), the left channel is the source times the centre gain.
    let expected: Vec<f32> = sine[480..].iter().map(|s| s * CENTRE).collect();
    let got: Vec<f32> = out[2 * 480..].chunks(2).map(|f| f[0]).collect();
    let diff = compare(&got, &expected).unwrap();
    assert!(AudioTolerance::default().accepts(&diff), "{diff:?}");
}

#[test]
fn pitch_resamples_by_linear_interpolation() {
    let ramp: Vec<f32> = (0..4_000).map(|i| i as f32 / 4_000.0).collect();
    let mut m = mixer_with(8);
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp.clone()).unwrap());
    m.play(id(1), &PlayParams::sfx().with_pitch(2.0)).unwrap();
    render(&mut m, 100); // the fade-in block
    let out = render(&mut m, 100);
    for k in 0..100 {
        let want = ramp[2 * (100 + k)] * CENTRE;
        assert!(
            near(out[2 * k], want, 1e-4),
            "frame {k}: {} vs {want}",
            out[2 * k]
        );
    }
    // A half-speed voice interpolates between samples: frame n reads source position n / 2.
    let ramp: Vec<f32> = (0..400).map(|i| i as f32 / 400.0).collect(); // 0.0025 per frame: half a step is far above the tolerance
    let mut slow = mixer_with(8);
    slow.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp.clone()).unwrap());
    slow.play(id(1), &PlayParams::sfx().with_pitch(0.5))
        .unwrap();
    render(&mut slow, 100);
    let out = render(&mut slow, 100);
    for k in [0usize, 1, 2, 3, 50, 99] {
        let position = (100 + k) as f32 * 0.5;
        let want = (ramp[position.floor() as usize] * (1.0 - position.fract())
            + ramp[position.floor() as usize + 1] * position.fract())
            * CENTRE;
        assert!(
            near(out[2 * k], want, 1e-4),
            "frame {k}: {} vs {want}",
            out[2 * k]
        );
    }
}

#[test]
fn a_source_at_another_rate_plays_at_the_right_speed() {
    let mut m = mixer_with(8);
    // 24 kHz: each source frame lasts two output frames.
    let ramp: Vec<f32> = (0..1_000).map(|i| i as f32 / 1_000.0).collect();
    m.add_sound(id(1), SampleBuffer::new(24_000, 1, ramp.clone()).unwrap());
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 200);
    assert!(
        near(m.voice_state(v).unwrap().position as f32, 100.0, 1e-3),
        "{:?}",
        m.voice_state(v)
    );
}

#[test]
fn a_stereo_source_keeps_its_channels() {
    let mut m = mixer_with(8);
    let samples: Vec<f32> = (0..4_800).flat_map(|_| [1.0, 0.0]).collect(); // left only
    m.add_sound(id(1), SampleBuffer::new(RATE, 2, samples).unwrap());
    m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(near(out[0], CENTRE, 1e-5) && near(out[1], 0.0, 1e-6));
}

#[test]
fn a_one_shot_ends_and_frees_its_voice_and_a_loop_goes_on() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 100));
    let one = m.play(id(1), &PlayParams::sfx()).unwrap();
    let looped = m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    let out = render(&mut m, 250);
    assert!(!m.is_playing(one), "the one-shot is over");
    assert!(m.is_playing(looped), "the loop is not");
    assert!(
        out[2 * 240].abs() > 0.1,
        "the loop still sounds after the source ended: {}",
        out[2 * 240]
    );
    assert_eq!(m.voice_count(), 1);
    let again = render(&mut m, 1000);
    assert!(
        again.iter().all(|s| s.abs() > 0.1),
        "a loop never goes silent"
    );
    assert!(
        m.voice_state(looped).unwrap().position < 100.0,
        "the cursor wraps"
    );
}

#[test]
fn a_loop_wraps_by_the_overshoot_so_a_fractional_step_does_not_drift() {
    let mut m = mixer_with(8);
    let ramp: Vec<f32> = (0..97).map(|i| i as f32 / 97.0).collect();
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp).unwrap());
    let v = m
        .play(id(1), &PlayParams::sfx().looped().with_pitch(1.37))
        .unwrap();
    render(&mut m, 1_000);
    let expected = (1_000.0f64 * 1.37_f32 as f64) % 97.0;
    let got = m.voice_state(v).unwrap().position;
    assert!((got - expected).abs() < 0.01, "{got} vs {expected}");
}

#[test]
fn a_loop_shorter_than_its_step_plays_on() {
    // A sound of three frames (a damaged file, a mod) looped at the highest pitch steps four frames at a time: the
    // cursor has to wrap by more than one length (it indexed past the end of the samples).
    let mut m = mixer_with(8);
    m.add_sound(
        id(1),
        SampleBuffer::new(RATE, 1, vec![0.1, 0.2, 0.3]).unwrap(),
    );
    let v = m
        .play(id(1), &PlayParams::sfx().looped().with_pitch(4.0))
        .unwrap();
    for _ in 0..20 {
        render(&mut m, 333);
        let state = m.voice_state(v).expect("a looped voice does not end");
        assert!(state.position.is_finite(), "{}", state.position);
    }
}

#[test]
fn a_loop_whose_period_is_not_a_whole_number_of_frames_stays_in_range() {
    let mut m = mixer_with(8);
    let ramp: Vec<f32> = (0..97).map(|i| i as f32 / 97.0).collect();
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp).unwrap());
    let v = m
        .play(id(1), &PlayParams::sfx().looped().with_pitch(1.37))
        .unwrap();
    for _ in 0..50 {
        render(&mut m, 333);
        let p = m.voice_state(v).unwrap().position;
        assert!((0.0..97.0).contains(&p), "{p}");
    }
}

// ---- space ----------------------------------------------------------------------------------

#[test]
fn a_voice_is_panned_by_where_it_is_relative_to_the_listener() {
    let play_at = |position: Vec3| {
        let mut m = mixer_with(8);
        m.add_sound(id(1), constant(1.0, 48_000));
        m.play(id(1), &at(position)).unwrap();
        render(&mut m, 480);
        let out = render(&mut m, 480);
        (out[0], out[1])
    };
    let (l, r) = play_at(Vec3::new(1.5, 0.0, 0.0)); // to the right, inside the minimum distance
    assert!(near(l, 0.0, 1e-4) && near(r, 1.0, 1e-4), "right: {l} {r}");
    let (l, r) = play_at(Vec3::new(-1.5, 0.0, 0.0));
    assert!(near(l, 1.0, 1e-4) && near(r, 0.0, 1e-4), "left: {l} {r}");
    let (l, r) = play_at(Vec3::new(0.0, 0.0, -1.5)); // straight ahead
    assert!(
        near(l, CENTRE, 1e-4) && near(r, CENTRE, 1e-4),
        "ahead: {l} {r}"
    );
    let (l, r) = play_at(Vec3::new(0.0, 0.0, 1.5)); // behind: no front-back cue, centred
    assert!(
        near(l, CENTRE, 1e-4) && near(r, CENTRE, 1e-4),
        "behind: {l} {r}"
    );
    let (l, r) = play_at(Vec3::ZERO); // on the listener
    assert!(
        near(l, CENTRE, 1e-4) && near(r, CENTRE, 1e-4),
        "inside the head: {l} {r}"
    );
}

#[test]
fn the_listener_turns_the_sound_field_and_a_bad_listener_is_refused() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    m.play(id(1), &at(Vec3::new(0.0, 0.0, -1.5))).unwrap(); // ahead of the default listener
    // Turn the listener to face +X: the sound is now to its left.
    m.set_listener(&Listener {
        forward: Vec3::X,
        up: Vec3::Y,
        ..Listener::default()
    })
    .unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(out[0] > 0.99 && out[1] < 0.01, "{} {}", out[0], out[1]);
    // A listener that cannot be used is refused and the old one kept.
    assert!(
        m.set_listener(&Listener {
            forward: Vec3::Y,
            up: Vec3::Y,
            ..Listener::default()
        })
        .is_err()
    );
    assert!(
        m.set_listener(&Listener {
            position: Vec3::new(f32::NAN, 0.0, 0.0),
            ..Listener::default()
        })
        .is_err()
    );
    let out = render(&mut m, 480);
    assert!(out[0] > 0.99 && out[1] < 0.01, "unchanged");
}

#[test]
fn distance_attenuates_linearly_and_silence_beyond_the_range_virtualizes_the_voice() {
    let level_at = |distance: f32| {
        let mut m = mixer_with(8);
        m.add_sound(id(1), constant(1.0, 48_000));
        let v = m
            .play(id(1), &at(Vec3::new(0.0, 0.0, -distance)).looped())
            .unwrap();
        render(&mut m, 480);
        let out = render(&mut m, 480);
        (out[0] / CENTRE, m.voice_state(v).unwrap())
    };
    assert!(
        near(level_at(1.0).0, 1.0, 1e-4),
        "inside the minimum distance (2)"
    );
    assert!(near(level_at(2.0).0, 1.0, 1e-4));
    assert!(near(level_at(6.0).0, 0.5, 1e-4), "halfway between 2 and 10");
    assert!(near(level_at(9.0).0, 0.125, 1e-4));
    let (silent, state) = level_at(10.0);
    assert_eq!(silent, 0.0, "at the maximum distance");
    assert!(state.virtualized);
    let (far, state) = level_at(500.0);
    assert_eq!(far, 0.0);
    assert!(
        state.virtualized && state.position > 0.0,
        "it keeps advancing while silent: {state:?}"
    );
}

/// T06-003: the original's channel update gives a voice the volume `(fall-off - distance) / (fall-off - hot spot)` between the
/// two radii (1 up to the hot spot, 0 from the fall-off), as a plain factor on the voice's volume. Checked with the radii of the
/// game's own global parameters (a puppet's voice 10 and 150, a weapon 2 and 60, a door 1 and 50), not with the test's own.
#[test]
fn the_distance_curve_is_the_originals_linear_fall_off_for_the_games_own_ranges() {
    let level = |hot: f32, fall: f32, distance: f32| {
        let mut m = mixer_with(8);
        m.add_sound(id(1), constant(1.0, 48_000));
        let mut params = at(Vec3::new(0.0, 0.0, -distance)).looped();
        let spatial = params.spatial.as_mut().unwrap();
        spatial.min_distance = hot;
        spatial.max_distance = fall;
        m.play(id(1), &params).unwrap();
        render(&mut m, 480);
        render(&mut m, 480)[0] / CENTRE
    };
    // (hot spot, fall-off, distance, expected volume factor)
    let cases = [
        (10.0, 150.0, 5.0, 1.0),
        (10.0, 150.0, 10.0, 1.0),
        (10.0, 150.0, 80.0, 0.5),
        (10.0, 150.0, 115.0, 0.25),
        (10.0, 150.0, 150.0, 0.0),
        (2.0, 60.0, 31.0, 0.5),
        (2.0, 60.0, 59.0, 1.0 / 58.0),
        (1.0, 50.0, 25.5, 0.5),
        (1.0, 50.0, 49.0, 1.0 / 49.0),
        (1.0, 50.0, 80.0, 0.0),
    ];
    for (hot, fall, distance, expected) in cases {
        let got = level(hot, fall, distance);
        assert!(
            near(got, expected, 1e-4),
            "hot {hot}, fall-off {fall}, at {distance}: {got}, expected {expected}"
        );
    }
    // Never louder nearer to the voice and never quieter than the fall-off says: the curve falls without a step.
    let mut last = 1.0f32;
    for step in 0..=60 {
        let got = level(2.0, 60.0, 2.0 + step as f32);
        assert!(got <= last + 1e-4, "no rise at {step}: {last} to {got}");
        last = got;
    }
}

#[test]
fn update_voice_moves_and_changes_a_playing_voice_and_refuses_bad_values() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    let v = m.play(id(1), &at(Vec3::new(0.0, 0.0, -1.5))).unwrap();
    m.update_voice(
        v,
        &VoiceUpdate {
            position: Some(Vec3::new(1.5, 0.0, 0.0)),
            volume: Some(0.5),
            ..VoiceUpdate::default()
        },
    )
    .unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(
        near(out[1], 0.5, 1e-4) && near(out[0], 0.0, 1e-4),
        "{} {}",
        out[0],
        out[1]
    );
    assert!(
        m.update_voice(
            v,
            &VoiceUpdate {
                volume: Some(-1.0),
                ..VoiceUpdate::default()
            }
        )
        .is_err()
    );
    assert!(
        m.update_voice(
            v,
            &VoiceUpdate {
                pitch: Some(9.0),
                ..VoiceUpdate::default()
            }
        )
        .is_err()
    );
    assert!(
        m.update_voice(
            v,
            &VoiceUpdate {
                position: Some(Vec3::new(f32::NAN, 0.0, 0.0)),
                ..VoiceUpdate::default()
            }
        )
        .is_err()
    );
    let after = render(&mut m, 480);
    assert!(
        near(after[1], 0.5, 1e-4),
        "a refused update changes nothing"
    );
    // A stale voice id is harmless.
    m.update_voice(
        VoiceId(9999),
        &VoiceUpdate {
            volume: Some(0.1),
            ..VoiceUpdate::default()
        },
    )
    .unwrap();
    m.stop(VoiceId(9999), 10.0);
}

#[test]
fn a_2d_voice_ignores_a_position_update() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    m.update_voice(
        v,
        &VoiceUpdate {
            position: Some(Vec3::new(50.0, 0.0, 0.0)),
            ..VoiceUpdate::default()
        },
    )
    .unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(near(out[0], CENTRE, 1e-5) && near(out[1], CENTRE, 1e-5));
}

// ---- buses and ducking ------------------------------------------------------------------------

#[test]
fn bus_volumes_scale_their_voices_and_the_master_scales_everything() {
    let steady = |setup: &dyn Fn(&mut Mixer), bus: Bus| {
        let mut m = mixer_with(8);
        m.add_sound(id(1), constant(1.0, 48_000));
        m.play(id(1), &PlayParams::sfx().on_bus(bus)).unwrap();
        setup(&mut m);
        render(&mut m, 480);
        render(&mut m, 480)[0] / CENTRE
    };
    assert!(near(steady(&|_| {}, Bus::Sfx), 1.0, 1e-5));
    assert!(near(
        steady(&|m| m.set_bus_volume(Bus::Sfx, 0.5), Bus::Sfx),
        0.5,
        1e-5
    ));
    assert!(
        near(
            steady(&|m| m.set_bus_volume(Bus::Music, 0.5), Bus::Sfx),
            1.0,
            1e-5
        ),
        "another bus does not matter"
    );
    assert!(
        near(
            steady(
                &|m| {
                    m.set_bus_volume(Bus::Master, 0.5);
                    m.set_bus_volume(Bus::Sfx, 0.5)
                },
                Bus::Sfx
            ),
            0.25,
            1e-5
        ),
        "master times bus"
    );
    assert!(
        near(
            steady(&|m| m.set_bus_volume(Bus::Master, 0.5), Bus::Master),
            0.5,
            1e-5
        ),
        "a voice on the master bus is scaled once"
    );
    assert!(near(
        steady(&|m| m.set_bus_volume(Bus::Voice, 0.0), Bus::Voice),
        0.0,
        1e-6
    ));
    assert!(near(
        steady(&|m| m.set_bus_volume(Bus::Ui, 0.25), Bus::Ui),
        0.25,
        1e-5
    ));
}

#[test]
fn bus_volumes_are_clamped_and_nan_is_ignored() {
    let mut m = mixer_with(8);
    assert_eq!(Bus::ALL.map(|b| m.bus_volume(b)), [1.0; 5]);
    m.set_bus_volume(Bus::Sfx, 7.0);
    assert_eq!(m.bus_volume(Bus::Sfx), 1.0);
    m.set_bus_volume(Bus::Sfx, -3.0);
    assert_eq!(m.bus_volume(Bus::Sfx), 0.0);
    m.set_bus_volume(Bus::Sfx, 0.4);
    m.set_bus_volume(Bus::Sfx, f32::NAN);
    assert_eq!(m.bus_volume(Bus::Sfx), 0.4, "NaN changes nothing");
    m.set_bus_volume(Bus::Music, f32::INFINITY);
    assert_eq!(m.bus_volume(Bus::Music), 1.0);
}

#[test]
fn the_music_bus_ducks_under_a_voice_and_comes_back() {
    let mut m = Mixer::new(MixerConfig {
        ducking: Ducking {
            music_gain: 0.25,
            attack_ms: 100.0,
            release_ms: 500.0,
        },
        ..MixerConfig::default()
    })
    .unwrap();
    m.add_sound(id(1), constant(1.0, 48_000)); // music
    m.add_sound(id(2), constant(0.0, 480_000)); // a silent voice-over: audible to the mixer, adds nothing to the samples
    m.play(id(1), &PlayParams::sfx().on_bus(Bus::Music).looped())
        .unwrap();
    render(&mut m, 4_800);
    let before = render(&mut m, 480)[0] / MUSIC_CENTRE;
    assert!(near(before, 1.0, 1e-4), "{before}");
    let line = m
        .play(id(2), &PlayParams::sfx().on_bus(Bus::Voice))
        .unwrap();
    // Within several attack times (the approach is exponential) the music is at the ducked gain.
    for _ in 0..60 {
        render(&mut m, 480);
    }
    let ducked = render(&mut m, 480)[0] / MUSIC_CENTRE;
    assert!(near(ducked, 0.25, 0.01), "{ducked}");
    // It is going down smoothly, not in one step: halfway through the attack it is between.
    let mut m2 = Mixer::new(MixerConfig {
        ducking: Ducking {
            music_gain: 0.25,
            attack_ms: 100.0,
            release_ms: 500.0,
        },
        ..MixerConfig::default()
    })
    .unwrap();
    m2.add_sound(id(1), constant(1.0, 48_000));
    m2.add_sound(id(2), constant(0.0, 480_000));
    m2.play(id(1), &PlayParams::sfx().on_bus(Bus::Music).looped())
        .unwrap();
    render(&mut m2, 4_800);
    m2.play(id(2), &PlayParams::sfx().on_bus(Bus::Voice))
        .unwrap();
    for _ in 0..10 {
        render(&mut m2, 480); // 100 ms
    }
    let middle = render(&mut m2, 480)[0] / MUSIC_CENTRE;
    assert!(middle > 0.3 && middle < 0.9, "{middle}");
    // When the voice stops, the music returns.
    m.stop(line, 0.0);
    for _ in 0..300 {
        render(&mut m, 480);
    }
    let back = render(&mut m, 480)[0] / MUSIC_CENTRE;
    assert!(near(back, 1.0, 0.01), "{back}");
}

#[test]
fn ducking_lowers_only_the_music_bus() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000)); // a sound effect
    m.add_sound(id(2), constant(0.0, 480_000)); // a voice-over
    m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    m.play(id(2), &PlayParams::sfx().on_bus(Bus::Voice))
        .unwrap();
    for _ in 0..60 {
        render(&mut m, 480);
    }
    assert!(
        near(render(&mut m, 480)[0] / CENTRE, 0.9, 1e-4),
        "effects are not ducked, only lowered to the original's 0.9 by speech"
    );
}

#[test]
fn a_critical_voice_over_that_is_muted_does_not_duck_the_music() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    m.add_sound(id(2), constant(0.0, 480_000));
    m.play(id(1), &PlayParams::sfx().on_bus(Bus::Music).looped())
        .unwrap();
    // Critical voices are always mixed, even at volume 0: they must not count as speech.
    m.play(
        id(2),
        &PlayParams::sfx()
            .on_bus(Bus::Voice)
            .with_priority(Priority::CRITICAL)
            .with_volume(0.0),
    )
    .unwrap();
    for _ in 0..60 {
        render(&mut m, 480);
    }
    assert!(near(render(&mut m, 480)[0] / MUSIC_CENTRE, 1.0, 1e-3));
}

#[test]
fn a_voice_that_is_silent_does_not_duck_the_music_and_ducking_of_one_turns_off() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    m.add_sound(id(2), constant(0.0, 480_000));
    m.play(id(1), &PlayParams::sfx().on_bus(Bus::Music).looped())
        .unwrap();
    let v = m
        .play(id(2), &PlayParams::sfx().on_bus(Bus::Voice))
        .unwrap();
    m.update_voice(
        v,
        &VoiceUpdate {
            volume: Some(0.0),
            ..VoiceUpdate::default()
        },
    )
    .unwrap();
    for _ in 0..40 {
        render(&mut m, 480);
    }
    assert!(
        near(render(&mut m, 480)[0] / MUSIC_CENTRE, 1.0, 1e-3),
        "a muted voice-over does not duck"
    );
    let mut off = Mixer::new(MixerConfig {
        ducking: Ducking {
            music_gain: 1.0,
            ..Ducking::default()
        },
        ..MixerConfig::default()
    })
    .unwrap();
    off.add_sound(id(1), constant(1.0, 48_000));
    off.add_sound(id(2), constant(0.0, 480_000));
    off.play(id(1), &PlayParams::sfx().on_bus(Bus::Music).looped())
        .unwrap();
    off.play(id(2), &PlayParams::sfx().on_bus(Bus::Voice))
        .unwrap();
    for _ in 0..40 {
        render(&mut off, 480);
    }
    assert!(
        near(render(&mut off, 480)[0] / MUSIC_CENTRE, 1.0, 1e-4),
        "a music gain of 1 is no ducking"
    );
}

// ---- voice management ---------------------------------------------------------------------------

fn play_all(m: &mut Mixer, volumes: &[(f32, Priority)]) -> Vec<VoiceId> {
    volumes
        .iter()
        .map(|(volume, priority)| {
            m.play(
                id(1),
                &PlayParams::sfx()
                    .with_volume(*volume)
                    .with_priority(*priority)
                    .looped(),
            )
            .unwrap()
        })
        .collect()
}

#[test]
fn over_the_limit_the_loudest_voices_of_the_same_priority_stay_audible() {
    let mut m = mixer_with(2);
    m.add_sound(id(1), constant(0.01, 48_000));
    let v = play_all(
        &mut m,
        &[
            (0.1, Priority::NORMAL),
            (0.3, Priority::NORMAL),
            (0.2, Priority::NORMAL),
        ],
    );
    render(&mut m, 480);
    let s = m.stats();
    assert_eq!((s.audible, s.virtualized), (2, 1));
    let virtual_flags: Vec<bool> = v
        .iter()
        .map(|id| m.voice_state(*id).unwrap().virtualized)
        .collect();
    assert_eq!(
        virtual_flags,
        [true, false, false],
        "the quietest one is virtualized"
    );
}

#[test]
fn priority_beats_loudness_and_critical_voices_are_never_virtualized() {
    let mut m = mixer_with(2);
    m.add_sound(id(1), constant(0.01, 48_000));
    let v = play_all(
        &mut m,
        &[
            (1.0, Priority::LOW),
            (1.0, Priority::NORMAL),
            (0.1, Priority::HIGH),
            (0.05, Priority::CRITICAL),
            (0.05, Priority::CRITICAL),
        ],
    );
    render(&mut m, 480);
    let flags: Vec<bool> = v
        .iter()
        .map(|id| m.voice_state(*id).unwrap().virtualized)
        .collect();
    // Limit 2: HIGH and NORMAL stay (HIGH first, then the loudest of the rest); LOW goes; the two CRITICAL ones do not count against the limit.
    assert_eq!(flags, [true, false, false, false, false]);
    assert_eq!(m.stats().audible, 4, "two criticals beyond the limit");
}

#[test]
fn ties_go_to_the_older_voice() {
    let mut m = mixer_with(1);
    m.add_sound(id(1), constant(0.01, 48_000));
    let v = play_all(
        &mut m,
        &[
            (0.5, Priority::NORMAL),
            (0.5, Priority::NORMAL),
            (0.5, Priority::NORMAL),
        ],
    );
    render(&mut m, 480);
    let flags: Vec<bool> = v
        .iter()
        .map(|id| m.voice_state(*id).unwrap().virtualized)
        .collect();
    assert_eq!(flags, [false, true, true]);
}

#[test]
fn a_virtualized_voice_keeps_its_place_and_is_in_sync_when_it_returns() {
    let mut m = mixer_with(1);
    let ramp: Vec<f32> = (0..48_000).map(|i| i as f32 / 48_000.0).collect();
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp).unwrap());
    let loud = m
        .play(id(1), &PlayParams::sfx().with_volume(1.0).looped())
        .unwrap();
    let quiet = m
        .play(id(1), &PlayParams::sfx().with_volume(0.5).looped())
        .unwrap();
    render(&mut m, 4_800);
    assert!(m.voice_state(quiet).unwrap().virtualized);
    assert!(
        near(m.voice_state(quiet).unwrap().position as f32, 4_800.0, 0.01),
        "advanced while virtual: {:?}",
        m.voice_state(quiet)
    );
    m.stop(loud, 0.0);
    render(&mut m, 480); // the loud one fades out (10 ms) and is still counted until it is gone
    assert!(m.voice_state(quiet).unwrap().virtualized);
    render(&mut m, 480); // now the quiet one is mixed
    assert!(!m.voice_state(quiet).unwrap().virtualized);
    assert!(
        near(
            m.voice_state(quiet).unwrap().position as f32,
            4_800.0 + 960.0,
            0.01
        ),
        "{:?}",
        m.voice_state(quiet)
    );
}

#[test]
fn a_voice_that_ends_while_virtual_is_removed() {
    let mut m = mixer_with(1);
    m.add_sound(id(1), constant(0.5, 48_000));
    m.add_sound(id(2), constant(0.5, 100));
    m.play(id(1), &PlayParams::sfx().with_volume(1.0)).unwrap();
    let short = m.play(id(2), &PlayParams::sfx().with_volume(0.1)).unwrap();
    render(&mut m, 480);
    assert!(
        !m.is_playing(short),
        "a virtualized one-shot still ends on time"
    );
    assert_eq!(m.voice_count(), 1);
}

#[test]
fn the_number_of_voices_alive_is_limited() {
    let mut m = mixer_with(4);
    m.add_sound(id(1), constant(0.0, 10));
    for _ in 0..ss2_audio::mixer::MAX_VOICES_ALIVE {
        m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    }
    assert!(m.play(id(1), &PlayParams::sfx()).is_err());
    render(&mut m, 480);
    assert_eq!(m.stats().audible, 4, "all but four are virtualized");
    assert_eq!(
        m.stats().virtualized,
        ss2_audio::mixer::MAX_VOICES_ALIVE - 4
    );
}

// ---- stopping, suspending, errors -----------------------------------------------------------------

#[test]
fn stop_fades_the_voice_out_over_the_requested_time_and_removes_it() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    m.stop(v, 100.0); // 4800 frames
    assert!(m.voice_state(v).unwrap().stopping);
    let out = render(&mut m, 2_400);
    assert!(
        near(out[0], CENTRE, 0.01),
        "just started fading: {}",
        out[0]
    );
    assert!(
        near(out[2 * 1_200], CENTRE * 0.75, 0.01),
        "a quarter of the way: {}",
        out[2 * 1_200]
    );
    assert!(m.is_playing(v));
    let rest = render(&mut m, 2_400);
    assert!(rest[2 * 2_399].abs() < 0.01);
    assert!(!m.is_playing(v), "gone after the fade");
    assert!(render(&mut m, 480).iter().all(|s| *s == 0.0));
    m.stop(v, 100.0); // a finished voice: nothing happens
}

#[test]
fn a_stop_without_a_fade_still_takes_the_declick_time() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    m.stop(v, 0.0);
    let out = render(&mut m, 480); // 10 ms
    assert!(
        near(out[2 * 240], CENTRE * 0.5, 0.02),
        "half way through the declick it is half: {}",
        out[2 * 240]
    );
    assert!(
        out[0] > 0.5 && out[2 * 479].abs() < 0.01,
        "a ramp, not a cut: {} .. {}",
        out[0],
        out[2 * 479]
    );
    assert!(!m.is_playing(v));
    let nan = m.play(id(1), &PlayParams::sfx()).unwrap();
    m.stop(nan, f32::NAN);
    assert!(
        m.voice_state(nan).unwrap().stopping,
        "a bad fade time falls back to the declick"
    );
}

#[test]
fn suspending_fades_to_silence_holds_the_voices_and_resuming_brings_the_sound_back() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    m.set_suspended(true);
    let fade = render(&mut m, 480); // the declick time
    assert!(
        fade[0] > 0.3 && fade[2 * 479].abs() < 0.01,
        "{} .. {}",
        fade[0],
        fade[2 * 479]
    );
    let before = m.voice_state(v).unwrap().position;
    let silent = render(&mut m, 4_800);
    assert!(silent.iter().all(|s| *s == 0.0), "silent while suspended");
    assert!(
        m.is_playing(v) && m.voice_state(v).unwrap().position == before,
        "the voice waits where it is (T06-091), as a paused one does"
    );
    m.set_suspended(false);
    let resume = render(&mut m, 480);
    assert!(
        near(resume[2 * 239], CENTRE * 0.5, 0.02),
        "half way back after half the declick time: {}",
        resume[2 * 239]
    );
    assert!(
        near(render(&mut m, 480)[0], CENTRE, 1e-4),
        "back at full level"
    );
}

/// T06-091: a pause, a lost focus and a phone in the background must not eat a line of speech or a one-shot: the voices wait.
#[test]
fn a_one_shot_that_is_suspended_is_not_lost_it_ends_after_the_resume() {
    let mut m = mixer_with(8);
    // 0.2 s of a ramp, so that where it goes on can be told.
    let ramp: Vec<f32> = (0..9_600).map(|n| n as f32 / 9_600.0).collect();
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp).unwrap());
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    m.set_suspended(true);
    render(&mut m, 480);
    let held = m.voice_state(v).unwrap().position;
    // Far more than its length passes, suspended.
    for _ in 0..5 {
        assert!(render(&mut m, 4_800).iter().all(|s| *s == 0.0));
    }
    assert!(m.is_playing(v), "still there");
    assert_eq!(m.voice_state(v).unwrap().position, held, "and not moved");
    m.set_suspended(false);
    render(&mut m, 480);
    let after = m.voice_state(v).unwrap().position;
    assert!(
        (after - held - 480.0).abs() < 1.0,
        "it goes on from the same place: {held} then {after}"
    );
    render(&mut m, 9_600);
    assert!(!m.is_playing(v), "and then ends");
}

/// T06-091: the interface bus is the one that is heard, and goes on, while the rest waits.
#[test]
fn an_interface_voice_goes_on_while_the_rest_is_held() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    let level = m.play(id(1), &PlayParams::sfx()).unwrap();
    let ui = m.play(id(1), &PlayParams::ui()).unwrap();
    render(&mut m, 480);
    m.set_suspended(true);
    render(&mut m, 4_800);
    let (level_at, ui_at) = (
        m.voice_state(level).unwrap().position,
        m.voice_state(ui).unwrap().position,
    );
    render(&mut m, 4_800);
    assert_eq!(m.voice_state(level).unwrap().position, level_at);
    assert!(m.voice_state(ui).unwrap().position > ui_at + 4_000.0);
}

/// T06-091: a stop (a level that ends while the sound is held) still runs its course, so nothing is kept for ever.
#[test]
fn a_held_voice_that_is_stopped_still_ends() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    let v = m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    m.set_suspended(true);
    render(&mut m, 4_800);
    m.stop_all(100.0);
    render(&mut m, 4_800);
    assert!(!m.is_playing(v), "stopped while held");
}

/// T06-091: what starts while the sound is held and is never heard in time is dropped (a co-op game goes on behind a window
/// that has lost the focus), but a loop waits for as long as it takes.
#[test]
fn what_starts_in_a_long_suspend_is_dropped_unless_it_loops() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    m.set_suspended(true);
    render(&mut m, 4_800);
    let shot = m.play(id(1), &PlayParams::sfx()).unwrap();
    let looped = m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    for _ in 0..4 {
        render(&mut m, 4_800); // 0.1 s each
    }
    assert!(
        m.is_playing(shot) && m.is_playing(looped),
        "a short wait keeps both"
    );
    for _ in 0..40 {
        render(&mut m, 4_800);
    }
    assert!(!m.is_playing(shot), "four seconds on, the one-shot is gone");
    assert!(m.is_playing(looped), "the loop waits");
    m.set_suspended(false);
    render(&mut m, 480);
    assert!(render(&mut m, 480).iter().any(|s| *s != 0.0));
}

#[test]
fn a_menu_sound_is_heard_while_the_rest_is_suspended() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    m.set_suspended(true);
    render(&mut m, 4_800);
    m.play(id(1), &PlayParams::ui()).unwrap();
    let out = render(&mut m, 480);
    assert!(near(out[2 * 479], CENTRE, 1e-4), "{}", out[2 * 479]);
}

#[test]
fn the_fade_back_in_takes_the_declick_time_whatever_the_block_size() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 480_000));
    m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    render(&mut m, 480);
    m.set_suspended(true);
    render(&mut m, 4_800);
    m.set_suspended(false);
    // 240 frames of a 480-frame declick: half way back, in small blocks.
    let first = render(&mut m, 240);
    assert!(
        near(first[2 * 239], CENTRE * 0.5, 0.02),
        "{}",
        first[2 * 239]
    );
    let second = render(&mut m, 240);
    assert!(near(second[2 * 239], CENTRE, 0.02), "{}", second[2 * 239]);
}

#[test]
fn bad_requests_are_refused() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 100));
    assert!(
        m.play(id(2), &PlayParams::sfx()).is_err(),
        "a sound that was never added"
    );
    assert!(m.play(id(1), &PlayParams::sfx().with_volume(-1.0)).is_err());
    assert!(m.play(id(1), &PlayParams::sfx().with_pitch(0.0)).is_err());
    assert!(
        m.play(id(1), &PlayParams::sfx().with_volume(f32::NAN))
            .is_err()
    );
    assert_eq!(m.voice_count(), 0, "a refused play leaves nothing behind");
    assert!(SampleBuffer::new(0, 1, vec![0.0]).is_err());
    assert!(SampleBuffer::new(48_000, 3, vec![0.0; 3]).is_err());
    assert!(
        SampleBuffer::new(48_000, 2, vec![0.0; 3]).is_err(),
        "not whole frames"
    );
    assert_eq!(
        SampleBuffer::new(48_000, 2, vec![0.0; 8]).unwrap().frames(),
        4
    );
    for bad in [
        MixerConfig {
            sample_rate: 0,
            ..MixerConfig::default()
        },
        MixerConfig {
            max_voices: 0,
            ..MixerConfig::default()
        },
        MixerConfig {
            declick_ms: -1.0,
            ..MixerConfig::default()
        },
        MixerConfig {
            declick_ms: f32::NAN,
            ..MixerConfig::default()
        },
        MixerConfig {
            ducking: Ducking {
                music_gain: 1.5,
                ..Ducking::default()
            },
            ..MixerConfig::default()
        },
        MixerConfig {
            ducking: Ducking {
                attack_ms: -5.0,
                ..Ducking::default()
            },
            ..MixerConfig::default()
        },
    ] {
        assert!(Mixer::new(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn an_empty_or_odd_sized_output_buffer_is_handled() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 100));
    m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    let mut none: [f32; 0] = [];
    m.render(&mut none);
    let mut odd = [9.0f32; 5];
    m.render(&mut odd);
    assert_eq!(odd[4], 0.0, "the odd last sample is left silent");
}

// ---- the sum, determinism and the offline renderer -------------------------------------------------

#[test]
fn many_loud_voices_are_clamped_and_counted() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    for _ in 0..4 {
        m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    }
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(
        out.iter().all(|s| (-1.0..=1.0).contains(s)),
        "never outside the range"
    );
    assert!(out.iter().all(|s| *s == 1.0), "4 x 0.707 is clamped to 1");
    assert!(m.stats().clipped_samples >= 960, "{:?}", m.stats());
}

#[test]
fn the_sum_is_clamped_as_soon_as_it_leaves_the_range() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    for _ in 0..2 {
        m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    }
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(
        out.iter().all(|s| *s == 1.0),
        "2 x 0.707 = 1.414 is clamped: {}",
        out[0]
    );
    assert!(m.stats().clipped_samples > 0);
    // A sum inside the range is left alone and not counted.
    let mut quiet = mixer_with(8);
    quiet.add_sound(id(1), constant(1.0, 48_000));
    quiet
        .play(id(1), &PlayParams::sfx().looped().with_volume(1.0))
        .unwrap();
    render(&mut quiet, 480);
    assert_eq!(quiet.stats().clipped_samples, 0);
}

#[test]
fn the_same_calls_give_the_same_samples() {
    let scene = || {
        let mut m = mixer_with(3);
        let ramp: Vec<f32> = (0..20_000)
            .map(|i| ((i * 7919) % 2000) as f32 / 1000.0 - 1.0)
            .collect();
        m.add_sound(id(1), SampleBuffer::new(RATE, 1, ramp).unwrap());
        for i in 0..6 {
            m.play(
                id(1),
                &at(Vec3::new(i as f32 - 3.0, 0.0, -(i as f32)))
                    .with_pitch(0.7 + i as f32 * 0.2)
                    .looped()
                    .with_volume(0.3),
            )
            .unwrap();
        }
        render_offline(&mut m, 30_000, 1024)
    };
    let (a, b) = (scene(), scene());
    assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
    assert!(a.iter().any(|s| s.abs() > 0.01), "and it is not silence");
}

#[test]
fn the_offline_renderer_fills_the_requested_length_in_any_block_size_and_writes_a_wav() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.25, 48_000));
    m.play(id(1), &PlayParams::sfx().looped()).unwrap();
    for block in [1, 7, 480, 100_000] {
        let mut copy = mixer_with(8);
        copy.add_sound(id(1), constant(0.25, 48_000));
        copy.play(id(1), &PlayParams::sfx().looped()).unwrap();
        assert_eq!(
            render_offline(&mut copy, 1_001, block).len(),
            2_002,
            "block {block}"
        );
    }
    assert!(render_offline(&mut m, 0, 480).is_empty());
    let out = render_offline(&mut m, 4_800, 480);
    let bytes = wav::encode_pcm16(RATE, 2, &out).unwrap();
    let decoded = wav::decode(&bytes).unwrap();
    assert_eq!(
        (decoded.rate, decoded.channels, decoded.samples.len()),
        (RATE, 2, 9_600)
    );
    assert!(
        AudioTolerance {
            max_abs: 1.0 / 32767.0 + 1e-6,
            rms: 1e-4
        }
        .accepts(&compare(&out, &decoded.samples).unwrap())
    );
    let float = wav::decode(&wav::encode_f32(RATE, 2, &out).unwrap()).unwrap();
    assert_eq!(compare(&out, &float.samples).unwrap().max_abs, 0.0);
}

#[test]
fn a_golden_scene_matches_what_the_arithmetic_predicts() {
    // Two sines in two places for one second: the mix is the sum of each scaled by its own gains. This is the golden-audio test of the
    // renderer without a stored file: the expectation is computed independently from the source samples.
    let sine = |freq: f32, n: usize| {
        0.4 * (2.0 * std::f32::consts::PI * freq * n as f32 / RATE as f32).sin()
    };
    let a: Vec<f32> = (0..RATE as usize).map(|n| sine(440.0, n)).collect();
    let b: Vec<f32> = (0..RATE as usize).map(|n| sine(660.0, n)).collect();
    let mut m = mixer_with(8);
    m.add_sound(id(1), SampleBuffer::new(RATE, 1, a.clone()).unwrap());
    m.add_sound(id(2), SampleBuffer::new(RATE, 1, b.clone()).unwrap());
    m.play(id(1), &at(Vec3::new(1.5, 0.0, 0.0))).unwrap(); // hard right, full level
    m.play(id(2), &PlayParams::sfx().with_volume(0.5)).unwrap(); // centred at half level
    let out = render_offline(&mut m, 24_000, 512);
    let skip = 512; // the fade-in block
    let mut expected = Vec::new();
    for n in skip..24_000 {
        expected.push(b[n] * 0.5 * CENTRE); // left: only the centred voice
        expected.push(a[n] + b[n] * 0.5 * CENTRE); // right: the right-hand voice and the centred one
    }
    let diff = compare(&out[2 * skip..], &expected).unwrap();
    assert!(AudioTolerance::default().accepts(&diff), "{diff:?}");
}

#[test]
fn a_voice_can_be_started_under_an_id_the_caller_chose() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 4_800));
    let chosen = m.play_as(VoiceId(40), id(1), &PlayParams::sfx()).unwrap();
    assert_eq!(chosen, VoiceId(40));
    assert!(m.is_playing(VoiceId(40)));
    // Ids from `play` stay above it, so the two ways of starting a voice never collide.
    let next = m.play(id(1), &PlayParams::sfx()).unwrap();
    assert!(next.0 > 40, "{next:?}");
    // An id in use, and the id 0 that no voice has, are refused.
    assert!(m.play_as(VoiceId(40), id(1), &PlayParams::sfx()).is_err());
    assert!(m.play_as(VoiceId(0), id(1), &PlayParams::sfx()).is_err());
    // The same checks as `play`.
    assert!(m.play_as(VoiceId(50), id(9), &PlayParams::sfx()).is_err());
    assert!(
        m.play_as(VoiceId(51), id(1), &PlayParams::sfx().with_volume(f32::NAN))
            .is_err()
    );
    assert_eq!(m.voice_count(), 2);
}

// ---- environment reverb (T09-426) -----------------------------------------------------------

#[test]
fn an_environment_leaves_a_tail_after_a_sound_and_none_leaves_none() {
    let beep = || constant(0.5, 480);
    let tail_after_the_beep = |preset: u8| {
        let mut m = mixer_with(8);
        m.add_sound(id(1), beep());
        m.set_environment(preset);
        m.play(id(1), &PlayParams::sfx()).unwrap();
        // Let the beep and the send level come up, then listen to what follows it.
        let _ = render(&mut m, 4800);
        let after = render(&mut m, 4800);
        after.iter().map(|s| s * s).sum::<f32>()
    };
    assert_eq!(tail_after_the_beep(0), 0.0, "no environment, no tail");
    assert_eq!(tail_after_the_beep(200), 0.0, "an undefined value is none");
    assert!(tail_after_the_beep(13) > 0.0, "a hangar rings on");
}

#[test]
fn the_music_and_the_interface_are_not_reverberated() {
    for bus in [Bus::Music, Bus::Ui] {
        let mut m = mixer_with(8);
        m.add_sound(id(1), constant(0.5, 480));
        m.set_environment(13);
        m.play(
            id(1),
            &PlayParams {
                bus,
                ..PlayParams::sfx()
            },
        )
        .unwrap();
        let _ = render(&mut m, 4800);
        let after = render(&mut m, 4800);
        assert!(after.iter().all(|s| *s == 0.0), "{bus:?}");
    }
}

#[test]
fn the_tail_dies_away_after_the_listener_leaves_the_environment() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 4800));
    m.set_environment(6);
    m.play(id(1), &PlayParams::sfx()).unwrap();
    let _ = render(&mut m, 9600);
    m.set_environment(0);
    // Half a second to fade the send out, then the tail of what was sent.
    let _ = render(&mut m, 48_000);
    let _ = render(&mut m, 48_000 * 11);
    let quiet = render(&mut m, 4800);
    assert!(quiet.iter().all(|s| *s == 0.0));
}

#[test]
fn a_suspend_silences_the_tail_as_well() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 48_000));
    m.set_environment(13);
    m.play(id(1), &PlayParams::sfx()).unwrap();
    let _ = render(&mut m, 24_000);
    m.set_suspended(true);
    let _ = render(&mut m, 4800);
    let after = render(&mut m, 4800);
    assert!(after.iter().all(|s| *s == 0.0));
}

// ---- the original's voice policy (T06-022) ----------------------------------------------------------

fn one_shots(m: &mut Mixer, sound: u32, n: usize, volume: f32, priority: Priority) -> Vec<VoiceId> {
    (0..n)
        .map(|_| {
            m.play(
                id(sound),
                &PlayParams::sfx()
                    .with_volume(volume)
                    .with_priority(priority),
            )
            .unwrap()
        })
        .collect()
}

#[test]
fn past_the_limit_one_shots_are_stopped_not_virtualized_and_do_not_return() {
    let mut m = mixer_with(2);
    for n in 1..=3 {
        m.add_sound(id(n), constant(0.01, 48_000));
    }
    let loud = m.play(id(1), &PlayParams::sfx().with_volume(0.9)).unwrap();
    let mid = m.play(id(2), &PlayParams::sfx().with_volume(0.5)).unwrap();
    let quiet = m.play(id(3), &PlayParams::sfx().with_volume(0.2)).unwrap();
    render(&mut m, 100);
    assert!(
        m.voice_state(quiet).unwrap().stopping,
        "the quietest is stopped"
    );
    render(&mut m, 480);
    assert!(!m.is_playing(quiet), "and gone after its short fade");
    m.stop(loud, 0.0);
    render(&mut m, 960);
    assert!(!m.is_playing(loud));
    render(&mut m, 480);
    assert!(m.is_playing(mid));
    assert!(
        !m.is_playing(quiet),
        "it does not come back when there is room"
    );
}

#[test]
fn a_looped_voice_past_the_limit_is_still_virtualized() {
    let mut m = mixer_with(1);
    m.add_sound(id(1), constant(0.01, 48_000));
    m.play(id(1), &PlayParams::sfx().with_volume(1.0)).unwrap();
    let looped = m
        .play(id(1), &PlayParams::sfx().with_volume(0.2).looped())
        .unwrap();
    render(&mut m, 480);
    let state = m.voice_state(looped).unwrap();
    assert!(state.virtualized && !state.stopping);
}

#[test]
fn a_cut_voice_fades_out_instead_of_clicking() {
    let mut m = mixer_with(1);
    m.add_sound(id(1), constant(1.0, 48_000));
    let old = m.play(id(1), &PlayParams::sfx().with_volume(0.5)).unwrap();
    render(&mut m, 480);
    m.play(id(1), &PlayParams::sfx().with_volume(0.9)).unwrap();
    let out = render(&mut m, 100);
    assert!(m.voice_state(old).unwrap().stopping);
    // 0.5 held while fading to 0 over 10 ms, plus the new voice: no sample jumps by the old voice's whole level.
    let step = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(step < 0.05, "largest step {step}");
}

#[test]
fn a_voice_below_the_audibility_threshold_is_stopped() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 48_000));
    let faint = m
        .play(id(1), &PlayParams::sfx().with_volume(0.0005))
        .unwrap();
    let fine = m.play(id(1), &PlayParams::sfx().with_volume(0.01)).unwrap();
    render(&mut m, 480);
    render(&mut m, 480);
    assert!(!m.is_playing(faint));
    assert!(m.is_playing(fine));
}

#[test]
fn the_same_sound_is_capped_by_the_sum_of_its_loudness() {
    let mut m = mixer_with(25);
    m.add_sound(id(1), constant(0.01, 48_000));
    m.add_sound(id(2), constant(0.01, 48_000));
    let same = one_shots(&mut m, 1, 8, 1.0, Priority::NORMAL);
    let other = one_shots(&mut m, 2, 1, 1.0, Priority::NORMAL);
    render(&mut m, 480);
    render(&mut m, 480);
    let alive = same.iter().filter(|v| m.is_playing(**v)).count();
    assert_eq!(
        alive, 5,
        "five at full volume (the default sum), the oldest kept"
    );
    assert!(same[..5].iter().all(|v| m.is_playing(*v)));
    assert!(m.is_playing(other[0]), "another sound is not counted");

    // Quieter copies add up more slowly: ten at 0.5 make five.
    let mut m = mixer_with(25);
    m.add_sound(id(1), constant(0.01, 48_000));
    let quiet = one_shots(&mut m, 1, 12, 0.5, Priority::NORMAL);
    render(&mut m, 480);
    render(&mut m, 480);
    assert_eq!(quiet.iter().filter(|v| m.is_playing(**v)).count(), 10);
}

#[test]
fn higher_priority_copies_of_a_sound_are_kept_when_it_is_capped() {
    let mut m = mixer_with(25);
    m.add_sound(id(1), constant(0.01, 48_000));
    let low = one_shots(&mut m, 1, 6, 1.0, Priority::LOW);
    let high = one_shots(&mut m, 1, 5, 1.0, Priority::HIGH);
    render(&mut m, 480);
    render(&mut m, 480);
    assert!(high.iter().all(|v| m.is_playing(*v)));
    assert!(low.iter().all(|v| !m.is_playing(*v)));
}

#[test]
fn critical_voices_are_not_capped_or_stopped() {
    let mut m = mixer_with(10);
    m.add_sound(id(1), constant(0.01, 48_000));
    let crit = one_shots(&mut m, 1, 8, 1.0, Priority::CRITICAL);
    render(&mut m, 480);
    render(&mut m, 480);
    assert!(crit.iter().all(|v| m.is_playing(*v)));
}

#[test]
fn speech_lowers_the_effects_but_not_itself() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 480_000));
    m.add_sound(id(2), constant(0.5, 480_000));
    m.play(id(1), &PlayParams::sfx()).unwrap();
    render(&mut m, 480);
    let before = render(&mut m, 480)[0];
    assert!(near(before, 0.5 * CENTRE, 1e-4));
    m.play(
        id(2),
        &PlayParams::sfx()
            .on_bus(Bus::Voice)
            .with_priority(Priority::CRITICAL),
    )
    .unwrap();
    render(&mut m, 480);
    let during = render(&mut m, 480)[0];
    // The effect at 0.9 and the speech at 1: 0.5 * 0.9 + 0.5.
    assert!(near(during, (0.45 + 0.5) * CENTRE, 1e-3), "{during}");
}

#[test]
fn the_voice_setting_changes_how_far_speech_lowers_the_effects() {
    for (attenuation, expected) in [(0.6, 0.6), (0.9, 0.9), (5.0, 1.0), (f32::NAN, 0.9)] {
        let mut m = mixer_with(8);
        m.set_voice_attenuation(attenuation);
        m.add_sound(id(1), constant(0.5, 480_000));
        m.add_sound(id(2), constant(0.5, 480_000));
        m.play(id(1), &PlayParams::sfx()).unwrap();
        m.play(
            id(2),
            &PlayParams::sfx()
                .on_bus(Bus::Voice)
                .with_priority(Priority::CRITICAL),
        )
        .unwrap();
        render(&mut m, 480);
        let out = render(&mut m, 480)[0];
        assert!(
            near(out, (0.5 * expected + 0.5) * CENTRE, 1e-3),
            "{attenuation}: {out}"
        );
    }
}

#[test]
fn a_quiet_voice_does_not_lower_the_effects() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.5, 480_000));
    m.play(id(1), &PlayParams::sfx()).unwrap();
    m.play(
        id(1),
        &PlayParams::sfx().on_bus(Bus::Voice).with_volume(0.05),
    )
    .unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480)[0];
    assert!(near(out, (0.5 + 0.025) * CENTRE, 1e-3), "{out}");
}

#[test]
fn the_policy_settings_are_validated() {
    for bad in [
        MixerConfig {
            max_same_sound: 1.0,
            ..MixerConfig::default()
        },
        MixerConfig {
            voice_attenuation: 0.05,
            ..MixerConfig::default()
        },
        MixerConfig {
            voice_attenuation: 1.5,
            ..MixerConfig::default()
        },
    ] {
        assert!(Mixer::new(bad).is_err());
    }
    let d = MixerConfig::default();
    assert_eq!((d.max_same_sound, d.voice_attenuation), (5.0, 0.9));
}

// ---- the front blend of a voice near its hot spot (T06-049) ----------------------------------

const FRONT: Vec3 = Vec3::new(0.0, 0.0, -1.0);
const RIGHT: Vec3 = Vec3::X;

#[test]
fn the_blend_is_none_in_the_hot_spot_and_full_a_third_of_the_way_out() {
    use ss2_audio::mixer::front_blend_amount as amount;
    assert_eq!(amount(1.0, 2.0, 11.0), 0.0);
    assert_eq!(amount(2.0, 2.0, 11.0), 0.0);
    assert!(near(amount(3.5, 2.0, 11.0), 0.5, 1e-6));
    assert_eq!(amount(5.0, 2.0, 11.0), 1.0);
    assert_eq!(amount(500.0, 2.0, 11.0), 1.0);
    assert_eq!(amount(3.0, 5.0, 5.0), 1.0, "no span: no blend");
}

#[test]
fn a_blended_pan_is_front_at_the_hot_spot_and_the_plain_direction_at_the_end() {
    use ss2_audio::mixer::blended_pan;
    let dir = Vec3::new(1.0, 0.0, -1.0).normalize();
    assert!(near(blended_pan(dir, FRONT, RIGHT, 0.0), 0.0, 1e-6));
    assert!(near(
        blended_pan(dir, FRONT, RIGHT, 1.0),
        dir.dot(RIGHT),
        1e-5
    ));
    // Straight to the side: halfway round it is at sin 45 degrees.
    assert!(near(
        blended_pan(Vec3::X, FRONT, RIGHT, 0.5),
        0.5_f32.sqrt(),
        1e-5
    ));
    // Ahead and behind stay centred whatever the blend.
    for t in [0.0, 0.5, 1.0] {
        assert!(near(blended_pan(FRONT, FRONT, RIGHT, t), 0.0, 1e-6));
        assert!(near(blended_pan(-FRONT, FRONT, RIGHT, t), 0.0, 1e-3));
    }
}

#[test]
fn a_blended_pan_moves_smoothly_and_one_way_as_the_voice_goes_out() {
    use ss2_audio::mixer::{blended_pan, front_blend_amount};
    let dir = Vec3::new(1.0, 0.0, -0.3).normalize();
    let (hot, fall) = (2.0_f32, 30.0_f32);
    let mut last = blended_pan(dir, FRONT, RIGHT, front_blend_amount(hot, hot, fall));
    for step in 1..=2000 {
        let distance = hot + (fall - hot) * step as f32 / 2000.0;
        let pan = blended_pan(dir, FRONT, RIGHT, front_blend_amount(distance, hot, fall));
        assert!(pan >= last - 1e-6, "never turns back: {pan} after {last}");
        assert!(pan - last < 0.02, "no pop at {distance}: {last} to {pan}");
        last = pan;
    }
    assert!(near(last, dir.dot(RIGHT), 1e-5));
}

#[test]
fn a_voice_with_the_blend_on_is_centred_in_the_hot_spot_and_one_without_is_not() {
    let play = |blend: bool| {
        let mut p = at(Vec3::new(1.5, 0.0, 0.0));
        if let Some(s) = p.spatial.as_mut() {
            s.front_blend = blend;
        }
        let mut m = mixer_with(8);
        m.add_sound(id(1), constant(1.0, 48_000));
        m.play(id(1), &p).unwrap();
        render(&mut m, 480);
        let out = render(&mut m, 480);
        (out[0], out[1])
    };
    let (l, r) = play(true);
    assert!(near(l, CENTRE, 1e-4) && near(r, CENTRE, 1e-4), "{l} {r}");
    let (l, r) = play(false);
    assert!(near(l, 0.0, 1e-4) && near(r, 1.0, 1e-4), "{l} {r}");
}

/// T06-066: flag 4 of a sound chosen before it was placed counts once it is placed.
#[test]
fn a_sounds_own_blend_flag_counts_once_it_is_placed() {
    let mut params = PlayParams::sfx();
    params.front_blend = true;
    params.spatial = at(Vec3::new(1.5, 0.0, 0.0)).spatial;
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(1.0, 48_000));
    m.play(id(1), &params).unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(near(out[0], CENTRE, 1e-4) && near(out[1], CENTRE, 1e-4));
}

/// The rate the engine mixes at.
const MIX: u32 = 44_100;

fn mixer_at_the_engine_rate() -> Mixer {
    Mixer::new(MixerConfig {
        sample_rate: MIX,
        ..MixerConfig::default()
    })
    .unwrap()
}

/// `frames` frames of a mono sine of `freq` Hz at `rate`.
fn sine_at(rate: u32, freq: f64, frames: usize) -> SampleBuffer {
    let samples = (0..frames)
        .map(|n| (0.5 * (std::f64::consts::TAU * freq * n as f64 / f64::from(rate)).sin()) as f32)
        .collect();
    SampleBuffer::new(rate, 1, samples).unwrap()
}

/// The left channel of one voice of `buffer`, undoing the centre gain.
fn left_of(buffer: SampleBuffer, params: &PlayParams, frames: usize) -> Vec<f32> {
    let mut m = mixer_at_the_engine_rate();
    m.add_sound(id(1), buffer);
    m.play(id(1), params).unwrap();
    render_offline(&mut m, frames, 512)
        .iter()
        .step_by(2)
        .map(|s| s / std::f32::consts::FRAC_1_SQRT_2)
        .collect()
}

/// The amplitude of `freq` in `samples` at the mixing rate (a one-bin DFT under a Hann window).
fn amplitude_at(samples: &[f32], freq: f64) -> f64 {
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (n, s) in samples.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / samples.len() as f64).cos();
        let a = std::f64::consts::TAU * freq * n as f64 / f64::from(MIX);
        re += w * f64::from(*s) * a.cos();
        im += w * f64::from(*s) * a.sin();
        sum += w;
    }
    2.0 * (re * re + im * im).sqrt() / sum
}

#[test]
fn a_low_rate_source_has_no_image_above_its_own_nyquist() {
    // (source rate, tone near its Nyquist): the image of a tone at f is at rate - f. Linear interpolation leaves it only
    // about 2 to 3 dB under the tone.
    for (rate, freq) in [(22_050u32, 10_000.0f64), (11_025, 5_000.0)] {
        for pitch in [1.0f32, 1.01] {
            let out = left_of(
                sine_at(rate, freq, rate as usize),
                &PlayParams::sfx().with_pitch(pitch),
                20_000,
            );
            let steady = &out[2_000..18_000];
            let tone = amplitude_at(steady, freq * f64::from(pitch));
            let image = amplitude_at(steady, (f64::from(rate) - freq) * f64::from(pitch));
            let below = 20.0 * (tone / image).log10();
            println!("{rate} Hz source, {freq} Hz tone, pitch {pitch}: image {below:.1} dB down");
            assert!(
                // 91 % of the source's Nyquist is where the roll-off starts: within 0.6 dB.
                (tone - 0.5).abs() < 0.035,
                "{rate} Hz, pitch {pitch}: the tone is at {tone}"
            );
            assert!(
                below > 60.0,
                "{rate} Hz, pitch {pitch}: the image is only {below} dB down"
            );
        }
    }
}

#[test]
fn a_low_rate_loop_has_no_click_or_drift_at_the_seam() {
    // Whole periods in the loop, so the looped sound is one unbroken sine. Loops longer and shorter than the kernel.
    for (rate, freq, frames) in [
        (22_050u32, 1_050.0f64, 210usize),
        (11_025, 1_050.0, 21),
        (22_050, 2_205.0, 10),
    ] {
        for pitch in [1.0f32, 1.37] {
            let out = left_of(
                sine_at(rate, freq, frames),
                &PlayParams::sfx().looped().with_pitch(pitch),
                44_100,
            );
            // After the fade-in of the first block; hundreds of passes over the seam.
            for (n, got) in out.iter().enumerate().skip(1_024) {
                let t = n as f64 / f64::from(MIX) * f64::from(pitch);
                let want = 0.5 * (std::f64::consts::TAU * freq * t).sin();
                assert!(
                    (f64::from(*got) - want).abs() < 0.002,
                    "{rate} Hz, {frames} frames, pitch {pitch}: frame {n} is {got}, not {want}"
                );
            }
        }
    }
}

#[test]
fn a_low_rate_one_shot_ends_on_its_exact_output_frame() {
    for (rate, factor) in [(22_050u32, 2usize), (11_025, 4)] {
        let mut m = mixer_at_the_engine_rate();
        m.add_sound(id(1), sine_at(rate, 1_000.0, 1_000));
        let voice = m.play(id(1), &PlayParams::sfx()).unwrap();
        render(&mut m, 1_000 * factor - 1);
        assert_eq!(
            m.voice_state(voice).unwrap().position,
            1_000.0 - 1.0 / factor as f64
        );
        assert!(m.is_playing(voice), "{rate} Hz ended early");
        // The last frame, and one more that finds the source used up.
        let tail = render(&mut m, 2);
        assert!(tail[0] != 0.0 && tail[2] == 0.0, "{rate} Hz: {tail:?}");
        assert!(!m.is_playing(voice), "{rate} Hz plays on");
    }
}

#[test]
fn a_low_rate_stereo_source_keeps_its_channels() {
    let mut m = mixer_at_the_engine_rate();
    let samples = [0.5f32, -0.25].repeat(2_000);
    m.add_sound(id(1), SampleBuffer::new(22_050, 2, samples).unwrap());
    m.play(id(1), &PlayParams::sfx().on_bus(Bus::Music))
        .unwrap();
    // The first block fades in.
    render(&mut m, 500);
    for f in render(&mut m, 500).as_chunks::<2>().0 {
        assert!(near(f[0], 0.5, 1e-5) && near(f[1], -0.25, 1e-5), "{f:?}");
    }
}

/// Not a check: what a block costs. `cargo test --release -p ss2-audio --test mixer cost -- --ignored --nocapture`.
#[test]
#[ignore = "a timing, for docs/MIXER.md"]
fn cost_of_a_block_of_resampled_voices() {
    let whole = |buffer: &SampleBuffer| {
        let steps = (0..buffer.frames())
            .map(|i| (buffer.samples.get(i).unwrap() * 32_768.0).round() / 32_768.0)
            .collect();
        SampleBuffer::new(buffer.rate, 1, steps).unwrap()
    };
    for (rate, pitch, bits, what) in [
        (44_100u32, 1.0, 16, "copied"),
        (44_100, 1.0, 32, "copied"),
        (44_100, 1.01, 16, "linear"),
        (44_100, 1.01, 32, "linear"),
        (22_050, 1.01, 16, "band-limited"),
        (22_050, 1.01, 32, "band-limited"),
        (22_050, 1.0, 16, "band-limited, on a row of the kernel"),
        (22_050, 1.0, 32, "band-limited, on a row of the kernel"),
    ] {
        for voices in [8, 32] {
            let mut m = Mixer::new(MixerConfig {
                sample_rate: MIX,
                max_voices: voices,
                max_same_sound: 1_000.0,
                ..MixerConfig::default()
            })
            .unwrap();
            let sine = sine_at(rate, 440.0, rate as usize);
            m.add_sound(id(1), if bits == 16 { whole(&sine) } else { sine });
            for _ in 0..voices {
                m.play(id(1), &PlayParams::sfx().looped().with_pitch(pitch))
                    .unwrap();
            }
            let mut block = vec![0.0f32; 2 * 512];
            let start = std::time::Instant::now();
            for _ in 0..2_000 {
                m.render(std::hint::black_box(&mut block));
            }
            let us = start.elapsed().as_secs_f64() * 1e6 / 2_000.0;
            assert_eq!(m.stats().audible, voices);
            println!(
                "{what} ({rate} Hz, {bits} bits a sample, pitch {pitch}), {voices} voices: {us:.1} us per 512-frame block"
            );
        }
    }
}

#[test]
fn the_sound_count_changes_on_a_running_mixer_and_stays_in_the_librarys_range() {
    let mut m = mixer_with(30);
    // Twelve sounds of one loudness, each its own: the same-sound cap must not be what limits them.
    for sound in 1..=12 {
        m.add_sound(id(sound), constant(0.01, 48_000));
        m.play(id(sound), &PlayParams::sfx().looped()).unwrap();
    }
    render(&mut m, 480);
    assert_eq!(m.stats().audible, 12);
    // A count below the library's lowest is held at 10.
    m.set_max_voices(1);
    render(&mut m, 480);
    assert_eq!(m.stats().audible, 10);
}

// ---- surround -------------------------------------------------------------------------------

fn render_around(m: &mut Mixer, frames: usize, pairs: usize) -> (Vec<f32>, Vec<f32>) {
    let mut front = vec![0.0; frames * 2];
    let mut around = vec![0.0; frames * 2 * (pairs - 1)];
    m.render_around(&mut front, &mut around);
    (front, around)
}

#[test]
fn sounds_that_are_not_placed_stay_on_the_front_pair_bit_for_bit_as_in_stereo() {
    let scene = |speakers| {
        let mut m = mixer_with(8);
        m.set_speakers(speakers);
        m.add_sound(id(1), constant(0.25, 48_000));
        m.play(id(1), &PlayParams::sfx()).unwrap();
        m.play(
            id(1),
            &PlayParams {
                bus: Bus::Music,
                ..PlayParams::sfx()
            },
        )
        .unwrap();
        m
    };
    let mut stereo = scene(Speakers::Stereo);
    let mut surround = scene(Speakers::Surround71);
    for _ in 0..3 {
        let want = render(&mut stereo, 480);
        let (front, around) = render_around(&mut surround, 480, 3);
        assert!(
            want.iter()
                .zip(&front)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert!(around.iter().all(|s| *s == 0.0));
    }
}

#[test]
fn a_placed_sound_is_panned_to_the_speakers_around_the_listener() {
    let listener = Listener::default();
    let right = listener.forward.cross(listener.up).normalize();
    let play = |speakers, position: Vec3| {
        let mut m = mixer_with(8);
        m.set_speakers(speakers);
        m.add_sound(id(1), constant(0.5, 48_000));
        m.play(id(1), &at(position)).unwrap();
        let pairs = if speakers == Speakers::Surround71 {
            3
        } else {
            2
        };
        render_around(&mut m, 480, pairs);
        let (front, around) = render_around(&mut m, 480, pairs);
        // The last frame: front left and right, rear left and right, side left and right.
        let mut last = [0.0f32; 6];
        for (k, block) in front.chunks(960).chain(around.chunks(960)).enumerate() {
            last[2 * k..2 * k + 2].copy_from_slice(&block[958..]);
        }
        last
    };
    let behind = play(Speakers::Surround51, listener.position - listener.forward);
    assert!(near(behind[2], 0.5 * CENTRE, 1e-4) && near(behind[3], 0.5 * CENTRE, 1e-4));
    assert!(behind[0].abs() < 1e-6 && behind[1].abs() < 1e-6);
    let side = play(Speakers::Surround71, listener.position + right);
    assert!(near(side[5], 0.5, 1e-4), "{side:?}");
    assert!(
        side.iter()
            .enumerate()
            .all(|(k, s)| k == 5 || s.abs() < 1e-4)
    );
    // Speakers the caller gives no room for are not there: stereo.
    let mut m = mixer_with(8);
    m.set_speakers(Speakers::Surround51);
    m.add_sound(id(1), constant(0.5, 48_000));
    m.play(id(1), &at(listener.position + right)).unwrap();
    render(&mut m, 480);
    let out = render(&mut m, 480);
    assert!(near(out[958], 0.0, 1e-4) && near(out[959], 0.5, 1e-4));
}

/// T07-096: a buffer that a decoder got wrong (no channels at all) makes the mixer panic at the first sample. That voice is stopped and
/// counted; the voices beside it go on, and the next block is as it should be.
#[test]
fn a_voice_that_panics_costs_only_that_voice() {
    let mut m = mixer_with(8);
    m.add_sound(id(1), constant(0.25, 48_000));
    let damaged = SampleBuffer {
        rate: RATE,
        channels: 0,
        samples: vec![0.5f32; 480].into(),
    };
    m.add_sound(id(2), damaged);
    let good = m.play(id(1), &PlayParams::sfx()).unwrap();
    let bad = m.play(id(2), &PlayParams::sfx()).unwrap();
    let out = render(&mut m, 480);
    assert_eq!(m.stats().voice_panics, 1);
    assert!(!m.is_playing(bad), "the voice that panicked is gone");
    assert!(m.is_playing(good), "the other voice goes on");
    // The good voice is heard in the next block, and nothing panics again.
    let out2 = render(&mut m, 480);
    assert!(out.iter().all(|s| s.is_finite()));
    assert!(
        out2[958] > 0.1 && (out2[958] - 0.25 * CENTRE).abs() < 1e-3,
        "{}",
        out2[958]
    );
    assert_eq!(m.stats().voice_panics, 1);
}
