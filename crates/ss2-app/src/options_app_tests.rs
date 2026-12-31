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
            "Network",
            "Controller"
        ]
    );
    // how the menus and the HUD meet the window (T10-057)
    assert!(screen.row("ui_scale").is_some() && screen.row("aspect").is_some());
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
    // Options, the Game page, down past the difficulty, the six speech boxes, the puppet radar and its offset, the combo weapons, the sprinting, auto aim, the four options after it, third person and the weapons list rows to the
    // crosshair picture, one step on.
    let mut keys = vec![Down, Enter, Enter];
    keys.extend([Down; 18]);
    keys.push(Right);
    taps(&mut a, &keys);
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
    assert!(
        a.state.settings.combo_weapons,
        "on from the start (T10-202)"
    );
    // Options, the Game page, its first row, then down past the six speech boxes and the two puppet radar rows to "Combo weapons" and flip it
    let mut keys = vec![Down, Enter, Enter];
    keys.extend([Down; 9]);
    keys.push(Enter);
    taps(&mut a, &keys);
    assert!(!a.state.settings.combo_weapons, "the settings file's value");
    assert!(!a.game.gameplay.combo_weapons);
    assert!(!combo_option(false, &a.state.settings));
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
    assert!(settings.contains("combo_weapons = false"), "{settings}");
    let options = std::fs::read_to_string(dir.path().join("options.toml")).unwrap();
    assert!(
        options.contains("mouse_sensitivity = \"1.25\""),
        "{options}"
    );
    // a restart finds it all
    let b = app_in(dir.path());
    assert!(!b.state.settings.combo_weapons);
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

/// The three volumes of the settings the game reads.
fn volumes(a: &App) -> (f32, f32, f32) {
    let s = &a.state.settings;
    (s.master_volume, s.music_volume, s.sfx_volume)
}

#[test]
fn opening_walking_and_leaving_the_options_never_changes_a_volume() {
    // The defaults, and what an older build's 0.05-step menu could have left behind.
    for (master, music, sfx) in [(0.8, 0.6, 0.8), (0.8, 0.0, 0.15), (0.35, 0.85, 0.05)] {
        let dir = tempfile::tempdir().unwrap();
        let start = Settings {
            master_volume: master,
            music_volume: music,
            sfx_volume: sfx,
            ..Settings::default()
        };
        start.save_to(&dir.path().join("settings.toml")).unwrap();
        let mut a = app_in(dir.path());
        assert_eq!(volumes(&a), (master, music, sfx));
        // Options, each of the hub's pages in turn: every row visited, nothing edited, back out.
        for page in 0..4 {
            taps(&mut a, &[Down, Enter]);
            for _ in 0..page {
                taps(&mut a, &[Down]);
            }
            taps(&mut a, &[Enter]);
            for _ in 0..12 {
                taps(&mut a, &[Down]);
            }
            taps(&mut a, &[Escape, Escape]);
            assert_eq!(a.menu.screen(), ScreenId::Main);
            assert_eq!(volumes(&a), (master, music, sfx), "page {page}");
            assert_eq!((a.game.audio.music, a.game.audio.sfx), (music, sfx));
        }
        let after = Settings::load_from(&dir.path().join("settings.toml"));
        assert_eq!(
            (after.master_volume, after.music_volume, after.sfx_volume),
            (master, music, sfx),
            "the file"
        );
        assert_eq!(volumes(&app_in(dir.path())), (master, music, sfx));
    }
}

#[test]
fn a_step_on_one_volume_leaves_the_others_alone_even_off_the_step_grid() {
    let dir = tempfile::tempdir().unwrap();
    Settings {
        master_volume: 0.8,
        music_volume: 0.6,
        sfx_volume: 0.15,
        ..Settings::default()
    }
    .save_to(&dir.path().join("settings.toml"))
    .unwrap();
    let mut a = app_in(dir.path());
    // The Audio page lists master, effects, music: step the effects one up.
    taps(&mut a, &[Down, Enter, Down, Down, Enter, Down, Right]);
    let (master, music, sfx) = volumes(&a);
    assert_eq!((master, music), (0.8, 0.6));
    assert!((sfx - 0.2).abs() < 1e-6, "{sfx}");
    // And the file and a restart agree.
    let again = volumes(&app_in(dir.path()));
    assert_eq!((again.0, again.1), (0.8, 0.6));
    assert!((again.2 - 0.2).abs() < 1e-6);
}

