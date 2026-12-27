//! The console's sound variables, `play` and `sfxInfo` through the app (T06-025), on a null device and files of the
//! test's own.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ss2_audio::wav::encode_pcm16;
use ss2_audio::{AudioEngine, EngineConfig, NullDevice};
use ss2_audio_api::Bus;
use ss2_platform_api::{InputEvent, KeyCode};
use ss2_vfs::MemoryVfs;

use super::super::*;
use crate::audio_out;

fn app() -> App {
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(None),
    );
    key(&mut app, KeyCode::Backquote);
    app.dev.event(&InputEvent::Text("`".into()), false);
    app
}

fn with_sound(app: &mut App, device: &NullDevice) {
    let mut vfs = MemoryVfs::new();
    let short = encode_pcm16(8_000, 1, &vec![0.1; 800]).unwrap();
    // More than the bank keeps in memory, so it is streamed.
    let long = encode_pcm16(48_000, 1, &vec![0.0; 48_000 * 50]).unwrap();
    vfs.insert("Sounds/Beep.wav", short).unwrap();
    vfs.insert("Music/Long.wav", long).unwrap();
    let engine = AudioEngine::start_null(EngineConfig::default(), device).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(10)));
    app.sound = AppAudio::new(Some(audio_out::game_audio(engine, Some(Arc::new(vfs)))));
}

fn key(app: &mut App, key: KeyCode) {
    let event = InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    };
    app.dev.event(&event, false);
}

/// The part of a frame that serves the console.
fn frame(app: &mut App) {
    app.run_console_requests();
    app.console_audio_tick();
}

fn type_line(app: &mut App, line: &str) {
    app.dev.event(&InputEvent::Text(line.into()), false);
    key(app, KeyCode::Enter);
    frame(app);
}

/// Everything the console and the overlays show, long lines being wrapped.
fn shown(app: &App) -> String {
    let list = app.dev.overlay().expect("the console is open");
    list.texts
        .iter()
        .map(|t| &*t.text)
        .collect::<Vec<_>>()
        .join("")
}

#[test]
fn the_variables_show_the_settings_and_do_not_overwrite_them_at_the_start() {
    let mut a = app();
    a.game.audio.master = 0.25;
    a.game.audio.max_sounds = 10;
    frame(&mut a);
    assert_eq!(a.game.audio.master, 0.25);
    type_line(&mut a, "sfx_fMasterVolume");
    assert!(
        shown(&a).contains("sfx_fMasterVolume = 0.25 "),
        "{}",
        shown(&a)
    );
    // A change on the options screen reaches the variable.
    a.game.audio.music = 0.35;
    frame(&mut a);
    type_line(&mut a, "snd_fMusicVolume");
    assert!(
        shown(&a).contains("snd_fMusicVolume = 0.35 "),
        "{}",
        shown(&a)
    );
    assert_eq!(a.game.audio.music, 0.35);
}

#[test]
fn a_typed_variable_changes_the_setting_the_options_screen_edits() {
    let mut a = app();
    frame(&mut a);
    for line in [
        "sfx_fMasterVolume 0.5",
        "snd_fEffectsVolume 0.4",
        "set snd_fMusicVolume 0.3",
        "snd_fMovieVolume 0.2",
        "sfx_iMaxActiveSounds 30",
        "sfx_fAttenuationByVoice 0.6",
    ] {
        type_line(&mut a, line);
    }
    let audio = &a.game.audio;
    assert_eq!(
        (audio.master, audio.sfx, audio.music, audio.movie),
        (0.5, 0.4, 0.3, 0.2)
    );
    assert_eq!((audio.max_sounds, audio.voice_high), (30, false));
    // The settings file's share too, which is what the mixer's buses follow.
    let core = &a.state.settings;
    assert_eq!(
        (core.master_volume, core.sfx_volume, core.music_volume),
        (0.5, 0.4, 0.3)
    );
    let device = NullDevice::manual(48_000);
    with_sound(&mut a, &device);
    a.sound.sync(&a.state.settings, false, true);
    let bus = a
        .sound
        .game_audio()
        .unwrap()
        .engine()
        .bus_volume(Bus::Master);
    assert_eq!(bus, 0.5);
}

#[test]
fn a_number_the_options_screen_does_not_offer_is_taken_to_one_it_does() {
    let mut a = app();
    frame(&mut a);
    type_line(&mut a, "sfx_iMaxActiveSounds 17");
    assert_eq!(a.game.audio.max_sounds, 15);
    assert!(
        shown(&a).contains("sfx_iMaxActiveSounds is 15"),
        "{}",
        shown(&a)
    );
    type_line(&mut a, "sfx_fAttenuationByVoice 0.1");
    assert!(!a.game.audio.voice_high);
    type_line(&mut a, "sfx_fAttenuationByVoice");
    assert!(
        shown(&a).contains("sfx_fAttenuationByVoice = 0.6 "),
        "{}",
        shown(&a)
    );
    a.open_options();
    assert!(a.menu.options_screen().is_some());
}

#[test]
fn an_options_screen_that_is_up_takes_the_console_s_value() {
    let mut a = app();
    frame(&mut a);
    a.open_options();
    type_line(&mut a, "snd_fEffectsVolume 0.15");
    let screen = a.menu.options_screen().unwrap();
    assert_eq!(screen.applied("sfx_volume"), Some("0.15"));
    // Its next change does not put the old value back.
    a.options_applied();
    assert_eq!(a.game.audio.sfx, 0.15);
}

#[test]
fn play_plays_a_file_and_says_why_it_cannot() {
    let mut a = app();
    type_line(&mut a, "play Sounds/Beep.wav");
    assert!(shown(&a).contains("no sound system"), "{}", shown(&a));
    let device = NullDevice::manual(48_000);
    with_sound(&mut a, &device);
    for (path, answer) in [
        ("Sounds/Beep.wav", "playing Sounds/Beep.wav"),
        ("Sounds/Nothing.wav", "cannot play Sounds/Nothing.wav"),
        ("Music/Long.wav", "is streamed"),
    ] {
        type_line(&mut a, &format!("play {path}"));
        let until = Instant::now() + Duration::from_secs(30);
        while a.dev.loading_sound().is_some() {
            assert!(Instant::now() < until, "{path} never loaded");
            std::thread::sleep(Duration::from_millis(5));
            frame(&mut a);
        }
        assert!(shown(&a).contains(answer), "{path}: {}", shown(&a));
    }
}

#[test]
fn sfx_info_and_its_overlay_name_the_device_voices_underruns_and_mix_ahead() {
    let mut a = app();
    let device = NullDevice::manual(48_000);
    with_sound(&mut a, &device);
    type_line(&mut a, "sfxInfo");
    let text = shown(&a);
    for part in [
        "48000 Hz",
        "voices 0/25",
        "underruns 0, called late 0",
        "mix-ahead 40 ms",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    type_line(&mut a, "snd_show_info 1");
    key(&mut a, KeyCode::Escape);
    assert!(shown(&a).contains("underruns 0"), "{}", shown(&a));

    let mut b = app();
    let closed = NullDevice::manual(48_000);
    closed.set_available(false);
    with_sound(&mut b, &closed);
    type_line(&mut b, "sfxInfo");
    assert!(shown(&b).contains("no device"), "{}", shown(&b));
}
