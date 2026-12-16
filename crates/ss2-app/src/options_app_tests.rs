//! Headless tests of the options screen inside the app (T04-052): opening it from the menus, an edit reaching the running game and the files.

use std::time::Instant;

use super::*;
use crate::play::TEST_ROOM_ID;
use ss2_game::difficulty::{Difficulty, DifficultyTable};
use ss2_platform_api::{ScriptStep, run_script};
use ss2_ui::ScreenId;

fn tap(k: KeyCode) -> [ScriptStep; 2] {
    [
        InputEvent::Key {
            key: k,
            pressed: true,
            repeat: false,
        }
        .into(),
        InputEvent::Key {
            key: k,
            pressed: false,
            repeat: false,
        }
        .into(),
    ]
}

fn taps(a: &mut App, keys: &[KeyCode]) {
    for &k in keys {
        run_script(a, tap(k));
    }
}

/// An app with its settings files in `dir`, as a restart would load them.
fn app_in(dir: &Path) -> App {
    let path = dir.join("settings.toml");
    App::new(
        Settings::load_from(&path),
        Some(path),
        None,
        None,
        Levels::new(None),
    )
}

use KeyCode::{ArrowDown as Down, ArrowRight as Right, Enter, Escape};

#[test]
fn the_main_menus_options_opens_the_hub_of_pages() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    taps(&mut a, &[Down, Enter]);
    assert_eq!(a.menu.screen(), ScreenId::Options);
    assert!(a.menu.shows_options_panel());
    // the original's four links first, the settings screen behind them
    let hub = a.menu.options_panel().unwrap();
    assert!(hub.on_hub());
    let links: Vec<String> = hub.view().entries.into_iter().map(|e| e.label).collect();
    assert_eq!(
        links,
        [
            "GAME OPTIONS",
            "VIDEO OPTIONS",
            "AUDIO OPTIONS",
            "NETWORK OPTIONS"
        ]
    );
    let screen = a.menu.options_screen().unwrap();
    assert_eq!(
        screen.tab_names(),
        [
            "Video",
            "Graphics",
            "Audio",
            "Gameplay",
            "Controls",
            "Accessibility",
            "Network"
        ]
    );
    // the rows the app cannot use are not offered
    assert!(screen.row("ui_scale").is_none() && screen.row("aspect").is_none());
    // the rows earlier menus had are on it
    assert!(screen.row("combo_weapons").is_some() && screen.row("vertical_weapons_list").is_some());
    taps(&mut a, &[Escape]);
    assert_eq!(a.menu.screen(), ScreenId::Main);
}

#[test]
fn a_crosshair_pick_overrides_the_profile_and_is_kept_over_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    assert_eq!(a.crosshair.index, 0);
    // Options, the Game page, down past the difficulty and the two weapon rows to the crosshair picture, one step on.
    taps(&mut a, &[Down, Enter, Enter, Down, Down, Down, Right]);
    assert_eq!(a.game.crosshair.picture, Some(1));
    assert_eq!(a.crosshair.index, 1, "the crosshair drawn follows the pick");
    // Only the picked value is chosen: the colour and the size still belong to the profile.
    assert_eq!(
        (a.game.crosshair.color, a.game.crosshair.size),
        (None, None)
    );
    let options = std::fs::read_to_string(dir.path().join("options.toml")).unwrap();
    assert!(options.contains("crosshair_picture = \"2\""), "{options}");
    assert!(!options.contains("crosshair_color"), "{options}");
    assert_eq!(app_in(dir.path()).crosshair.index, 1);
}

#[test]
fn an_edit_reaches_the_settings_the_game_reads_and_both_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    // Options, the Game page, its first row, then down to "Combo weapons" and flip it
    taps(&mut a, &[Down, Enter, Enter, Down, Enter]);
    assert!(a.state.settings.combo_weapons, "the settings file's value");
    assert!(a.game.gameplay.combo_weapons);
    assert!(combo_option(false, &a.state.settings));
    // back to the hub and the Game page again, its first button (up to the last, left to the first) opens Controls, whose first row is the mouse
    // sensitivity, a step up
    taps(
        &mut a,
        &[
            Escape,
            Enter,
            KeyCode::ArrowUp,
            KeyCode::ArrowLeft,
            KeyCode::ArrowLeft,
            KeyCode::ArrowLeft,
            KeyCode::ArrowLeft,
            Enter,
            Right,
        ],
    );
    assert_eq!(a.game.gameplay.mouse_sensitivity, 1.25);
    let settings = std::fs::read_to_string(dir.path().join("settings.toml")).unwrap();
    assert!(settings.contains("combo_weapons = true"), "{settings}");
    let options = std::fs::read_to_string(dir.path().join("options.toml")).unwrap();
    assert!(
        options.contains("mouse_sensitivity = \"1.25\""),
        "{options}"
    );
    // a restart finds it all
    let b = app_in(dir.path());
    assert!(b.state.settings.combo_weapons);
    assert_eq!(b.game.gameplay.mouse_sensitivity, 1.25);
    assert_eq!(b.game, a.game);
}