/// An app playing the test room, `held` already down, with the options' Audio page open over the pause menu (Esc, Options, Audio), the master row focused.
fn paused_on_the_audio_page(dir: &Path, hold: impl FnOnce(&mut App)) -> App {
    let mut a = app_in(dir);
    a.start_level = Some(TEST_ROOM_ID.to_string());
    let until = Instant::now() + Duration::from_secs(20);
    while !a.is_playing() {
        assert!(Instant::now() < until, "the level never finished loading");
        run_script(&mut a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(5));
    }
    hold(&mut a);
    taps(&mut a, &[Escape]);
    assert!(!a.is_playing(), "the pause menu is open");
    // Options is the fourth button of the pause menu; the Audio page is the hub's third link.
    taps(&mut a, &[Down, Down, Down, Enter]);
    assert_eq!(a.menu.screen(), ScreenId::Options);
    taps(&mut a, &[Down, Down, Enter]);
    a
}

fn key(k: KeyCode, pressed: bool, repeat: bool) -> ScriptStep {
    InputEvent::Key {
        key: k,
        pressed,
        repeat,
    }
    .into()
}

#[test]
fn a_key_held_when_the_menu_opens_does_not_walk_a_volume_until_it_is_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = paused_on_the_audio_page(dir.path(), |a| {
        // Strafing left when Esc is pressed.
        run_script(a, [key(KeyCode::A, true, false)]);
    });
    let start = volumes(&a);
    // Three seconds with A still down: the operating system repeats it about thirty times a second.
    for _ in 0..90 {
        run_script(
            &mut a,
            [
                key(KeyCode::A, true, true),
                ScriptStep::Frame,
                ScriptStep::Frame,
            ],
        );
    }
    assert_eq!(volumes(&a), start, "the held key moved nothing");
    // Let go, then a fresh press steps once (and its own repeats work).
    run_script(&mut a, [key(KeyCode::A, false, false)]);
    run_script(&mut a, [key(KeyCode::A, true, false)]);
    let stepped = volumes(&a);
    assert!((stepped.0 - (start.0 - 0.1)).abs() < 1e-5, "{stepped:?}");
    assert_eq!((stepped.1, stepped.2), (start.1, start.2));
    run_script(&mut a, [key(KeyCode::A, true, true)]);
    assert!(
        volumes(&a).0 < stepped.0,
        "a key pressed in the menu repeats"
    );
}

#[test]
fn a_stick_pushed_when_the_menu_opens_does_not_walk_a_volume_until_it_is_let_go() {
    use ss2_platform_api::{GamepadAxis, GamepadId};
    let dir = tempfile::tempdir().unwrap();
    let axis = |value: f32| -> ScriptStep {
        InputEvent::GamepadAxis {
            pad: GamepadId(0),
            axis: GamepadAxis::LeftStickX,
            value,
        }
        .into()
    };
    let mut a = paused_on_the_audio_page(dir.path(), |a| {
        run_script(a, [axis(-1.0)]);
    });
    let start = volumes(&a);
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 200));
    assert_eq!(volumes(&a), start, "the held stick moved nothing");
    run_script(
        &mut a,
        [axis(0.0), ScriptStep::Frame, axis(-1.0), ScriptStep::Frame],
    );
    assert!(volumes(&a).0 < start.0, "a fresh push steps");
}

fn dpad(button: GamepadButton, pressed: bool) -> ScriptStep {
    InputEvent::GamepadButton {
        pad: ss2_platform_api::GamepadId(0),
        button,
        pressed,
    }
    .into()
}

#[test]
fn a_held_dpad_direction_steps_a_slider_again_and_again_until_it_is_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    // Options, the Audio page (the hub lists Game, Video, Audio, Network), its first row: the master volume.
    taps(&mut a, &[Down, Enter, Down, Down, Enter]);
    let start = a.game.audio.master;
    // A short tap is one step.
    run_script(
        &mut a,
        [
            dpad(GamepadButton::DPadLeft, true),
            ScriptStep::Frame,
            dpad(GamepadButton::DPadLeft, false),
        ],
    );
    let one = a.game.audio.master;
    assert!((start - one - 0.1).abs() < 1e-3, "{start} then {one}");
    // Held for most of a second it repeats: the first repeat after 350 ms, then one every 120 ms.
    let mut steps = vec![dpad(GamepadButton::DPadLeft, true)];
    steps.extend(std::iter::repeat_n(ScriptStep::Frame, 50));
    run_script(&mut a, steps);
    let held = a.game.audio.master;
    assert!(one - held > 0.25, "{one} then {held}");
    // Let go: no more steps.
    let mut steps = vec![dpad(GamepadButton::DPadLeft, false)];
    steps.extend(std::iter::repeat_n(ScriptStep::Frame, 60));
    run_script(&mut a, steps);
    assert_eq!(a.game.audio.master, held);
}

// ---------------------------------------------------------------------------------------------------------------- T10-193

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

/// Options, the Video page (second link of the hub), its first row (the display mode) one step on, then Apply and its yes: the countdown is open.
fn ask_for_borderless(a: &mut App) {
    taps(a, &[Down, Enter, Down, Enter, Right]);
    for _ in 0..60 {
        let panel = a.menu.options_panel().expect("the options screen shows");
        if panel.view().buttons.first().is_some_and(|b| b.focused) {
            break;
        }
        taps(a, &[Down]);
    }
    taps(a, &[Enter, KeyCode::ArrowLeft, Enter]);
    assert!(
        a.menu.options_screen().unwrap().is_confirming(),
        "the countdown is open"
    );
}

#[test]
fn a_display_under_its_countdown_is_not_in_the_files_until_it_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    ask_for_borderless(&mut a);
    assert_eq!(a.game.video.window_mode, WindowMode::Borderless, "in force");
    assert!(a.state.settings.fullscreen);
    let options = read(dir.path(), "options.toml");
    let settings = read(dir.path(), "settings.toml");
    assert!(
        !options.contains("borderless"),
        "options.toml keeps the old mode: {options}"
    );
    assert!(
        !settings.contains("fullscreen = true"),
        "settings.toml keeps the window: {settings}"
    );
    // a game killed now starts as before
    assert_eq!(
        app_in(dir.path()).game.video.window_mode,
        WindowMode::Windowed
    );
    // another option saved at the same time is not held back
    // (a countdown locks the screen: the change comes in as the console's would)
    let mut game = a.game.clone();
    game.video.fov = 95.0;
    a.apply_game_settings(game);
    assert!(read(dir.path(), "options.toml").contains("fov = \"95\""));
    assert!(!read(dir.path(), "options.toml").contains("borderless"));
    // kept: both files have it
    taps(&mut a, &[Enter]);
    assert!(!a.menu.options_screen().unwrap().is_confirming());
    assert!(read(dir.path(), "options.toml").contains("window_mode = \"borderless\""));
    assert!(read(dir.path(), "settings.toml").contains("fullscreen = true"));
    assert_eq!(
        app_in(dir.path()).game.video.window_mode,
        WindowMode::Borderless
    );
}

#[test]
fn a_countdown_that_runs_out_leaves_the_files_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    // the files have what the player kept before
    let mut game = a.game.clone();
    game.video.fov = 90.0;
    a.apply_game_settings(game);
    let before = (
        read(dir.path(), "options.toml"),
        read(dir.path(), "settings.toml"),
    );
    ask_for_borderless(&mut a);
    let commands = a.menu.tick(1000.0);
    assert!(!commands.is_empty(), "the time is up");
    a.run_menu_commands(commands);
    assert_eq!(a.game.video.window_mode, WindowMode::Windowed, "put back");
    assert_eq!(read(dir.path(), "options.toml"), before.0);
    assert_eq!(read(dir.path(), "settings.toml"), before.1);
}

#[test]
fn a_slider_is_written_when_it_is_let_go_and_not_at_every_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    // Options, the Audio page (third link), its first row: the master volume
    taps(&mut a, &[Down, Enter, Down, Down, Enter]);
    let rows = a.menu.options_panel().unwrap().view().rows;
    let row = rows
        .iter()
        .find(|r| r.focused && r.fraction.is_some())
        .expect("a slider has the focus")
        .rect;
    let at = |dx: f32| ss2_ui::Vec2 {
        x: row.x + dx,
        y: row.y + row.h / 2.0,
    };
    a.dispatch(UiInput::PointerPressed(at(572.0)));
    assert!(a.menu.options_dragging(), "the slider is in the hand");
    let volume = a.game.audio.master;
    a.dispatch(UiInput::PointerMoved(at(520.0)));
    a.dispatch(UiInput::PointerMoved(at(480.0)));
    assert!(
        (a.game.audio.master - volume).abs() > f32::EPSILON,
        "the value is in force at every step"
    );
    assert!(
        !dir.path().join("options.toml").exists() && !dir.path().join("settings.toml").exists(),
        "nothing is written while it is held"
    );
    a.dispatch(UiInput::PointerReleased(at(480.0)));
    assert!(!a.menu.options_dragging());
    a.write_waiting_files(false);
    let settings = read(dir.path(), "settings.toml");
    assert!(settings.contains("master_volume"), "{settings}");
    assert!(dir.path().join("options.toml").exists());
    assert_eq!(
        Settings::load_from(&dir.path().join("settings.toml")).master_volume,
        a.state.settings.master_volume
    );
}