#[test]
fn the_volumes_and_the_quality_take_effect_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    // Audio page (the third link): master volume down one step
    taps(&mut a, &[Down, Enter, Down, Down, Enter]);
    let master = a.state.settings.master_volume;
    taps(&mut a, &[KeyCode::ArrowLeft]);
    assert!(a.state.settings.master_volume < master);
    assert_eq!(a.game.audio.master, a.state.settings.master_volume);
    // the Advanced video page: back to the hub, the Video page (one link up), its first button, the first row, a step
    let before = a.quality.clone();
    taps(
        &mut a,
        &[
            Escape,
            KeyCode::ArrowUp,
            Enter,
            KeyCode::ArrowUp,
            KeyCode::ArrowLeft,
            KeyCode::ArrowLeft,
            KeyCode::ArrowLeft,
            KeyCode::ArrowLeft,
            Enter,
            Right,
        ],
    );
    assert_ne!(a.quality, before, "the quality in force changed");
    assert_eq!(a.quality, a.game.quality);
    let text = std::fs::read_to_string(dir.path().join("options.toml")).unwrap();
    assert!(ss2_game::settings::options_text_has_quality(&text));
    assert!(
        app_in(dir.path()).quality_chosen,
        "a restart keeps the choice"
    );
}

#[test]
fn the_difficulty_reaches_the_session_when_a_level_starts_and_while_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.toml"), "difficulty = \"hard\"\n").unwrap();
    let mut a = app_in(dir.path());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    let until = Instant::now() + Duration::from_secs(20);
    while !a.is_playing() {
        assert!(Instant::now() < until, "the level never finished loading");
        run_script(&mut a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(5));
    }
    let modifiers = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => *p.session.difficulty(),
        _ => panic!("not playing"),
    };
    assert_eq!(modifiers(&a), *DifficultyTable::PC.get(Difficulty::Hard));
    // pause, Options, the Game page, the difficulty row, one step back (hard to normal)
    taps(
        &mut a,
        &[Escape, Down, Down, Down, Enter, Enter, KeyCode::ArrowLeft],
    );
    assert_eq!(a.game.gameplay.difficulty, Difficulty::Normal);
    assert_eq!(modifiers(&a), *DifficultyTable::PC.get(Difficulty::Normal));
    // back to the hub, then to the pause menu
    taps(&mut a, &[Escape, Escape]);
    assert_eq!(a.menu.screen(), ScreenId::Pause);
}

#[test]
fn the_mouse_settings_turn_the_view_through_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let heading = |sensitivity: f32| {
        let mut a = app_in(dir.path());
        a.game.gameplay.mouse_sensitivity = sensitivity;
        a.start_level = Some(TEST_ROOM_ID.to_string());
        let until = Instant::now() + Duration::from_secs(20);
        while !a.is_playing() {
            assert!(Instant::now() < until, "the level never finished loading");
            run_script(&mut a, [ScriptStep::Frame]);
            std::thread::sleep(Duration::from_millis(5));
        }
        run_script(
            &mut a,
            [
                InputEvent::MouseMotion { dx: 20.0, dy: 0.0 }.into(),
                ScriptStep::Frame,
                ScriptStep::Frame,
            ],
        );
        match &a.phase {
            Some(Phase::Playing(p)) => {
                (p.session.camera().rotation * ss2_core::math::Vec3::NEG_Z).x
            }
            _ => panic!("not playing"),
        }
    };
    let slow = heading(1.0);
    let fast = heading(2.0);
    assert!(slow > 0.0, "turned right: {slow}");
    assert!(
        fast > slow * 1.5,
        "twice the sensitivity turns about twice as far: {slow} {fast}"
    );
}