#[test]
fn a_slider_still_held_when_the_game_ends_is_written_by_the_ending() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    taps(&mut a, &[Down, Enter, Down, Down, Enter]);
    let row = a
        .menu
        .options_panel()
        .unwrap()
        .view()
        .rows
        .iter()
        .find(|r| r.focused && r.fraction.is_some())
        .unwrap()
        .rect;
    let at = |dx: f32| ss2_ui::Vec2 {
        x: row.x + dx,
        y: row.y + row.h / 2.0,
    };
    a.dispatch(UiInput::PointerPressed(at(572.0)));
    a.dispatch(UiInput::PointerMoved(at(500.0)));
    assert!(a.menu.options_dragging());
    assert!(!dir.path().join("settings.toml").exists());
    a.window_lost();
    assert!(
        dir.path().join("settings.toml").exists(),
        "going to the background writes it"
    );
}

#[test]
fn a_command_line_value_is_for_this_run_and_another_option_does_not_save_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    Settings::default().save_to(&path).unwrap();
    let forced = crate::app::effective_settings(Some(&path), &["vsync=off".to_owned()]).unwrap();
    assert!(!forced.vsync);
    let mut a = App::new(forced, Some(path.clone()), None, None, Levels::new(None));
    assert!(!a.state.settings.vsync, "in force this run");
    // the player changes another option
    let mut game = a.game.clone();
    game.audio.music = 0.1;
    a.apply_game_settings(game);
    let saved = Settings::load_from(&path);
    assert!(saved.vsync, "the file keeps the vsync it had");
    assert!(
        (saved.music_volume - 0.1).abs() < 1e-6,
        "and has the change"
    );
    assert!(!a.state.settings.vsync, "still off for this run");
    // the player changes that very option: it is written
    let mut game = a.game.clone();
    game.video.vsync = true;
    a.apply_game_settings(game);
    let mut game = a.game.clone();
    game.video.vsync = false;
    a.apply_game_settings(game);
    assert!(!Settings::load_from(&path).vsync);
}

#[test]
fn a_changed_language_writes_the_open_screen_in_it_and_stays_where_the_player_is() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    // Options, the Game page
    taps(&mut a, &[Down, Enter, Enter]);
    let place = a.menu.options_screen().unwrap().focused().to_owned();
    let tab = a.menu.options_screen().unwrap().tab();
    a.relabel_options = true;
    a.settle_options();
    assert!(!a.relabel_options);
    let screen = a.menu.options_screen().unwrap();
    assert_eq!((screen.focused(), screen.tab()), (place.as_str(), tab));
    assert!(a.menu.shows_options_panel());
    assert!(!a.menu.options_panel().unwrap().on_hub());
}

#[test]
fn a_guest_is_told_that_his_difficulty_is_for_his_own_next_game() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    a.open_options();
    assert!(
        a.menu
            .options_screen()
            .unwrap()
            .row("difficulty")
            .unwrap()
            .hint
            .is_empty()
    );
    a.coop = Some(super::options_census_tests::a_guest());
    a.open_options();
    let hint = a
        .menu
        .options_screen()
        .unwrap()
        .row("difficulty")
        .unwrap()
        .hint;
    assert!(hint.contains("your own next game"), "{hint}");
}

/// T10-205: the rules a guest cannot change say so, and with the touch controls on the sprint row says what it is for.
#[test]
fn rows_that_do_nothing_here_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_in(dir.path());
    let hint = |a: &App, id: &str| a.menu.options_screen().unwrap().row(id).unwrap().hint;
    a.touch_prefs.enabled = false;
    a.open_options();
    for rule in files_flow::GUEST_RULES {
        assert_ne!(hint(&a, rule), files_flow::GUEST_RULE_HINT, "{rule}");
    }
    assert_eq!(hint(&a, "sprint"), "");
    a.coop = Some(super::options_census_tests::a_guest());
    a.touch_prefs.enabled = true;
    a.open_options();
    for rule in files_flow::GUEST_RULES {
        assert_eq!(hint(&a, rule), files_flow::GUEST_RULE_HINT, "{rule}");
    }
    assert_eq!(hint(&a, "sprint"), files_flow::TOUCH_SPRINT_HINT);
}
