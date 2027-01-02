//! Headless tests of the app through `run_script` (no window, no renderer).

use std::time::{Duration, Instant};

use super::*;
use crate::play::TEST_ROOM_ID;
use ss2_platform_api::{GamepadId, ScriptStep, run_script};
use ss2_render_api::quality::DynamicResolutionConfig;
use ss2_ui::ScreenId;

#[test]
fn without_a_file_or_overrides_the_platform_defaults_apply() {
    let s = effective_settings(None, &[]).unwrap();
    assert_eq!(
        s,
        Settings::for_platform(ss2_core::settings::PlatformClass::current())
    );
}

#[test]
fn overrides_are_applied_on_top_of_the_saved_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "vsync = false\nmaster_volume = 0.3\n").unwrap();
    let overrides = ["fullscreen=1".to_owned(), "master_volume=0.9".to_owned()];
    let s = effective_settings(Some(&path), &overrides).unwrap();
    assert!(!s.vsync, "kept from the file");
    assert!(s.fullscreen, "set by the override");
    assert_eq!(s.master_volume, 0.9, "the override wins over the file");
}

#[test]
fn a_bad_override_is_an_error_naming_it() {
    let message = effective_settings(None, &["brightness=1".to_owned()]).unwrap_err();
    assert!(message.contains("brightness"), "{message}");
    assert!(
        message.contains("friendly_fire"),
        "and the rules: {message}"
    );
    let message = effective_settings(None, &["vsync=maybe".to_owned()]).unwrap_err();
    assert!(!message.contains("friendly_fire"), "{message}");
}

/// T08-132: who runs a server sets the rules of its game on the command line.
#[test]
fn the_rules_of_a_game_can_be_set_on_the_command_line() {
    let set = |list: &[&str]| {
        let list: Vec<String> = list.iter().map(|s| (*s).to_owned()).collect();
        with_rules(ss2_game::settings::GameSettings::default(), &list)
    };
    let own = ss2_game::settings::GameSettings::default();
    let game = set(&["friendly_fire=on", "max_lives = 9", "weapons_stay=off"]).unwrap();
    assert!(game.rules.friendly_fire && !game.rules.weapons_stay);
    assert_eq!(game.rules.max_lives, 9);
    assert_eq!(game.rules.use_lives, own.rules.use_lives, "the rest stays");
    assert_eq!((&game.video, &game.gameplay), (&own.video, &own.gameplay));
    for (bad, takes) in [("friendly_fire=maybe", "on"), ("max_lives=0", "1")] {
        let message = set(&[bad]).unwrap_err();
        assert!(message.contains(takes), "{message}");
    }
}

/// The example of a server's settings file says what the game does without it.
#[test]
fn the_example_of_a_servers_settings_file_names_every_rule_as_it_is() {
    let example: String = ss2_server::config::ServerSettings::example_toml()
        .lines()
        .skip_while(|l| !l.contains("[rules]"))
        .filter_map(|l| l.strip_prefix("# "))
        .map(|l| format!("{l}\n"))
        .collect();
    let settings = ss2_server::config::ServerSettings::from_toml(&example).unwrap();
    let words = settings.arguments(&[]);
    let overrides: Vec<String> = words.iter().skip(1).step_by(2).cloned().collect();
    let mut named: Vec<&str> = overrides
        .iter()
        .map(|t| rule_of(t).expect("a rule").0)
        .collect();
    let mut all = ss2_game::settings::RULE_ROWS.to_vec();
    named.sort_unstable();
    all.sort_unstable();
    assert_eq!(named, all);
    let own = ss2_game::settings::GameSettings::default().with_options_text("");
    assert_eq!(
        with_rules(own.clone(), &overrides).unwrap().rules,
        own.rules
    );
}

pub(super) fn app() -> App {
    App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(None),
    )
}

fn key(key: KeyCode, pressed: bool) -> ScriptStep {
    InputEvent::Key {
        key,
        pressed,
        repeat: false,
    }
    .into()
}

fn tap(k: KeyCode) -> [ScriptStep; 2] {
    [key(k, true), key(k, false)]
}

/// Run frames until the level has loaded (the worker thread needs real time).
/// T09-913: the statistics have been up for as long as nothing may leave them: the next press does.
pub(super) fn grace_over(a: &mut App) {
    let end = a.level_end.as_mut().expect("the statistics are up");
    end.screen.update(ss2_ui::statistics_screen::GRACE);
}

pub(super) fn until_playing(a: &mut App) {
    let until = Instant::now() + Duration::from_secs(20);
    while !a.is_playing() || a.entering() {
        assert!(Instant::now() < until, "the level never finished loading");
        run_script(a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn session(a: &App) -> &PlaySession {
    match &a.phase {
        Some(Phase::Playing(p)) => &p.session,
        _ => panic!("not playing"),
    }
}

/// T12-024: a test that calls `run_script` once per frame, in a loop, must still play a game in
/// which time passes (the first frame of every call used to have a delta of zero, so such a test
/// ran a world that stood still, and passed).
#[test]
fn a_script_of_one_frame_at_a_time_lets_the_clock_and_the_level_run() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    let (clock, time) = (a.clock, session(&a).stats().time);
    for _ in 0..60 {
        run_script(&mut a, [ScriptStep::Frame]);
    }
    let passed = (a.clock - clock).as_secs_f32();
    assert!((passed - 1.0).abs() < 0.01, "a second of frames: {passed}");
    let ran = session(&a).stats().time - time;
    assert!(ran > 0.9, "the level's own time ran: {ran}");
}

#[test]
fn closing_the_window_exits() {
    let mut a = app();
    let report = run_script(
        &mut a,
        [
            ScriptStep::Frame,
            LifecycleEvent::CloseRequested.into(),
            ScriptStep::Frame,
        ],
    );
    assert!(report.exited);
    assert_eq!(report.frames, 1);
}

#[test]
fn new_game_opens_the_picker_and_back_returns_to_the_main_menu() {
    let mut a = app();
    run_script(&mut a, tap(KeyCode::Enter));
    assert_eq!(a.state.scene, Scene::Playing);
    assert!(matches!(a.phase, Some(Phase::Picking(_))));
    run_script(&mut a, tap(KeyCode::Escape));
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(a.menu.screen(), ScreenId::Main);
    assert!(a.phase.is_none());
}

#[test]
fn picking_the_test_room_loads_it_and_walking_moves_through_it() {
    let mut a = app();
    run_script(&mut a, tap(KeyCode::Enter)); // New Game
    run_script(&mut a, tap(KeyCode::Enter)); // the only entry: the test room
    run_script(&mut a, tap(KeyCode::Enter)); // T10-164: the set-up screen's "start game"
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
    until_playing(&mut a);
    let start = session(&a).feet();
    // Hold W for half a second, looking a little to the right with the mouse.
    let mut steps = vec![key(KeyCode::W, true)];
    steps.push(InputEvent::MouseMotion { dx: 40.0, dy: 0.0 }.into());
    steps.extend(std::iter::repeat_n(ScriptStep::Frame, 30));
    steps.push(key(KeyCode::W, false));
    run_script(&mut a, steps);
    let moved = session(&a).feet() - start;
    assert!(moved.z < -1.0, "walked forward (-Z): {moved}");
    assert!(moved.x > 0.0, "turned right a little: {moved}");
    assert!(session(&a).grounded());
}

/// The HUD's own values (T10-003, `hud_state_of`) as `App::advance` last read them from the session.
fn hud_state(a: &App) -> ss2_ui::hud::HudState {
    match &a.phase {
        Some(Phase::Playing(p)) => p.hud_state.clone(),
        _ => panic!("not playing"),
    }
}

/// T09-891: the option "View bobbing" is in force in the running level, on as on the original's page.
#[test]
fn the_view_leans_sideways_as_the_option_says() {
    let lean = |on: Option<bool>| {
        let mut a = app();
        if let Some(on) = on {
            a.game.gameplay.view_bobbing = on;
        }
        a.start_level = Some(TEST_ROOM_ID.to_string());
        until_playing(&mut a);
        run_script(&mut a, [key(KeyCode::D, true)]);
        for index in 1..30 {
            let delta = Duration::from_secs_f64(1.0 / 60.0);
            a.frame(&FrameInfo { index, delta });
        }
        session(&a).rendered_camera(16.0 / 9.0).right().y.abs()
    };
    assert!(lean(None) > 0.005 && lean(Some(true)) > 0.005);
    assert!(lean(Some(false)) < 1.0e-5);
}

/// T09-892: a player with a thing in his hands has no crosshair, as he has no weapon to aim.
#[test]
fn the_crosshair_goes_while_the_player_carries_a_thing() {
    use ss2_core::math::Vec3;
    use ss2_sim::{Record, RecordValue, Transform};
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    assert!(hud_state(&a).crosshair.is_some());
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing");
    };
    let at = playing.session.feet() + Vec3::new(0.0, 1.0, -2.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(7, "SPropEntity")
    }
    .member(
        "SPropEntity",
        "200",
        RecordValue::File("Models/Box.mdl".into()),
    );
    let world = playing.session.gameplay_mut();
    let prop = world.spawn_records(&[record]).entities[0].1.unwrap();
    assert!(world.take_prop(prop));
    // Asked at once: the model is not there, and a frame would find that the thing broke in his hands.
    let state = hud_state_of(playing, None, None, false, &a.crosshair);
    assert!(state.crosshair.is_none());
}

/// T09-892: who was talking to the player, or for him, stops as he dies.
#[test]
fn nobody_goes_on_talking_to_a_dead_player() {
    let mut a = app();
    a.sound = AppAudio::new(crate::audio_out::start_headless(None));
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, [ScriptStep::Frame]);
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing");
    };
    let who = ss2_game::entities::Speaker::Netricsa;
    a.sound.say(&mut playing.sounds, who, "Sounds/Line.ogg");
    assert!(AppAudio::has_a_line(&playing.sounds));
    playing.session.hurt_by_world(10_000.0);
    assert!(!playing.session.vitals().is_alive());
    let frame = FrameInfo {
        index: 9,
        delta: Duration::from_secs_f64(1.0 / 60.0),
    };
    a.frame(&frame);
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("not playing");
    };
    assert!(!AppAudio::has_a_line(&playing.sounds));
}

/// T09-006, T10-003: the HUD is fed the player's own health, armour, lives and score while playing,
/// even headless (no window, no renderer): `App::advance` reads them, drawing is the renderer's.
#[test]
fn the_hud_is_fed_health_armor_lives_and_score_while_playing() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    assert_eq!(
        session(&a).health(),
        100.0,
        "the test room grants no chapter info"
    );
    let state = hud_state(&a);
    assert!(state.visible, "no cutscene plays");
    assert_eq!(state.health, 100.0);
    assert_eq!(state.armor, 0.0);
    // T09-054: the single-player default, `sgp_ctMaxLives`, is 3 (`ss2_game::rules` module docs).
    assert_eq!(state.lives, Some(3));
    // T09-050: a fresh session's score is 0.
    assert_eq!(state.score, Some(0));
    assert!(state.crosshair.is_some(), "an alive player has a crosshair");
    assert!(
        state.ammo.is_none(),
        "no game data: no weapon, no ammunition"
    );
}

/// T09-291: with the option off (the default) no radar is fed to the HUD; with a place chosen it is, and a hostile
/// puppet ahead of the player is a mark in the upper half of the dial.
#[test]
fn the_radar_reaches_the_hud_only_when_the_option_places_it() {
    use ss2_sim::{Record, RecordValue, Transform};
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    if let Some(Phase::Playing(p)) = &mut a.phase {
        let at = p.session.feet() + p.session.camera().forward() * 6.0;
        let record = Record {
            placement: Some(Transform::from_translation([at.x, at.y, at.z])),
            ..Record::new(100, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
        p.session.gameplay_mut().spawn_records(&[record]);
    }
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    assert!(a.hud.radar().is_none(), "off unless chosen");

    a.game.gameplay.puppet_radar = ss2_game::radar::RadarPlace::RightTop;
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    let shown = a.hud.radar().expect("the radar is on");
    assert_eq!(shown.corner, (560.0, 45.0));
    assert_eq!(shown.dots.len(), 1, "{:?}", shown.dots);
    let (x, y) = shown.dots[0].at;
    assert!(x.abs() < 0.01 && y < -0.01, "ahead is up: {x} {y}");
}

/// T09-050, T10-003: a session's own score reaches the HUD's values.
#[test]
fn the_hud_s_score_follows_the_session_s_real_score() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    if let Some(Phase::Playing(playing)) = &mut a.phase {
        playing.session.game_mode_mut().add_score(1_234);
    }
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    assert_eq!(hud_state(&a).score, Some(1_234));
}

#[test]
fn scroll_switch_request_maps_up_to_next_down_to_previous_and_zero_to_nothing() {
    assert_eq!(scroll_switch_request(1), Some(SwitchRequest::Next));
    assert_eq!(scroll_switch_request(-2), Some(SwitchRequest::Previous));
    assert_eq!(scroll_switch_request(0), None);
}

/// T09-036: without game data (the test room) there is no weapon inventory (`Playing::weapons` is
/// `None`, `crate::viewmodel` module docs' own documented fallback), so number keys and the wheel
/// have nothing to switch — but [`App::play_input`] must still route them there (not leak into
/// [`crate::play_input::PlayControls`] as if they were movement/look input, and not crash) while
/// a level plays, exactly where the wheel stops being the level picker's own input.
#[test]
fn digit_keys_and_the_wheel_route_to_weapon_switching_while_playing_without_a_crash() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    assert!(
        matches!(&a.phase, Some(Phase::Playing(p)) if p.weapons.is_none()),
        "no game data: no weapon inventory"
    );
    let start = session(&a).feet();
    run_script(
        &mut a,
        [
            key(KeyCode::Digit1, true),
            key(KeyCode::Digit1, false),
            InputEvent::Scroll { dx: 0.0, dy: 1.0 }.into(),
            InputEvent::Scroll { dx: 0.0, dy: -1.0 }.into(),
            ScriptStep::Frame,
        ],
    );
    assert!(a.is_playing(), "still playing: no panic");
    assert_eq!(session(&a).feet(), start, "neither key moved the walker");
}

/// T09-035: holding fire after switching to the rocket launcher adds a real projectile to the
/// session's own [`PlaySession::projectiles`], which then flies and (within the test room)
/// explodes.
#[test]
fn firing_a_weapon_creates_projectiles_and_eventually_explodes() {
    // Batches of frames, so that the loop does not stop to look at the clock on every frame.
    const FRAME_BATCH: usize = 8;

    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    assert!(
        matches!(&a.phase, Some(Phase::Playing(p)) if p.weapons.is_some()),
        "game data is mounted: there is a weapon inventory"
    );

    // Grant the rocket launcher; `OnlyIfStronger` (the default) desires an immediate switch to
    // it, since it outranks the starting Colt (`ss2_game::weapon_switch::STRENGTH_ORDER`).
    if let Some(Phase::Playing(playing)) = &mut a.phase {
        playing.weapons.as_mut().unwrap().receive_weapon(6);
    }
    let current = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.weapons.as_ref().and_then(PlayerWeapons::current),
        _ => None,
    };
    let until = Instant::now() + Duration::from_secs(20);
    while current(&a) != Some(6) {
        assert!(Instant::now() < until, "the rocket launcher never came up");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }

    // `receive_weapon` grants ownership only: give the launcher rockets so it can fire.
    if let Some(Phase::Playing(playing)) = &mut a.phase {
        playing
            .weapons
            .as_mut()
            .unwrap()
            .ammo_mut()
            .add(ss2_game::weapon_data::AmmoKind::Rockets, 50);
    }

    // Hold fire and watch for a projectile to appear, then for it to explode.
    run_script(
        &mut a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        }
        .into()],
    );
    let until = Instant::now() + Duration::from_secs(20);
    while session(&a).projectiles().is_empty() {
        assert!(Instant::now() < until, "the rocket launcher never fired");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }
    run_script(
        &mut a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: false,
        }
        .into()],
    );

    let until = Instant::now() + Duration::from_secs(20);
    while !session(&a).projectiles().is_empty() {
        assert!(Instant::now() < until, "the rocket never exploded");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }
}

/// T09-039: the same rocket-launcher flow, but watching the debug visuals rather than the
/// projectile itself — a flying rocket is never an impact mark, the explosion leaves one, and it
/// is gone again about 1 s of *sim* time later, not any wall-clock measurement of this test.
///
/// Frames are run in batches of `FRAME_BATCH`, as the sibling test above does. Every frame of a
/// `run_script` call has a delta of 1/60 s (T12-024; the first frame of a call used to have none).
#[test]
fn firing_records_a_projectile_marker_and_its_impact_mark_fades_then_expires() {
    const FRAME_BATCH: usize = 8;

    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    if let Some(Phase::Playing(playing)) = &mut a.phase {
        playing.weapons.as_mut().unwrap().receive_weapon(6);
    }
    let current = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.weapons.as_ref().and_then(PlayerWeapons::current),
        _ => None,
    };
    let until = Instant::now() + Duration::from_secs(20);
    while current(&a) != Some(6) {
        assert!(Instant::now() < until, "the rocket launcher never came up");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }
    // `receive_weapon` only grants ownership (module docs of
    // `ss2_game::weapon_switch::PlayerWeapons::receive_weapon`): without rockets of its own, the
    // launcher is equipped but can never actually fire.
    if let Some(Phase::Playing(playing)) = &mut a.phase {
        playing
            .weapons
            .as_mut()
            .unwrap()
            .ammo_mut()
            .add(ss2_game::weapon_data::AmmoKind::Rockets, 50);
    }

    run_script(
        &mut a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        }
        .into()],
    );
    let until = Instant::now() + Duration::from_secs(20);
    while session(&a).projectiles().is_empty() {
        assert!(Instant::now() < until, "the rocket launcher never fired");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }
    assert!(
        session(&a).impact_marks().is_empty(),
        "a rocket still flying is not an impact"
    );
    // T04-056: its model is drawn, so the cross of a flying projectile is behind the switch too.
    let lines = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.debug_draw.lines().len(),
        _ => panic!("not playing"),
    };
    assert_eq!(lines(&a), 0, "no cross on the rocket without --debug-shots");
    a.debug_shots = true;
    run_script(&mut a, [ScriptStep::Frame]);
    assert_eq!(lines(&a), 3, "--debug-shots marks it");
    a.debug_shots = false;

    run_script(
        &mut a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: false,
        }
        .into()],
    );
    let until = Instant::now() + Duration::from_secs(20);
    while !session(&a).projectiles().is_empty() {
        assert!(Instant::now() < until, "the rocket never exploded");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }
    assert!(
        !session(&a).impact_marks().is_empty(),
        "the explosion itself left a mark"
    );
    // T04-060: the mark is a debug line over everything only with the switch.
    let on_top = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p
            .debug_draw
            .lines()
            .iter()
            .filter(|l| !l.depth_test)
            .count(),
        _ => panic!("not playing"),
    };
    assert_eq!(on_top(&a), 0, "no mark is drawn without --debug-shots");
    a.debug_shots = true;
    run_script(&mut a, [ScriptStep::Frame]);
    assert!(on_top(&a) > 0, "--debug-shots draws the mark");

    // About 1 s of sim time later (60-odd frames of 1/60 s, batched the same way), the mark has
    // faded away.
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 70));
    assert!(
        session(&a).impact_marks().is_empty(),
        "the mark expired after about 1 s of sim time"
    );
}

#[test]
fn the_impact_marks_are_drawn_only_with_the_debug_switch() {
    let mut impacts = ImpactMarks::new();
    impacts.record(ss2_core::math::Vec3::new(1.0, 2.0, 3.0));
    let projectiles = ProjectileWorld::new();
    let mut debug = DebugDraw::new(64, 0);
    debug.overlays_mut().set(DebugCategory::Gameplay, true);
    draw_shot_marks(&mut debug, &projectiles, &impacts, false);
    assert!(debug.lines().is_empty());
    assert!(!app().debug_shots, "the switch is off by default");
    draw_shot_marks(&mut debug, &projectiles, &impacts, true);
    assert_eq!(debug.lines().len(), 3, "one cross");
    assert!(debug.lines().iter().all(|l| !l.depth_test));
}

#[test]
fn escape_pauses_resume_continues_and_quit_to_menu_drops_the_level() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, [key(KeyCode::W, true)]);
    run_script(&mut a, tap(KeyCode::Escape));
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(a.menu.screen(), ScreenId::Pause);
    // Paused: frames do not move the walker, and the held W was let go.
    let paused_at = session(&a).feet();
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 20));
    assert_eq!(session(&a).feet(), paused_at);
    // Resume (the first pause item).
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(a.is_playing());
    let time = session(&a).stats().time;
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 20));
    // (T12-024) Without this, a game in which no time passes would pass the next line as well.
    assert!(session(&a).stats().time > time, "the world runs again");
    assert_eq!(session(&a).feet(), paused_at, "W was released by the pause");
    // Pause again and quit to the menu: the level is gone.
    run_script(&mut a, tap(KeyCode::Escape));
    run_script(
        &mut a,
        [
            // Resume, Save, Load, Options, Restart Chapter, then Quit to Menu.
            tap(KeyCode::ArrowDown),
            tap(KeyCode::ArrowDown),
            tap(KeyCode::ArrowDown),
            tap(KeyCode::ArrowDown),
            tap(KeyCode::ArrowDown),
            tap(KeyCode::Enter),
        ]
        .into_iter()
        .flatten(),
    );
    assert_eq!(a.state.scene, Scene::Menu);
    assert!(a.phase.is_none());
}

/// T08-083: the test room has no chapter chain, so there is nothing to restart, but the pause menu is gone all the same.
#[test]
fn restart_chapter_without_a_chapter_chain_takes_the_mouse_back() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, tap(KeyCode::Escape));
    assert!(!a.cursor_captured.get(), "the pause menu lets the mouse go");
    let _ = a.state.apply(MenuCommand::RestartChapter);
    a.restart_chapter();
    assert!(a.cursor_captured.get());
}

#[test]
fn the_app_going_to_the_background_pauses_the_game_and_the_return_leaves_it_paused() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, [key(KeyCode::W, true)]);
    // The PC's lost focus (another window in front) does not stop the game: it never did.
    run_script(&mut a, [LifecycleEvent::FocusChanged(false).into()]);
    assert!(a.is_playing(), "a lost focus alone holds nothing on a PC");
    run_script(&mut a, [LifecycleEvent::FocusChanged(true).into()]);
    // Android takes the surface away: the surface is lost, then the app suspended.
    run_script(
        &mut a,
        [
            LifecycleEvent::SurfaceLost.into(),
            LifecycleEvent::Suspended.into(),
        ],
    );
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(
        a.menu.screen(),
        ScreenId::Pause,
        "the pause menu holds the game"
    );
    assert!(!a.window_focused, "the sound is off and the movies wait");
    let at = session(&a).feet();
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 10));
    assert_eq!(session(&a).feet(), at, "no step is taken in the background");
    // The way back: the window returns and so does the focus; the player still has to resume.
    run_script(
        &mut a,
        [
            LifecycleEvent::Resumed.into(),
            LifecycleEvent::FocusChanged(true).into(),
        ],
    );
    assert!(a.window_focused);
    assert_eq!(a.menu.screen(), ScreenId::Pause);
    assert!(!a.is_playing());
}

/// T03-155: what plays on the interface's bus stops too as the app leaves the screen, and no frame comes after that to stop it.
#[test]
fn a_movie_and_the_statistics_stop_as_the_app_leaves_the_screen() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.movie = Some(crate::movie_screen::tests::silent_movie());
    let mut end = LevelEnd::new(session(&a), 60, None);
    end.loop_voice = Some(ss2_audio_api::VoiceId(7));
    a.level_end = Some(end);
    a.event(LifecycleEvent::Suspended.into());
    assert!(a.movie.as_ref().unwrap().is_held());
    assert_eq!(a.level_end.as_ref().unwrap().loop_voice, None);
    a.event(LifecycleEvent::Resumed.into());
    a.event(LifecycleEvent::FocusChanged(true).into());
    assert!(!a.movie.as_ref().unwrap().is_held());
}

/// T03-127: a phone may close an app in the background at any moment, so the game is saved as it goes there, beside the
/// automatic save of the level's start, and "Continue" goes on from it.
#[test]
fn the_app_going_to_the_background_saves_the_game() {
    let (mut a, dir) = playing_with_saves("left-off");
    crate::save_writer::flush();
    let started = std::fs::read(dir.join(saves::AUTO_SAVE)).expect("saved as the level starts");
    let left = dir.join(saves::LEFT_OFF_SAVE);
    let _ = std::fs::remove_file(&left);
    let leave = |a: &mut App| {
        run_script(
            a,
            [
                LifecycleEvent::SurfaceLost.into(),
                LifecycleEvent::Suspended.into(),
            ],
        );
        crate::save_writer::flush();
    };
    let come_back = |a: &mut App| {
        run_script(
            a,
            [
                LifecycleEvent::Resumed.into(),
                LifecycleEvent::FocusChanged(true).into(),
            ],
        );
    };
    let health = |a: &mut App, health: f32| {
        let Some(Phase::Playing(p)) = &mut a.phase else {
            panic!("a level is played");
        };
        p.session.set_vitals(health, 0.0);
    };

    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 30));
    health(&mut a, 73.0);
    leave(&mut a);
    let first = std::fs::read(&left).expect("the game is saved on the way out");
    assert_eq!(
        std::fs::read(dir.join(saves::AUTO_SAVE)).unwrap(),
        started,
        "the start of the level is still there"
    );

    // From the pause menu, where the way back leads, it is saved as well.
    come_back(&mut a);
    health(&mut a, 41.0);
    leave(&mut a);
    assert_ne!(std::fs::read(&left).unwrap(), first);
    come_back(&mut a);

    // With the player dead there is nothing to come back to: the save before that stays.
    let alive = std::fs::read(&left).unwrap();
    if let Some(Phase::Playing(p)) = &mut a.phase {
        p.session.hurt_by_world(1.0e6);
    }
    assert!(!session(&a).vitals().is_alive());
    leave(&mut a);
    assert_eq!(std::fs::read(&left).unwrap(), alive);

    // Android closed the app: a new one goes on where the player left.
    let mut again = app();
    again.save_dir = Some(dir.clone());
    again.continue_game();
    until_playing(&mut again);
    assert_eq!(session(&again).health(), 41.0);

    // T09-269: a finished campaign has nothing to continue.
    again.finish_campaign();
    assert!(!left.exists() && !dir.join(saves::AUTO_SAVE).exists());
    // And on the main menu there is no game to save.
    leave(&mut again);
    assert!(!left.exists());
    drop_saves(&dir);
}

#[test]
fn only_the_background_and_on_a_phone_a_lost_focus_hold_the_game() {
    assert!(pauses_the_game(&LifecycleEvent::Suspended, false));
    assert!(pauses_the_game(&LifecycleEvent::Suspended, true));
    assert!(pauses_the_game(&LifecycleEvent::FocusChanged(false), true));
    assert!(!pauses_the_game(
        &LifecycleEvent::FocusChanged(false),
        false
    ));
    assert!(!pauses_the_game(&LifecycleEvent::FocusChanged(true), true));
    assert!(!pauses_the_game(&LifecycleEvent::Resumed, true));
}

/// Spend every life the session starts with through the real rules
/// (`SinglePlayerCampaign::on_player_death`, `ss2_game::rules::GameMode`) — the same path a fatal
/// hit takes (`ss2_game::play::PlaySession::update`) — without needing a real enemy attack, and
/// returns the number of lives that were spent.
pub(super) fn force_game_over(a: &mut App) -> u32 {
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing");
    };
    let max_lives = playing.session.game_mode().rules().max_lives();
    // Every life buys a respawn; the death after the last one is the game over (T09-571).
    for _ in 0..=max_lives {
        playing.session.game_mode_mut().on_player_death();
    }
    assert!(
        playing.session.game_over(),
        "every life spent is a game over"
    );
    max_lives
}

/// T10-151: the "Lives" option is what a new game starts with, not only what a "Continue playing" gives.
#[test]
fn a_new_game_starts_with_the_lives_of_the_options() {
    let mut a = app();
    a.game.rules.max_lives = 9;
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    assert_eq!(session(&a).game_mode().lives_left(), Some(9));
}

/// T09-054, T10-044: once `PlaySession::game_over()` is true the world goes on under "Game over";
/// Esc then shows the game-over screen instead of auto-continuing (the old stopgap), and the scene
/// stops advancing the session.
#[test]
fn game_over_shows_its_screen_on_esc_instead_of_auto_continuing() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    force_game_over(&mut a);

    run_script(&mut a, [ScriptStep::Frame]);
    assert_eq!(a.state.scene, Scene::Playing, "the message is the world's");
    assert!(session(&a).game_over(), "still over: not auto-continued");

    run_script(&mut a, tap(KeyCode::Escape));
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(a.menu.screen(), ScreenId::GameOver);
    assert!(!a.is_playing());

    // Frames no longer advance the session (same as while paused): it stays over.
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 5));
    assert!(session(&a).game_over());
}

/// T09-054: "Continue Playing" (the game-over screen's first item) respawns the very same session,
/// without lives and with the statistics frozen (T09-802, `PlaySession::continue_after_game_over`).
#[test]
fn continue_playing_resumes_the_same_session_without_lives() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    force_game_over(&mut a);
    run_script(&mut a, [ScriptStep::Frame]);
    run_script(&mut a, tap(KeyCode::Escape));
    assert_eq!(a.menu.screen(), ScreenId::GameOver);

    run_script(&mut a, tap(KeyCode::Enter)); // "Continue Playing"
    assert!(a.menu.question().is_some(), "the score would be frozen");
    run_script(&mut a, tap(KeyCode::ArrowLeft));
    run_script(&mut a, tap(KeyCode::Enter)); // "Yes"
    assert!(a.is_playing());
    assert_eq!(a.state.scene, Scene::Playing);
    assert!(!session(&a).game_over());
    assert_eq!(session(&a).game_mode().lives_left(), Some(0));
    assert!(session(&a).game_mode().frozen_at().is_some());
    assert_eq!(session(&a).health(), 100.0, "respawned at the start values");
}

/// T09-054: "Restart Level" (the game-over screen's second item) builds a fresh `PlaySession` of
/// the same level (boot type 5): full health and lives, and the old session's game-over state is
/// gone, not merely cleared on the same session.
#[test]
fn restart_level_builds_a_fresh_session() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    let name_before = match &a.phase {
        Some(Phase::Playing(p)) => p.name.clone(),
        _ => panic!("not playing"),
    };
    let max_lives = force_game_over(&mut a);
    run_script(&mut a, [ScriptStep::Frame]);
    run_script(&mut a, tap(KeyCode::Escape));
    assert_eq!(a.menu.screen(), ScreenId::GameOver);

    run_script(
        &mut a,
        [tap(KeyCode::ArrowDown), tap(KeyCode::Enter)]
            .into_iter()
            .flatten(),
    ); // "Restart Level": T09-912: asks first; "yes" (left of "no"), and the level loads again (T02-021)
    assert!(a.menu.question().is_some(), "it asks first");
    run_script(
        &mut a,
        [tap(KeyCode::ArrowLeft), tap(KeyCode::Enter)]
            .into_iter()
            .flatten(),
    );
    until_playing(&mut a);
    assert_eq!(a.state.scene, Scene::Playing);
    assert!(!session(&a).game_over(), "a fresh session is never over");
    assert_eq!(session(&a).game_mode().lives_left(), Some(max_lives));
    assert_eq!(session(&a).health(), 100.0);
    match &a.phase {
        Some(Phase::Playing(p)) => assert_eq!(p.name, name_before, "the same level"),
        _ => panic!("not playing"),
    }
}

#[test]
fn l_switches_to_flying_and_the_gamepad_start_button_pauses() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(
        &mut a,
        tap(KeyCode::L).into_iter().chain([ScriptStep::Frame]),
    );
    assert_eq!(session(&a).mode(), Mode::Fly);
    let mut steps = vec![key(KeyCode::Space, true)];
    steps.extend(std::iter::repeat_n(ScriptStep::Frame, 30));
    run_script(&mut a, steps);
    assert!(session(&a).camera().position.y > 3.0, "flew up");
    run_script(
        &mut a,
        [InputEvent::GamepadButton {
            pad: GamepadId(0),
            button: GamepadButton::Start,
            pressed: true,
        }
        .into()],
    );
    assert_eq!(a.state.scene, Scene::Menu);
}

#[test]
fn escape_while_loading_goes_back_to_the_picker() {
    let mut a = app();
    run_script(&mut a, tap(KeyCode::Enter));
    run_script(&mut a, tap(KeyCode::Enter));
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
    run_script(&mut a, tap(KeyCode::Escape));
    assert!(matches!(a.phase, Some(Phase::Picking(_))));
}

#[test]
fn quit_from_the_main_menu_exits() {
    let mut a = app();
    let report = run_script(
        &mut a,
        [
            key(KeyCode::ArrowDown, true),
            key(KeyCode::ArrowDown, true),
            key(KeyCode::ArrowDown, true),
            key(KeyCode::ArrowDown, true),
            key(KeyCode::Enter, true),
            ScriptStep::Frame,
        ],
    );
    assert!(report.exited);
}

#[test]
fn the_gamepad_navigates_menus_with_a_held_stick_that_repeats() {
    let mut a = app();
    let start = a.menu.focused();
    let pad = GamepadId(0);
    run_script(
        &mut a,
        [
            InputEvent::GamepadAxis {
                pad,
                axis: GamepadAxis::LeftStickY,
                value: -1.0,
            }
            .into(),
            ScriptStep::Frame,
        ],
    );
    assert_ne!(a.menu.focused(), start, "the stick moved the focus down");
    let after_one = a.menu.focused();
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 30));
    assert_ne!(a.menu.focused(), after_one, "held, it repeats");
    let mut b = app();
    run_script(
        &mut b,
        [InputEvent::GamepadButton {
            pad,
            button: GamepadButton::South,
            pressed: true,
        }
        .into()],
    );
    assert!(
        matches!(b.phase, Some(Phase::Picking(_))),
        "South activates New Game"
    );
}

#[test]
fn smoke_frames_exit_after_the_count() {
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        Some(3),
        Levels::new(None),
    );
    let report = run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 10));
    assert_eq!((report.frames, report.exited), (3, true));
}

#[test]
fn f12_without_a_screenshot_folder_does_nothing() {
    let mut a = app();
    run_script(&mut a, [key(KeyCode::F12, true), ScriptStep::Frame]);
    assert!(!a.capture_pending);
    assert_eq!(a.state.scene, Scene::Menu);
}

/// The first-run wizard in the window, with the real host (discovery on a fake machine, the real install check on a real folder,
/// the choice saved in a real file): keys, typed text, the workers, then the menu with the new levels.
#[test]
fn the_wizard_shows_first_takes_a_typed_folder_and_then_opens_the_menu() {
    use crate::data_location::{Host, store_path};
    use crate::wizard_scene::{Answerer, Opener};
    use ss2_ui::data_wizard::{DataWizard, WizardView};
    use std::sync::Mutex;

    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("Serious Sam 2 (copy)");
    std::fs::create_dir_all(&install).unwrap();
    for name in [
        "All_PC_01.gro",
        "All_PC_02.gro",
        "All_PC_03.gro",
        "Movies_PC_01.gro",
        "Movies_PC_02.gro",
        "Patch_02_068.gro",
        "Patch_02_080_210639.gro",
        "Patch_02_090_593613.gro",
        "Patch_02_100_800000.gro",
    ] {
        let bytes = ss2_testkit::fixtures::ZipBuilder::new()
            .add("a.txt", b"x".to_vec())
            .finish()
            .unwrap();
        std::fs::write(install.join(name), bytes).unwrap();
    }
    let store = store_path(&tmp.path().join("config"));
    // Nothing to find on this machine: the player types the path.
    let env = Arc::new(ss2_vfs::FakeEnvironment::new(ss2_vfs::Os::current()));
    let host_store = store.clone();
    let answerer: Answerer =
        Arc::new(move |command| Host::new(&*env, host_store.clone(), 42).answer(command));
    let opened = Arc::new(Mutex::new(None));
    let o = opened.clone();
    let opener: Opener = Arc::new(move |dir: &Path| {
        *o.lock().unwrap() = Some(dir.to_path_buf());
        Levels::new(None)
    });
    let mut a = app();
    a.wizard = Some(WizardScene::new(DataWizard::new(None), answerer, opener));
    a.start_level = Some(TEST_ROOM_ID.to_string());

    let view = |a: &App| a.wizard.as_ref().map(|w| w.wizard().view());
    let frames_until = |a: &mut App, done: &dyn Fn(&App) -> bool| {
        let until = Instant::now() + Duration::from_secs(20);
        while !done(a) {
            assert!(Instant::now() < until, "the wizard's worker never answered");
            run_script(a, [ScriptStep::Frame]);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    frames_until(&mut a, &|a| view(a) == Some(WizardView::Candidates));
    assert!(a.phase.is_none(), "--level waits for the wizard");
    // Nothing found: the first row is "Enter a folder path". Space opens it, and its space is not typed.
    let path = install.display().to_string();
    let mut steps: Vec<ScriptStep> = vec![
        key(KeyCode::Space, true),
        InputEvent::Text(" ".into()).into(),
    ];
    // The S key while the field has the focus does not move the focus as it does in the menus (its text would be typed).
    steps.push(key(KeyCode::S, true));
    for ch in path.chars() {
        steps.push(InputEvent::Text(ch.to_string()).into());
    }
    steps.push(key(KeyCode::Enter, true));
    run_script(&mut a, steps);
    assert_eq!(view(&a), Some(WizardView::Validating));
    frames_until(&mut a, &|a| view(a) == Some(WizardView::Result));
    run_script(&mut a, tap(KeyCode::Enter)); // Use this folder
    frames_until(&mut a, &|a| a.wizard.is_none());
    assert_eq!(opened.lock().unwrap().as_deref(), Some(install.as_path()));
    match ss2_vfs::load_choice(&store) {
        ss2_vfs::LoadedChoice::Found(choice) => assert_eq!(choice.dir, install),
        other => panic!("the choice was not saved: {other:?}"),
    }
    // --level starts in the frame that closed the wizard.
    assert!(matches!(
        a.phase,
        Some(Phase::Loading(_) | Phase::Playing(_))
    ));
    assert_eq!(a.state.scene, Scene::Playing);
}

#[test]
fn quitting_the_wizard_closes_the_window() {
    use crate::data_location::Answer;
    use crate::wizard_scene::{Answerer, Opener};
    use ss2_ui::data_wizard::DataWizard;

    let answerer: Answerer = Arc::new(|_| Answer::Candidates(Vec::new()));
    let opener: Opener = Arc::new(|_| Levels::new(None));
    let mut a = app();
    a.wizard = Some(WizardScene::new(DataWizard::new(None), answerer, opener));
    let until = Instant::now() + Duration::from_secs(10);
    while a.wizard.as_ref().is_some_and(WizardScene::busy) {
        assert!(Instant::now() < until);
        run_script(&mut a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(2));
    }
    let report = run_script(
        &mut a,
        [
            tap(KeyCode::Escape),
            tap(KeyCode::Escape),
            [ScriptStep::Frame, ScriptStep::Frame],
        ]
        .into_iter()
        .flatten(),
    );
    assert!(report.exited);
}

/// A wizard scene with canned answers: one install found at `dir`, usable, remembered; opening it records the folder.
fn canned_scene(
    wizard: ss2_ui::data_wizard::DataWizard,
    dir: &Path,
    opened: &Arc<std::sync::Mutex<Vec<PathBuf>>>,
) -> WizardScene {
    use crate::data_location::Answer;
    use crate::wizard_scene::{Answerer, Opener};
    use ss2_ui::data_wizard::{WizardCandidate, WizardCommand, WizardReport};

    let found = dir.to_path_buf();
    let answerer: Answerer = Arc::new(move |command| match command {
        WizardCommand::Search => Answer::Candidates(vec![WizardCandidate {
            dir: found.clone(),
            detail: "Steam library - patch 2.100".into(),
        }]),
        WizardCommand::Validate(dir) => Answer::Report(WizardReport {
            dir,
            usable: true,
            warnings: 0,
            headline: "Serious Sam 2 found".into(),
            lines: Vec::new(),
        }),
        WizardCommand::Accept(dir) => Answer::Chosen {
            dir,
            save_error: None,
        },
        WizardCommand::Quit => Answer::Quit,
    });
    let o = opened.clone();
    let opener: Opener = Arc::new(move |dir: &Path| {
        o.lock().unwrap().push(dir.to_path_buf());
        Levels::new(None)
    });
    WizardScene::new(wizard, answerer, opener)
}

/// Frames until the wizard's worker is idle.
fn settle_wizard(a: &mut App) {
    let until = Instant::now() + Duration::from_secs(10);
    while a.wizard.as_ref().is_some_and(WizardScene::busy) {
        assert!(Instant::now() < until, "the wizard's worker never answered");
        run_script(a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(2));
    }
    run_script(a, [ScriptStep::Frame]);
}

/// An app whose "Choose Game Folder..." opens a canned wizard that finds `dir`.
pub(super) fn app_choosing(dir: &Path, opened: &Arc<std::sync::Mutex<Vec<PathBuf>>>) -> App {
    let mut a = app();
    let (dir, opened) = (dir.to_path_buf(), opened.clone());
    a.choose_folder = Some(Box::new(move || {
        canned_scene(crate::wizard_scene::from_menu(), &dir, &opened)
    }));
    a
}

/// Main menu: New Game, Options, Choose Game Folder...
fn choose_game_folder_steps() -> impl Iterator<Item = ScriptStep> {
    [
        tap(KeyCode::ArrowDown),
        tap(KeyCode::ArrowDown),
        tap(KeyCode::Enter),
    ]
    .into_iter()
    .flatten()
}

#[test]
fn choose_game_folder_reopens_the_wizard_and_the_new_folder_refreshes_the_levels() {
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let new_dir = PathBuf::from("D:/Other/Serious Sam 2");
    let mut a = app_choosing(&new_dir, &opened);
    let before = Arc::as_ptr(&a.levels);
    run_script(&mut a, choose_game_folder_steps());
    assert!(a.wizard.is_some(), "the menu entry shows the wizard");
    assert!(a.wizard_from_menu);
    assert_eq!(a.state.scene, Scene::Menu);
    let wizard = |a: &App| a.wizard.as_ref().unwrap().wizard().clone();
    assert_eq!(wizard(&a).quit_label(), "Back to Menu");
    settle_wizard(&mut a);
    run_script(&mut a, tap(KeyCode::Enter)); // the found folder: check it
    settle_wizard(&mut a);
    run_script(&mut a, tap(KeyCode::Enter)); // Use this folder
    let until = Instant::now() + Duration::from_secs(10);
    while a.wizard.is_some() {
        assert!(Instant::now() < until, "the folder was never opened");
        run_script(&mut a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(*opened.lock().unwrap(), [new_dir]);
    assert_ne!(Arc::as_ptr(&a.levels), before, "the levels were replaced");
    assert!(!a.wizard_from_menu);
    assert_eq!(a.menu.screen(), ScreenId::Main);
    // New Game offers the new folder's levels.
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(matches!(a.phase, Some(Phase::Picking(_))));
}

#[test]
fn back_to_menu_from_the_reopened_wizard_keeps_the_levels_and_the_window() {
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut a = app_choosing(Path::new("D:/Other"), &opened);
    let before = Arc::as_ptr(&a.levels);
    run_script(&mut a, choose_game_folder_steps());
    settle_wizard(&mut a);
    // The first Escape points at "Back to Menu", the second takes it.
    let report = run_script(
        &mut a,
        [
            tap(KeyCode::Escape),
            tap(KeyCode::Escape),
            [ScriptStep::Frame, ScriptStep::Frame],
        ]
        .into_iter()
        .flatten(),
    );
    assert!(
        !report.exited,
        "quitting the reopened wizard does not leave"
    );
    assert!(a.wizard.is_none());
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(a.menu.screen(), ScreenId::Main);
    assert_eq!(Arc::as_ptr(&a.levels), before);
    assert!(opened.lock().unwrap().is_empty());
    // The menu works again: the entry opens the wizard a second time.
    run_script(&mut a, choose_game_folder_steps());
    assert!(a.wizard.is_some());
}

#[test]
fn without_a_configuration_folder_the_entry_does_nothing() {
    let mut a = app();
    run_script(&mut a, choose_game_folder_steps());
    assert!(a.wizard.is_none());
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(a.menu.screen(), ScreenId::Main);
}

#[test]
fn ctrl_v_pastes_the_clipboard_into_the_path_field_at_the_cursor_without_new_lines() {
    use ss2_platform_api::MockClipboard;
    use ss2_ui::data_wizard::{DataWizard, WizardView};

    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut a = app();
    a.wizard = Some(canned_scene(
        DataWizard::new(None),
        Path::new("D:/x"),
        &opened,
    ));
    a.wizard_keys = WizardKeys::new(Box::new(MockClipboard::with_text(
        "Games\\Serious Sam 2\r\n",
    )));
    settle_wizard(&mut a);
    // One folder found, then "Enter a folder path".
    run_script(&mut a, tap(KeyCode::ArrowDown));
    run_script(&mut a, tap(KeyCode::Enter));
    let field = |a: &App| {
        let w = a.wizard.as_ref().unwrap().wizard();
        assert_eq!(w.view(), WizardView::Manual);
        (w.field().text().to_owned(), w.field().cursor())
    };
    // Type "C:\!", step back before the "!", paste.
    let mut steps: Vec<ScriptStep> = ["C", ":", "\\", "!"]
        .iter()
        .map(|t| InputEvent::Text((*t).into()).into())
        .collect();
    steps.extend(tap(KeyCode::ArrowLeft));
    steps.push(key(KeyCode::ControlLeft, true));
    steps.push(key(KeyCode::V, true));
    steps.push(InputEvent::Text("\u{16}".into()).into());
    steps.push(key(KeyCode::V, false));
    steps.push(key(KeyCode::ControlLeft, false));
    run_script(&mut a, steps);
    assert_eq!(
        field(&a),
        ("C:\\Games\\Serious Sam 2!".to_owned(), 22),
        "inserted at the cursor, the new line left out, the cursor after it"
    );
}

// ---- level textures (roadmap T02-021) ---------------------------------------------------------------------

/// The level's texels are on the CPU only until the first upload; when the GPU drops the world (a device rebuild,
/// here `clear_world`), the next frame reads them again and the level is on the GPU again.
#[test]
fn a_level_drops_its_texels_once_uploaded_and_reads_them_again_for_a_new_gpu_world() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let renderer = match ss2_render::Renderer::new_offscreen((64, 64)) {
        Ok(r) => r,
        Err(ss2_render::RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    a.renderer = Some(renderer);
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    let held = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => (p.textures.len(), p.uploaded),
        _ => panic!("not playing"),
    };
    let room_textures = ss2_world::scene::LevelScene::test_room().textures.len();
    // The frame that entered the level drew it.
    a.redraw();
    let generation = a.renderer.as_ref().unwrap().world_generation();
    assert_eq!(held(&a), (0, Some(generation)), "dropped once on the GPU");
    a.renderer.as_mut().unwrap().clear_world();
    a.redraw();
    while a.entering() {
        a.redraw();
    }
    let rebuilt = a.renderer.as_ref().unwrap().world_generation();
    assert_ne!(rebuilt, generation);
    assert_eq!(held(&a), (0, Some(rebuilt)), "read again and uploaded");
    let Some(Phase::Playing(p)) = &a.phase else {
        panic!("not playing")
    };
    let report = p.world.as_ref().unwrap().report;
    assert_eq!(report.textures + report.textures_replaced, room_textures);
}

/// T03-095: while the level goes to the GPU the world stands, the loading screen is up and every frame ends soon.
#[test]
fn a_level_is_entered_in_steps_with_the_world_standing() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let Ok(renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
        return;
    };
    a.renderer = Some(renderer);
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.renderer.as_mut().unwrap().clear_world();
    // More to upload than one frame's share: each texture is another one, so none is known already.
    let Some(Phase::Playing(p)) = &mut a.phase else {
        panic!("not playing")
    };
    let entry = entry::Entry::start(
        a.renderer.as_mut().unwrap(),
        p,
        ss2_world::scene::LevelScene::test_room().textures,
        None,
    )
    .unwrap();
    p.entry = Some(entry);
    assert!(a.entering());
    let feet = session(&a).feet();
    run_script(&mut a, [key(KeyCode::W, true)]);
    let before = match &a.phase {
        Some(Phase::Playing(p)) => p.animation_time,
        _ => panic!("not playing"),
    };
    a.advance(0.5);
    let Some(Phase::Playing(p)) = &a.phase else {
        panic!("not playing")
    };
    assert_eq!(p.animation_time, before, "the level's clock stands");
    assert_eq!(p.session.feet(), feet);
    // T10-212: the quick save key does nothing here: it put the level's first moment over the player's own save.
    let dir = std::env::temp_dir().join(format!("ss2rs-test-entry-save-{}", std::process::id()));
    a.save_dir = Some(dir.clone());
    a.quick_save();
    crate::save_writer::flush();
    assert!(!dir.exists(), "saved behind the loading screen");
    a.save_dir = None;
    let Some(Phase::Playing(p)) = &a.phase else {
        panic!("not playing")
    };
    let share = p.entry.as_ref().unwrap().displayed();
    assert!((entry::READING_SHARE..=1.0).contains(&share), "{share}");
    until_playing(&mut a);
    a.advance(0.5);
    assert!(session(&a).feet().z < feet.z, "and then W walks");
}

/// T03-046: the first two pictures of a level are drawn under the loading screen, which goes only then.
#[test]
fn a_levels_first_pictures_are_drawn_under_the_loading_screen() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let Ok(renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
        return;
    };
    a.renderer = Some(renderer);
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    assert_eq!(
        a.covered, 1,
        "the picture that ended the entry was the first"
    );
    assert!(a.loading_screen.is_up());
    a.redraw();
    assert_eq!(a.covered, 0);
    assert!(a.loading_screen.is_up());
    a.redraw();
    assert!(!a.loading_screen.is_up(), "and now the level is seen");
}

/// T10-046: a level loaded from the menu waits for a key; a loaded game does not.
#[test]
fn a_level_that_is_ready_waits_for_a_key_and_the_key_does_nothing_else() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let Ok(renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
        return;
    };
    a.renderer = Some(renderer);
    a.asks_key = true;
    a.start_level = Some(TEST_ROOM_ID.to_string());
    let until = Instant::now() + Duration::from_secs(20);
    while a.start_key != entry::StartKey::Asked {
        assert!(Instant::now() < until, "it never asked");
        // A key before the level is ready starts nothing.
        run_script(&mut a, tap(KeyCode::Space));
        run_script(&mut a, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..5 {
        run_script(&mut a, [ScriptStep::Frame]);
    }
    assert!(a.entering(), "it waits");
    let feet = session(&a).feet();
    run_script(&mut a, [key(KeyCode::W, true)]);
    until_playing(&mut a);
    a.advance(0.5);
    let now = session(&a).feet();
    assert!((now.z - feet.z).abs() < 0.01, "W was for the screen: {now}");
    assert_eq!(a.start_key, entry::StartKey::Off);
}

// ---- render scale / dynamic resolution (roadmap T04-020b) ------------------------------------------------

#[test]
fn a_default_tier_is_picked_from_the_adapter_and_fed_to_the_renderer_as_the_render_scale() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let renderer = match ss2_render::Renderer::new_offscreen((64, 64)) {
        Ok(r) => r,
        Err(ss2_render::RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    // `window_ready` is what would normally do this (a real window is needed to call it, so this test does
    // the same two steps by hand): pick a tier from the adapter the renderer turned out to use, and apply its
    // render scale to the renderer right away.
    a.quality = QualitySettings::preset(renderer.report().default_quality_tier());
    a.renderer = Some(renderer);
    a.renderer
        .as_mut()
        .unwrap()
        .set_render_scale(a.quality.render_scale);
    assert_eq!(
        a.renderer.as_ref().unwrap().render_scale(),
        a.quality.render_scale,
        "the renderer starts at the chosen tier's render scale"
    );
}

#[test]
fn a_long_real_frame_lowers_the_renderer_s_render_scale_through_dynamic_resolution() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let renderer = match ss2_render::Renderer::new_offscreen((64, 64)) {
        Ok(r) => r,
        Err(ss2_render::RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    a.renderer = Some(renderer);
    a.state.scene = Scene::Playing;
    a.quality = QualitySettings {
        dynamic_resolution: true,
        render_scale: 1.0,
        ..QualitySettings::default()
    };
    // One frame is enough to decide with a window of 1 and a low target: `App::frame` must feed it the real
    // `FrameInfo::delta` below, not a fixed step, for this to see the 50 ms frame at all.
    a.dynres = DynamicResolution::new(
        DynamicResolutionConfig {
            target_ms: 10.0,
            window: 1,
            up_after: 1,
            down_threshold: 1.0,
            up_threshold: 0.5,
            ..DynamicResolutionConfig::default()
        },
        1.0,
    )
    .unwrap();
    assert_eq!(a.renderer.as_ref().unwrap().render_scale(), 1.0);
    // T04-151: a device that times its passes is steered by the GPU's time, which has not come back for a first frame, so the
    // wall-clock time stands for nothing there; one that cannot is steered by the wall-clock time.
    let timed = a.renderer.as_mut().unwrap().set_gpu_timing(true);
    // The render itself (there is no window, so it has nowhere to draw) may fail after this and set
    // `a.exit`/`a.failure`; this test only cares what happened to the render scale before that.
    let _ = a.frame(&FrameInfo {
        index: 0,
        delta: Duration::from_millis(50),
    });
    let scale = a.renderer.as_ref().unwrap().render_scale();
    if timed {
        assert_eq!(
            scale, 1.0,
            "no GPU times yet: a long wall-clock frame says nothing"
        );
    } else {
        assert!(
            scale < 1.0,
            "a 50 ms frame against a 10 ms target steps the scale down"
        );
    }
}

#[test]
fn with_dynamic_resolution_off_the_renderer_follows_the_quality_setting_s_render_scale_exactly() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    let renderer = match ss2_render::Renderer::new_offscreen((64, 64)) {
        Ok(r) => r,
        Err(ss2_render::RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    a.renderer = Some(renderer);
    a.quality = QualitySettings {
        dynamic_resolution: false,
        render_scale: 0.75,
        ..QualitySettings::default()
    };
    let _ = a.frame(&FrameInfo {
        index: 0,
        delta: Duration::from_millis(50),
    });
    assert_eq!(
        a.renderer.as_ref().unwrap().render_scale(),
        0.75,
        "no dynamic resolution: the setting's own render scale is used, whatever the frame time"
    );
}

// ---- T09-015: the weapons the first pass left out, through the whole app -------------------

/// A real-install app on the test room with `weapon` equipped (owned, ammunition given, switched
/// to) and the fire key up. Driven only through the scripted input and `receive_weapon`/ammunition
/// grants, the way the rocket launcher test above does it. `weapon` must be stronger than the Colt
/// the level starts with, so that receiving it switches to it.
fn app_holding(weapon: u16, ammo: Option<(ss2_game::weapon_data::AmmoKind, u32)>) -> App {
    const FRAME_BATCH: usize = 8;
    let dir = ss2_testkit::game_data_dir().expect("checked by the caller");
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    if let Some(Phase::Playing(playing)) = &mut a.phase {
        let weapons = playing.weapons.as_mut().expect("game data: an inventory");
        weapons.receive_weapon(weapon);
    }
    let current = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.weapons.as_ref().and_then(PlayerWeapons::current),
        _ => None,
    };
    let until = Instant::now() + Duration::from_secs(20);
    while current(&a) != Some(weapon) {
        assert!(Instant::now() < until, "weapon {weapon} never came up");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, FRAME_BATCH));
    }
    // Ammunition only counts once the weapon is held (its cap is set when it is equipped), and the
    // bring-up has to be over before the trigger means anything.
    if let (Some(Phase::Playing(playing)), Some((kind, count))) = (&mut a.phase, ammo) {
        playing
            .weapons
            .as_mut()
            .unwrap()
            .ammo_mut()
            .add(kind, count);
    }
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 90));
    a
}

fn fire_key(a: &mut App, pressed: bool) {
    run_script(
        a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
        .into()],
    );
}

/// Run frames, one at a time (the session's list of explosions is the last frame's alone), until
/// the session reports an explosion, returning its direct damage; panics after 20 s of wall time.
fn run_until_explosion(a: &mut App) -> ss2_game::projectile::Explosion {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < until, "nothing exploded");
        run_script(a, [ScriptStep::Frame]);
        if let Some(e) = session(a).last_explosions().first() {
            return *e;
        }
    }
}

/// The zap gun in the app: a tap fires the weak bolt (direct damage 14), a charge held for a
/// second the strong one (80): the discrete power rule through the real weapon machine, the real
/// weapon file and the real projectile file.
#[test]
fn the_zap_gun_fires_a_weak_bolt_when_tapped_and_a_strong_one_when_charged() {
    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(1, None);
    fire_key(&mut a, true);
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    fire_key(&mut a, false);
    let tap = run_until_explosion(&mut a);
    assert_eq!(tap.direct_damage, 14.0, "{tap:?}");

    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(1, None);
    fire_key(&mut a, true);
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 61));
    fire_key(&mut a, false);
    let charged = run_until_explosion(&mut a);
    assert_eq!(charged.direct_damage, 80.0, "{charged:?}");
}

/// The Klodovik gun in the app: one pull of the trigger throws one 600-damage blast, spending one
/// Klodovik. The trigger is let go once it is thrown: held on, the gun would empty itself and the
/// zap gun it falls back to would fire before the first Klodovik goes off.
#[test]
fn the_klodovik_gun_fires_its_blast_and_spends_one_klodovik() {
    use ss2_game::weapon_data::AmmoKind;
    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(9, Some((AmmoKind::Klodovik, 3)));
    let klodoviks = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.weapons.as_ref().unwrap().ammo().count(AmmoKind::Klodovik),
        _ => panic!("not playing"),
    };
    fire_key(&mut a, true);
    let until = Instant::now() + Duration::from_secs(20);
    while klodoviks(&a) == 3 {
        assert!(Instant::now() < until, "nothing thrown");
        run_script(&mut a, [ScriptStep::Frame]);
    }
    fire_key(&mut a, false);
    let e = run_until_explosion(&mut a);
    assert_eq!(e.direct_damage, 600.0, "{e:?}");
    assert_eq!(klodoviks(&a), 2);
}

/// The flamer in the app: holding the trigger sends flames (6 heat damage each) down the room.
#[test]
fn the_flamer_throws_flames_while_the_trigger_is_held() {
    use ss2_game::weapon_data::AmmoKind;
    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(16, Some((AmmoKind::Napalm, 50)));
    fire_key(&mut a, true);
    let e = run_until_explosion(&mut a);
    fire_key(&mut a, false);
    assert_eq!(e.direct_damage, 6.0, "{e:?}");
    assert_eq!(e.damage_type, ss2_game::projectile::DamageType::Heat);
}

/// The Serious Bomb in the app: with three puppets standing in the room, the held trigger throws
/// the bomb, nothing happens for the length of the fuse (about two seconds of simulated time), and
/// then they are all dead and the kills are scored.
#[test]
fn the_serious_bomb_kills_everything_once_its_fuse_runs_out() {
    use ss2_core::math::Vec3;
    use ss2_game::weapon_data::AmmoKind;
    use ss2_sim::{Record, RecordValue, Transform};
    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(11, Some((AmmoKind::SeriousBombs, 1)));
    if let Some(Phase::Playing(p)) = &mut a.phase {
        let eye = p.session.camera().position;
        let records: Vec<Record> = (0..3u32)
            .map(|i| {
                let at = eye + Vec3::new(i as f32 * 2.0, 0.0, -6.0);
                Record {
                    placement: Some(Transform::from_translation([at.x, at.y, at.z])),
                    ..Record::new(100 + i, "SLeggedCharacterEntity")
                }
                .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
                .member("CEntity", "1", RecordValue::Int(i64::from(100 + i)))
                .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
                .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
                .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
                .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
                .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
            })
            .collect();
        let report = p.session.gameplay_mut().spawn_records(&records);
        assert_eq!(report.unknown.len(), 0);
    }
    let alive = |a: &App| session(a).gameplay().puppet_count();
    assert_eq!(alive(&a), 3);
    let time_before = session(&a).stats().time;

    fire_key(&mut a, true);
    // Half a second in, the bomb is thrown and the fuse still burns: everyone is alive.
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 31));
    assert_eq!(alive(&a), 3, "the fuse is still burning");
    fire_key(&mut a, false);
    let until = Instant::now() + Duration::from_secs(20);
    while alive(&a) > 0 {
        assert!(Instant::now() < until, "the bomb never went off");
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 4));
    }
    let fuse = session(&a).stats().time - time_before;
    assert!(
        (1.9..=2.4).contains(&fuse),
        "the bomb went off after {fuse} s of play, the fuse is 2.033 s"
    );
    assert_eq!(session(&a).stats().kills, 3);
}

/// T10-010b: a player who holds the scope loses it with the button; as shipped it stays, as in the original.
#[test]
fn a_held_scope_goes_with_the_button_and_a_toggled_one_stays() {
    use ss2_game::sniper_zoom::ZoomParams;
    use ss2_ui::accessibility::HoldMode;
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    assert_eq!(a.game.accessibility.scope, HoldMode::Toggle);
    for (mode, stays) in [(HoldMode::Toggle, true), (HoldMode::Hold, false)] {
        a.game.accessibility.scope = mode;
        let mut zoom = SniperZoom::new(ZoomParams {
            min_factor: 2.0,
            max_factor: 4.0,
            full_zooming_time: 0.8,
            damage: 1.0,
            zoom_damage: 1.0,
        });
        zoom.toggle();
        let Some(Phase::Playing(p)) = &mut a.phase else {
            panic!("not playing")
        };
        p.sniper_zoom = Some(zoom);
        a.bound_input(Binding::Mouse(MouseButton::Right), false, false, false);
        let Some(Phase::Playing(p)) = &a.phase else {
            panic!("not playing")
        };
        let zoomed = p.sniper_zoom.as_ref().is_some_and(SniperZoom::is_zoomed);
        assert_eq!(zoomed, stays, "{mode:?}");
    }
}

/// The sniper zoom in the app (T09-015): the right mouse button zooms the held sniper rifle in
/// (the main view's field of view falls from its full value to a quarter of it over 0.8 s), the
/// weapon model is hidden, and the next press zooms out again; with any other weapon the button
/// does nothing.
#[test]
fn the_right_mouse_button_zooms_the_sniper_in_and_out() {
    use ss2_game::weapon_data::AmmoKind;
    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(13, Some((AmmoKind::SniperBullets, 5)));
    let fov = |a: &App| match session(a).rendered_camera(16.0 / 9.0).projection {
        ss2_render_api::Projection::Perspective { fov_y, .. } => fov_y,
        other => panic!("not a perspective camera: {other:?}"),
    };
    let right = |pressed| {
        InputEvent::MouseButton {
            button: MouseButton::Right,
            pressed,
        }
        .into()
    };
    let full = fov(&a);
    run_script(&mut a, [right(true), right(false)]);
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    let start = fov(&a);
    assert!(
        (start / full - 0.5).abs() < 0.02,
        "the first step is half: {}",
        start / full
    );
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 61));
    let zoomed = fov(&a);
    assert!(
        (zoomed / full - 0.25).abs() < 0.005,
        "fully zoomed is a quarter: {}",
        zoomed / full
    );
    run_script(&mut a, [right(true), right(false)]);
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    assert!((fov(&a) / full - 1.0).abs() < 1e-4, "zoomed out again");

    // Another weapon has no alternative fire.
    let mut b = app_holding(6, Some((AmmoKind::Rockets, 5)));
    let full = fov(&b);
    run_script(&mut b, [right(true), right(false)]);
    run_script(&mut b, std::iter::repeat_n(ScriptStep::Frame, 10));
    assert_eq!(fov(&b), full);
}

/// The app's own play path on `1_1_jungle`: a health item lies on the ground, the player holds
/// W towards it on foot, and the health goes up. (The jungle places no health item itself: its
/// spawner makes this one, as the level's script would.)
#[test]
fn walking_onto_a_health_item_in_the_jungle_raises_the_health() {
    use ss2_game::entities::GameplayWorld;
    use ss2_game::items::ItemEffect;
    use ss2_game::play::Mode;

    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let vfs = game.shared_vfs();
    let info = game.find("1_1_jungle").expect("the jungle").clone();
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some("1_1_jungle".to_string());
    until_playing(&mut a);
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 4));

    // The spawner that makes a health item, found in a second world spawned from the same bytes
    // (entity ids follow the file).
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing")
    };
    let mut probe = GameplayWorld::new();
    let jungle = vfs.read(&info.wld).expect("the jungle's world");
    let spawners: Vec<_> = probe
        .spawn_level(&jungle)
        .unwrap()
        .entities
        .iter()
        .filter_map(|&(_, id)| id)
        .filter(|&id| {
            let made = probe.trigger_spawner_spawn_one(id);
            made.is_some_and(|made| {
                probe
                    .alive_items()
                    .zip(probe.item_effects())
                    .any(|(i, e)| i.entity == made && matches!(e, ItemEffect::Health { .. }))
            })
        })
        .collect();
    let spawner = *spawners.first().expect("the jungle spawns health");
    let made = playing
        .session
        .gameplay_mut()
        .trigger_spawner_spawn_one(spawner)
        .expect("the spawner makes its item");
    let item = playing
        .session
        .gameplay()
        .alive_items()
        .find(|i| i.entity == made)
        .expect("an item")
        .position;

    // Four metres back from it, against the way the camera faces.
    let forward = playing.session.camera().forward();
    let forward = ss2_core::math::Vec3::new(forward.x, 0.0, forward.z).normalize();
    let start = item - forward * 4.0 + ss2_core::math::Vec3::Y * 0.5;
    playing.session.teleport(start);
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 30));
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing")
    };
    playing.session.set_vitals(40.0, 0.0);
    let present = |a: &App| {
        session(a)
            .gameplay()
            .alive_items()
            .any(|i| i.entity == made)
    };
    assert!(present(&a), "not taken from four metres away");
    assert_eq!(session(&a).mode(), Mode::Walk);

    run_script(&mut a, [key(KeyCode::W, true)]);
    let mut frames = 0;
    while present(&a) && frames < 120 {
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 2));
        frames += 2;
    }
    let s = session(&a);
    println!(
        "item at {item:.2}, picked up with the feet at {:.2} after {frames} frames of walking; health {}",
        s.feet(),
        s.health()
    );
    assert!(!present(&a), "the item was taken");
    assert!(s.health() > 40.0, "health {}", s.health());
    assert_eq!(s.mode(), Mode::Walk, "on foot");
    assert!(
        s.feet().y > item.y - 0.5,
        "on the ground, not under it: {} {item}",
        s.feet()
    );
}

/// T09-115 and T09-277 in the app's own loop: `7_2_City_Part_II` places power-ups 23 m over the
/// ground, each in the claw of one of its mechanic arms. Since the arms' bone hulls collide (T09-277)
/// the claw's four jaws close round the power-up and it stays where the level put it, drawn there,
/// instead of falling through (as it did while the arm was one coarse box). That the items placed in
/// the air otherwise fall is `ss2_game`'s `items` tests (T09-115). **Unverified against the
/// original**: that its claws hold the power-ups is read from where the level puts them (the jaws
/// stand round the item's place), not from a play of the original.
#[test]
fn a_power_up_placed_in_an_arms_claw_stays_there() {
    use ss2_core::math::Vec3;

    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some("7_2_city_part_ii".to_string());
    until_playing(&mut a);
    let placed = Vec3::new(-931.3, -21.2, 214.8);
    let found = session(&a)
        .gameplay()
        .alive_items()
        .find(|i| {
            let d = i.position - placed;
            d.x.abs() < 0.2 && d.z.abs() < 0.2
        })
        .map(|i| i.entity)
        .expect("the level places the power-up");
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 240));
    let item = session(&a)
        .gameplay()
        .alive_items()
        .find(|i| i.entity == found)
        .map(|i| (i.position, i.model_transform.w_axis.truncate()));
    let (item, drawn) = item.expect("still there");
    assert!(
        (item - placed).length() < 0.2,
        "the claw holds it: {item} (placed at {placed})"
    );
    assert!(
        (drawn - item).length() < 1e-3,
        "drawn where it lies: {drawn} {item}"
    );
}

/// T09-145 in the app's own loop: the weapon `1_1_jungle` places on a hanging platform. A Colt
/// shot beside the platform (inside the 15 m box the prop collided with before) leaves it level;
/// a shot into the slab lets it swing down, the weapon falls and the player takes it.
#[test]
fn the_jungle_platform_is_shot_down_in_the_app_s_own_loop_and_its_weapon_taken() {
    use ss2_core::math::Vec3;
    use ss2_game::items::ItemEffect;
    use ss2_game::play::Mode;
    use ss2_physics::geometry::Ray;
    use ss2_physics::query::{ColliderId, QueryFilter, SpatialQuery};

    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some("1_1_jungle".to_string());
    until_playing(&mut a);
    // The jungle starts with the zap gun up (T09-202).
    a.request_weapon_switch(SwitchRequest::Index(12));
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 240));

    let world = session(&a).gameplay();
    let platform = world
        .alive_props()
        .find(|p| p.swing().is_some())
        .expect("the jungle hangs a platform");
    let id = platform.entity;
    let collider = ColliderId(id.to_u64());
    let slab = platform
        .hulls()
        .iter()
        .find(|h| h.hinged)
        .expect("its slab")
        .position;
    let at_start = platform.position;
    let (weapon, effect, lay) = world
        .alive_items()
        .zip(world.item_effects())
        .filter(|(i, _)| {
            let d = i.position - slab;
            d.x.hypot(d.z) < 4.0 && d.y > -1.0 && d.y < 3.0
        })
        .find_map(|(i, e)| match e {
            ItemEffect::Weapon { index, .. } => Some((i.entity, index, i.position)),
            _ => None,
        })
        .expect("a weapon lies on the platform");
    println!("platform at {at_start:.2}, slab centre {slab:.2}, weapon {effect} lies at {lay:.2}");

    // Somewhere on the ground from which a ray to the slab meets the platform first.
    let scene = session(&a).scene().clone();
    let mut physics = ss2_world::collision::build_static(&scene).unwrap();
    physics.set_dynamic(world.colliders());
    let statics = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let eye_height = 1.7;
    let mut stand = None;
    'search: for r in [8.0_f32, 12.0, 16.0, 22.0, 30.0] {
        for k in 0..24 {
            let angle = k as f32 * std::f32::consts::TAU / 24.0;
            let from = slab + Vec3::new(angle.cos() * r, 3.0, angle.sin() * r);
            let Some(floor) =
                physics.raycast(&Ray::new(from, Vec3::NEG_Y).unwrap(), 60.0, &statics)
            else {
                continue;
            };
            let eye = floor.point + Vec3::Y * eye_height;
            let hit = physics.raycast(
                &Ray::new(eye, slab - eye).unwrap(),
                100.0,
                &QueryFilter::default(),
            );
            if floor.normal.y > 0.9 && hit.is_some_and(|h| h.collider == Some(collider)) {
                stand = Some((floor.point, eye));
                break 'search;
            }
        }
    }
    let (feet, eye) = stand.expect("a place to shoot from");
    println!("shooting from feet {feet:.2}");

    // Beside the platform: 5.5 m along its width from the slab's middle, inside the model's box
    // (7.5 m round the prop at this stretch), outside every hull.
    let along = (slab - at_start).cross(Vec3::Y).normalize();
    let beside = [1.0_f32, -1.0]
        .map(|s| slab + along * 5.5 * s)
        .into_iter()
        .find(|&p| {
            (p - at_start).abs().max_element() < 7.5
                && physics
                    .raycast(
                        &Ray::new(eye, p - eye).unwrap(),
                        200.0,
                        &QueryFilter::default(),
                    )
                    .is_none_or(|h| h.collider != Some(collider))
        })
        .expect("a shot beside the platform");
    // One pull of the trigger at `at`; whether a shot left its mark in the world.
    let fire = |a: &mut App, at: Vec3| {
        let Some(Phase::Playing(playing)) = &mut a.phase else {
            panic!("not playing")
        };
        playing.session.teleport(feet);
        playing.session.set_vitals(100.0, 100.0);
        let mut fired = false;
        for pressed in [true, false] {
            let Some(Phase::Playing(playing)) = &mut a.phase else {
                panic!("not playing")
            };
            playing.session.look_at(at);
            run_script(
                a,
                [InputEvent::MouseButton {
                    button: MouseButton::Left,
                    pressed,
                }
                .into()],
            );
            for _ in 0..20 {
                run_script(a, std::iter::repeat_n(ScriptStep::Frame, 2));
                fired |= !session(a).impact_marks().is_empty();
            }
        }
        fired
    };
    // The marks of earlier shots fade first.
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 120));
    assert!(session(&a).impact_marks().is_empty());
    assert!(fire(&mut a, beside), "the Colt fired");
    let swing = |a: &App| *session(a).gameplay().prop(id).unwrap().swing().unwrap();
    println!(
        "after the shot beside it: released {}",
        swing(&a).released()
    );
    assert!(
        !swing(&a).released(),
        "a shot beside the platform passes it"
    );

    for _ in 0..5 {
        if swing(&a).released() {
            break;
        }
        assert!(fire(&mut a, slab), "the Colt fired");
    }
    assert!(swing(&a).released(), "a shot into the slab lets it go");
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 300));
    let swung = swing(&a);
    assert!(
        (swung.angle() - swung.limit).abs() < 1e-4,
        "{}",
        swung.angle()
    );
    let now = session(&a)
        .gameplay()
        .alive_items()
        .find(|i| i.entity == weapon)
        .expect("the weapon is still there")
        .position;
    println!(
        "the platform swung to {:.2} rad; the weapon fell from {lay:.2} to {now:.2}",
        swung.angle()
    );
    assert!(now.y < lay.y - 10.0, "it fell: {now}");

    // Walk onto it from three metres off, from whichever side the ground allows.
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing")
    };
    let owned = playing.weapons.as_ref().unwrap().owned().contains(effect);
    assert!(!owned, "the player does not have it yet");
    let present = |a: &App| {
        session(a)
            .gameplay()
            .alive_items()
            .any(|i| i.entity == weapon)
    };
    let mut physics = ss2_world::collision::build_static(&scene).unwrap();
    physics.set_dynamic(session(&a).gameplay().colliders());
    let mut frames = 0;
    for k in 0..8 {
        let angle = k as f32 * std::f32::consts::TAU / 8.0;
        let from = now + Vec3::new(angle.cos() * 3.0, 1.5, angle.sin() * 3.0);
        let Some(floor) = physics.raycast(&Ray::new(from, Vec3::NEG_Y).unwrap(), 4.0, &statics)
        else {
            continue;
        };
        let Some(Phase::Playing(playing)) = &mut a.phase else {
            panic!("not playing")
        };
        playing.session.teleport(floor.point + Vec3::Y * 0.1);
        let eye = playing.session.camera().position;
        playing.session.look_at(Vec3::new(now.x, eye.y, now.z));
        run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 20));
        if !present(&a) {
            break;
        }
        run_script(&mut a, [key(KeyCode::W, true)]);
        for _ in 0..40 {
            run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 2));
            frames += 2;
            if !present(&a) {
                break;
            }
        }
        run_script(&mut a, [key(KeyCode::W, false)]);
        if !present(&a) {
            break;
        }
    }
    let s = session(&a);
    println!(
        "the weapon taken with the feet at {:.2} after {frames} frames of walking",
        s.feet()
    );
    assert!(!present(&a), "the weapon was taken: feet {}", s.feet());
    assert_eq!(s.mode(), Mode::Walk, "on foot");
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("not playing")
    };
    assert!(playing.weapons.as_ref().unwrap().owned().contains(effect));
}

/// T09-202: a level started on its own has its first chapter's gear, and one reached from the level
/// before has it on top of what was carried.
#[test]
fn a_level_starts_with_its_chapters_gear_and_what_was_carried() {
    use ss2_game::weapon_data::AmmoKind;

    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.start_level = Some("1_2_approachingvillage".to_string());
    until_playing(&mut a);
    let held = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => {
            let w = p.weapons.as_ref().expect("an inventory");
            (
                w.owned().iter().collect::<Vec<_>>(),
                w.current(),
                w.ammo().count(AmmoKind::Shells),
                w.ammo().count(AmmoKind::Rockets),
                p.session.health(),
            )
        }
        _ => panic!("not playing"),
    };
    assert_eq!(held(&a), (vec![0, 1, 2, 12], Some(2), 50, 0, 100.0));

    // As the exit of the level before leaves it.
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing")
    };
    playing.session.set_vitals(130.0, 0.0);
    let weapons = playing.weapons.as_mut().expect("an inventory");
    weapons.receive_weapon(6);
    weapons.ammo_mut().add(AmmoKind::Rockets, 9);
    a.pending_carry = Some(carry_from_playing(playing));
    a.restart_level();
    until_playing(&mut a);
    // The chapter's quarter of the cap counts for the carried launcher too: 12 rockets over 9.
    assert_eq!(held(&a), (vec![0, 1, 2, 6, 12], Some(2), 50, 12, 130.0));

    // "Restart Level" itself is the chapter's alone again.
    a.restart_level();
    until_playing(&mut a);
    assert_eq!(held(&a), (vec![0, 1, 2, 12], Some(2), 50, 0, 100.0));
}

/// T10-020b: the statistics stand between a level and what follows: the world stands while they
/// are read, and "Continue" goes on.
#[test]
fn the_statistics_screen_holds_the_game_until_continue() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.show_statistics(None);
    assert!(a.level_end.is_some() && !a.is_playing());
    let time = session(&a).stats().time;
    run_script(&mut a, [ScriptStep::Frame, ScriptStep::Frame]);
    assert_eq!(session(&a).stats().time, time, "the world stands");
    grace_over(&mut a);
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(a.level_end.is_none() && a.is_playing());
    // (T12-024) And it goes on once "Continue" is chosen: the line above would hold in a world that never ran.
    run_script(&mut a, std::iter::repeat_n(ScriptStep::Frame, 10));
    assert!(session(&a).stats().time > time, "the world runs again");

    a.show_statistics(Some(TEST_ROOM_ID.to_string()));
    grace_over(&mut a);
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(matches!(a.phase, Some(Phase::Loading(_))), "the next level");
}

/// T10-077: a joined player does not load the next level ahead of the host, and the host's level does not take the place
/// of the player's own automatic save.
#[test]
fn a_co_op_client_waits_on_the_statistics_for_the_host() {
    let (mut a, dir) = playing_with_saves("client-statistics");
    let file = dir.join(saves::AUTO_SAVE);
    crate::save_writer::flush();
    let _ = std::fs::remove_file(&file);
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.autosave();
    crate::save_writer::flush();
    assert!(!file.exists(), "a client's game is not saved over its own");
    // T08-022c: nor does a client load a game or start the level again by itself.
    let only_host = |e: String| e.contains("only the host");
    assert!(a.write_save("mine.ss2save", "").is_err_and(only_host));
    assert!(a.load_save(Some(file.clone())).is_err_and(only_host));
    a.restart_level();
    a.show_statistics(Some(TEST_ROOM_ID.to_string()));
    grace_over(&mut a);
    a.dispatch(UiInput::Nav(NavInput::Activate));
    a.dispatch(UiInput::Nav(NavInput::Activate));
    assert!(matches!(a.phase, Some(Phase::Playing(_))), "nothing loads");
    assert!(a.level_end.as_ref().is_some_and(|e| e.screen.waiting()));
    assert!(a.coop_leave.is_none());
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(a.coop_leave.is_some(), "back leaves the game");
    drop_saves(&dir);
}

/// T06-011: a level's end goes to its statistics, and the campaign's ending movie waits for them. Without a movie to show (no
/// game data here, or movies off) nothing blocks: the statistics come at once and "Continue" ends the sequence.
#[test]
fn a_level_end_without_a_playable_movie_goes_straight_to_the_statistics() {
    for (on, ending) in [
        (false, "Content/SeriousSam2/Movies/NTSC/END.ogv"),
        (true, "Content/SeriousSam2/Movies/NTSC/END.ogv"),
        // T09-269: a sequence with no ending movie still ends in the menu.
        (true, ""),
    ] {
        let mut a = app();
        a.start_level = Some(TEST_ROOM_ID.to_string());
        until_playing(&mut a);
        a.movies_on = on;
        a.level_over(None, Some(ending.into()));
        assert!(
            a.movie.is_none(),
            "no movie can be opened here (movies on: {on})"
        );
        assert!(a.level_end.is_some() && !a.is_playing());
        assert!(a.campaign_ending);
        assert_eq!(
            a.pending_end_movie.is_some(),
            !ending.is_empty(),
            "the ending waits for the statistics"
        );
        grace_over(&mut a);
        run_script(&mut a, tap(KeyCode::Enter));
        // T09-269: with the ending over the game is finished: the main menu, no level left.
        assert!(a.level_end.is_none() && !a.is_playing());
        assert!(
            a.pending_end_movie.is_none(),
            "the ending was asked for once"
        );
        assert!(!a.campaign_ending);
        assert_eq!(a.state.scene, Scene::Menu);
        assert!(a.movie.is_none());
    }
}

/// T09-855: a co-op game goes on behind the host's pause menu, so the level can end under it: the statistics take
/// the screen, and the key that leaves them is heard by them and not by the hidden menu.
#[test]
fn a_level_that_ends_under_the_pause_menu_shows_its_statistics() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.movies_on = false;
    a.pause();
    a.level_over(None, None);
    assert_eq!(a.state.scene, Scene::Playing);
    assert!(a.level_end.is_some());
    grace_over(&mut a);
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(a.level_end.is_none() && a.is_playing());
}

/// T10-196: a scene the player cuts short leaves no line of its conversation on the screen.
#[test]
fn a_skipped_scene_leaves_no_conversation_up() {
    use ss2_ui::hud::Talker;
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.hud.say(Talker::Player, "still talking", 30.0);
    a.hud.say(Talker::Netricsa, "and the next one", 30.0);
    assert!(a.hud.has_a_line());
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    let world = playing.session.gameplay_mut();
    let camera = crate::cutscene_view::tests::camera_that_plays(world);
    assert!(a.cutscene_is_view());
    a.skip_cutscene();
    assert!(!a.cutscene_is_view(), "{camera:?}");
    a.advance(1.0 / 60.0);
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("playing");
    };
    assert!(!a.hud.has_a_line());
    assert!(!AppAudio::has_a_line(&playing.sounds));
}

/// T10-196: the co-op overlays are not drawn over the statistics that end a level.
#[test]
fn the_co_op_overlays_are_not_drawn_over_the_statistics() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.movies_on = false;
    assert!(a.shows_co_op_overlays());
    a.level_over(None, None);
    assert!(a.level_end.is_some());
    assert!(!a.shows_co_op_overlays());
}

/// T10-047: "Single Player, New Game, Hard" keeps the difficulty and starts loading the campaign's first level.
#[test]
fn new_game_with_a_difficulty_sets_it_and_loads() {
    let mut a = app();
    a.menu.set_original(true);
    let activate = UiInput::Nav(NavInput::Activate);
    a.dispatch(activate);
    a.dispatch(activate);
    assert_eq!(a.menu.screen(), ScreenId::Difficulty);
    a.dispatch(UiInput::Nav(NavInput::Down));
    a.dispatch(activate);
    assert_eq!(
        a.game.gameplay.difficulty,
        ss2_game::difficulty::Difficulty::Hard
    );
    assert_eq!(a.state.settings.difficulty, "hard");
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
}

/// T10-094: "Single Player" shows the profile list; a profile made there and chosen puts its own folders in force (saves,
/// settings, bindings), and choosing the first profile again brings the original places back. Nothing of the first
/// profile's is written meanwhile.
#[test]
fn choosing_a_profile_puts_its_saves_and_settings_in_force() {
    let tmp = tempfile::tempdir().unwrap();
    let (config, saves) = (tmp.path().join("config"), tmp.path().join("saves"));
    let mut a = app();
    a.menu.set_original(true);
    a.settings_path = Some(config.join("settings.toml"));
    a.options_path = Some(config.join("options.toml"));
    a.save_dir = Some(saves.clone());
    a.profiles = Some(crate::profiles::ProfileStore::open(&config, &saves));
    let activate = UiInput::Nav(NavInput::Activate);

    a.dispatch(activate);
    assert!(
        a.profile_screen.is_some(),
        "Single Player asks for the profile"
    );
    assert_eq!(a.menu.screen(), ScreenId::Title);
    // The NEW PROFILE row asks for a name (the next of the original's, as "Serious Sam" is taken) and Enter takes it.
    a.dispatch(UiInput::Nav(NavInput::Down));
    a.dispatch(activate);
    assert!(a.profile_naming());
    a.dispatch(activate);
    assert_eq!(a.profile_screen.as_ref().unwrap().names().len(), 2);
    assert!(
        !config.join("settings.toml").exists(),
        "the first profile's files are not touched"
    );
    // Choose the new one: single player opens on its folders.
    a.dispatch(activate);
    assert!(a.profile_screen.is_none());
    assert_eq!(a.menu.screen(), ScreenId::SingleNew);
    let second = a.profiles.as_ref().unwrap().paths(1);
    assert_eq!(a.save_dir.as_ref(), Some(&second.saves));
    assert_eq!(a.settings_path.as_ref(), Some(&second.settings));
    assert_eq!(
        a.bindings_path,
        second.settings.parent().map(|d| d.join("bindings.toml"))
    );
    assert_eq!(a.profiles.as_ref().unwrap().active(), 1);

    // Back to the first profile: its places again.
    a.menu.open_main();
    a.dispatch(activate);
    assert_eq!(
        a.profile_screen.as_ref().unwrap().focus(),
        1,
        "it opens on the one in use"
    );
    a.dispatch(UiInput::Nav(NavInput::Up));
    assert_eq!(a.profile_screen.as_ref().unwrap().focus(), 0);
    a.dispatch(activate);
    assert_eq!(a.save_dir.as_ref(), Some(&saves));
    assert_eq!(a.settings_path, Some(config.join("settings.toml")));
    assert_eq!(a.profiles.as_ref().unwrap().active(), 0);
}

/// T10-222: the co-op settings and the touch controls are the profile's too: what is chosen after a switch is written into the
/// folder of the profile in use, not of the one the game started with, and each has its own back.
#[test]
fn another_profile_has_its_own_coop_and_touch_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (config, saves) = (tmp.path().join("config"), tmp.path().join("saves"));
    let mut a = app();
    a.menu.set_original(true);
    a.settings_path = Some(config.join("settings.toml"));
    a.options_path = Some(config.join("options.toml"));
    a.save_dir = Some(saves.clone());
    a.coop_ux = super::coop_flow::CoopUx::load(a.settings_path.as_deref());
    a.touch_path = Some(config.join("touch.toml"));
    a.touch_prefs.enabled = true;
    a.touch_prefs.settings.scale = 1.3;
    a.save_touch_prefs();
    a.coop_ux.prefs.character = Some("first".to_owned());
    a.coop_ux.save_prefs();
    a.coop_name = Some("Ann".to_owned());
    a.profiles = Some(crate::profiles::ProfileStore::open(&config, &saves));
    let activate = UiInput::Nav(NavInput::Activate);

    // A new profile, chosen.
    a.dispatch(activate);
    a.dispatch(UiInput::Nav(NavInput::Down));
    a.dispatch(activate);
    a.dispatch(activate);
    a.dispatch(activate);
    assert_eq!(a.profiles.as_ref().unwrap().active(), 1);
    assert_eq!(a.coop_ux.prefs.character, None, "not the first one's");
    assert_eq!(a.coop_name, None);
    assert_eq!(a.touch_prefs.settings.scale, 1.3, "the buttons stay");
    a.coop_ux.prefs.character = Some("second".to_owned());
    a.coop_ux.save_prefs();
    a.touch_prefs.settings.scale = 0.8;
    a.save_touch_prefs();

    let second = a.profiles.as_ref().unwrap().paths(1).settings;
    let held = |settings: &std::path::Path| {
        let text = std::fs::read_to_string(settings.with_file_name("touch.toml")).unwrap();
        let touch = TouchPrefs::from(Some(&text), &|_| None, false);
        let coop = super::coop_flow::CoopUx::load(Some(settings));
        (
            coop.prefs.character.unwrap_or_default(),
            touch.settings.scale,
        )
    };
    assert_eq!(held(&second), ("second".to_owned(), 0.8));
    let first = config.join("settings.toml");
    assert_eq!(held(&first), ("first".to_owned(), 1.3));

    // Back to the first.
    a.menu.open_main();
    a.dispatch(activate);
    a.dispatch(UiInput::Nav(NavInput::Up));
    a.dispatch(activate);
    assert_eq!(a.profiles.as_ref().unwrap().active(), 0);
    assert_eq!(a.coop_ux.prefs.character.as_deref(), Some("first"));
    assert_eq!(a.touch_prefs.settings.scale, 1.3);
}

/// T09-855: a profile with another language is read in it at once; the sound device is the window's and stays.
#[test]
fn another_profile_brings_its_language_and_keeps_the_sound_device() {
    let tmp = tempfile::tempdir().unwrap();
    let (config, saves) = (tmp.path().join("config"), tmp.path().join("saves"));
    let mut a = app();
    a.menu.set_original(true);
    a.settings_path = Some(config.join("settings.toml"));
    a.options_path = Some(config.join("options.toml"));
    a.save_dir = Some(saves.clone());
    a.profiles = Some(crate::profiles::ProfileStore::open(&config, &saves));
    a.game.output_device = Some("Headphones".to_owned());
    assert!(a.hud.strings().is_empty(), "English");
    let activate = UiInput::Nav(NavInput::Activate);

    a.dispatch(activate);
    a.dispatch(UiInput::Nav(NavInput::Down));
    a.dispatch(activate);
    a.dispatch(activate);
    let second = a.profiles.as_ref().unwrap().paths(1);
    let german = ss2_game::settings::GameSettings {
        language: "deu".to_owned(),
        ..Default::default()
    };
    crate::options::save(&crate::options::options_file(&second.settings), &german).unwrap();
    a.dispatch(activate);
    assert_eq!(a.profiles.as_ref().unwrap().active(), 1);
    assert!(!a.hud.strings().is_empty(), "German");
    assert_eq!(a.game.output_device.as_deref(), Some("Headphones"));
}

/// T09-953: and so it does when the window loses the focus or a movie begins.
#[test]
fn a_held_scope_goes_where_its_release_is_not_heard() {
    use ss2_game::sniper_zoom::ZoomParams;
    use ss2_ui::accessibility::HoldMode;
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    let unfocused = |a: &mut App| {
        a.os_focused = false;
        a.apply_focus();
        a.os_focused = true;
        a.apply_focus();
    };
    let movie = |a: &mut App| {
        a.begin_movies(vec!["none".into()], movies::MovieAfter::Nothing);
        a.movie = None;
    };
    let ways: [&dyn Fn(&mut App); 2] = [&unfocused, &movie];
    for (at, way) in ways.iter().enumerate() {
        for (mode, stays) in [(HoldMode::Toggle, true), (HoldMode::Hold, false)] {
            a.game.accessibility.scope = mode;
            let mut zoom = SniperZoom::new(ZoomParams {
                min_factor: 2.0,
                max_factor: 4.0,
                full_zooming_time: 0.8,
                damage: 1.0,
                zoom_damage: 1.0,
            });
            zoom.toggle();
            let Some(Phase::Playing(p)) = &mut a.phase else {
                panic!("not playing")
            };
            p.sniper_zoom = Some(zoom);
            way(&mut a);
            let Some(Phase::Playing(p)) = &a.phase else {
                panic!("not playing")
            };
            let zoomed = p.sniper_zoom.as_ref().is_some_and(SniperZoom::is_zoomed);
            assert_eq!(zoomed, stays, "{at} {mode:?}");
        }
    }
}

/// T09-953: nor is it heard while the chat's line is open.
#[test]
fn a_held_scope_goes_with_the_chats_line() {
    use ss2_game::weapon_data::AmmoKind;
    use ss2_ui::accessibility::HoldMode;
    let _dir = ss2_testkit::require_game_data!();
    let mut a = app_holding(13, Some((AmmoKind::SniperBullets, 5)));
    let level = a.start_level.clone().unwrap_or_default();
    a.coop = Some(crate::coop_app::CoopApp::start(&host_args(), &level).unwrap());
    let zoomed = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.sniper_zoom.as_ref().is_some_and(SniperZoom::is_zoomed),
        _ => panic!("not playing"),
    };
    for (mode, stays) in [(HoldMode::Hold, false), (HoldMode::Toggle, true)] {
        a.game.accessibility.scope = mode;
        a.bound_input(Binding::Mouse(MouseButton::Right), true, false, false);
        run_script(&mut a, [ScriptStep::Frame]);
        assert!(zoomed(&a), "{mode:?}");
        run_script(&mut a, [key(KeyCode::T, true), ScriptStep::Frame]);
        assert!(a.chat.is_open());
        assert_eq!(zoomed(&a), stays, "{mode:?}");
        a.chat.close();
        run_script(&mut a, [key(KeyCode::T, false), ScriptStep::Frame]);
    }
}

/// T09-855: a held scope goes when the game is held, for the button's release is not heard there.
#[test]
fn a_held_scope_goes_with_the_pause_menu_and_a_toggled_one_stays() {
    use ss2_game::sniper_zoom::ZoomParams;
    use ss2_ui::accessibility::HoldMode;
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    for (mode, stays) in [(HoldMode::Toggle, true), (HoldMode::Hold, false)] {
        a.game.accessibility.scope = mode;
        let mut zoom = SniperZoom::new(ZoomParams {
            min_factor: 2.0,
            max_factor: 4.0,
            full_zooming_time: 0.8,
            damage: 1.0,
            zoom_damage: 1.0,
        });
        zoom.toggle();
        a.state.scene = Scene::Playing;
        let Some(Phase::Playing(p)) = &mut a.phase else {
            panic!("not playing")
        };
        p.sniper_zoom = Some(zoom);
        a.pause();
        let Some(Phase::Playing(p)) = &a.phase else {
            panic!("not playing")
        };
        let zoomed = p.sniper_zoom.as_ref().is_some_and(SniperZoom::is_zoomed);
        assert_eq!(zoomed, stays, "{mode:?}");
    }
}

/// T10-095: "Profile Settings" asks for the profile, then shows the page of links; the name changes there, the controls page opens
/// straight and Back from it shows the page of links again, and a game with no characters to choose says so.
#[test]
fn the_profile_settings_page_renames_and_opens_the_pages_it_links_to() {
    use ss2_ui::data_wizard::WizardInput;
    let tmp = tempfile::tempdir().unwrap();
    let (config, saves) = (tmp.path().join("config"), tmp.path().join("saves"));
    let mut a = app();
    a.menu.set_original(true);
    a.settings_path = Some(config.join("settings.toml"));
    a.options_path = Some(config.join("options.toml"));
    a.save_dir = Some(saves.clone());
    a.profiles = Some(crate::profiles::ProfileStore::open(&config, &saves));
    let activate = UiInput::Nav(NavInput::Activate);
    let down = UiInput::Nav(NavInput::Down);

    // The fifth row of the main menu.
    for _ in 0..4 {
        a.dispatch(down);
    }
    a.dispatch(activate);
    let list = a.profile_screen.as_ref().expect("the profile list");
    assert!(list.is_for_settings() && !list.in_settings());
    a.dispatch(activate);
    assert!(a.profile_screen.as_ref().unwrap().in_settings());
    assert_eq!(a.menu.screen(), ScreenId::Title);

    // CHANGE NAME asks for the name of the profile in use and the new name is kept.
    a.dispatch(activate);
    assert!(a.profile_naming());
    let screen = a.profile_screen.as_mut().unwrap();
    for _ in 0..40 {
        screen.handle_typing(WizardInput::Backspace);
    }
    screen.handle_typing(WizardInput::Text("Pete".to_string()));
    a.dispatch(activate);
    assert_eq!(a.profiles.as_ref().unwrap().names(), ["Pete".to_string()]);
    assert!(a.profile_screen.as_ref().unwrap().in_settings());

    // KEYBOARD & MOUSE CONTROLS opens that page of the options straight; Back shows the page of links again.
    a.dispatch(down);
    a.dispatch(activate);
    assert!(a.profile_screen.is_none());
    assert_eq!(a.menu.screen(), ScreenId::Options);
    let panel = a.menu.options_panel().expect("the options panel");
    assert_eq!(panel.view().caption, "CONTROLS");
    a.dispatch(UiInput::Nav(NavInput::Back));
    a.profile_trip_return();
    assert_eq!(a.menu.screen(), ScreenId::Title);
    assert!(a.profile_screen.as_ref().unwrap().in_settings());

    // The controller's link goes to the same page with the dead zone row in focus.
    a.dispatch(down);
    a.dispatch(activate);
    let panel = a.menu.options_panel().expect("the options panel");
    assert_eq!(panel.screen().focused(), "controller_dead_zone");
    a.dispatch(UiInput::Nav(NavInput::Back));
    a.profile_trip_return();

    // Without the install there is one character: the button says so and stays on the page.
    a.dispatch(down);
    a.dispatch(down);
    a.dispatch(activate);
    assert!(a.coop_screen.is_none());
    let screen = a.profile_screen.as_ref().unwrap();
    assert!(screen.in_settings() && screen.popup_open());
}

/// T10-155: the autosave written as a level is left already counts that level's record.
#[test]
fn the_next_level_s_autosave_counts_the_level_just_left() {
    let (mut a, dir) = playing_with_saves("totals-autosave");
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing");
    };
    playing.session.game_mode_mut().add_score(1234);
    let level = playing.session.level_statistics(0);
    let bonuses = level.bonuses();
    let total = level.score
        + i64::from(
            bonuses.difficulty + bonuses.kills + bonuses.secrets + bonuses.lives + bonuses.time,
        );
    a.leave_level(Some(TEST_ROOM_ID));
    crate::save_writer::flush();
    let info = ss2_game::save_game::SaveInfo::read(&dir.join(saves::AUTO_SAVE)).expect("autosaved");
    let totals = info.totals.expect("totals");
    assert_eq!(
        (totals.score, totals.seconds),
        (total, level.playing_seconds)
    );
    assert!(total > 1234);
    let _ = std::fs::remove_file(dir.join("level_records.toml"));
    drop_saves(&dir);
}

/// An app playing the test room, saving into a folder of its own.
fn playing_with_saves(name: &str) -> (App, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ss2rs-test-{name}-{}", std::process::id()));
    crate::save_writer::flush();
    // What an earlier run left that had the same process number: an old "the campaign has ended" kept "Continue" from a save.
    let _ = std::fs::remove_dir_all(&dir);
    let mut a = app();
    a.save_dir = Some(dir.clone());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    (a, dir)
}

fn drop_saves(dir: &std::path::Path) {
    crate::save_writer::flush();
    let _ = std::fs::remove_dir_all(dir);
}

/// T09-921: what a save has to say of its mods is said of a game that is played, not of a save that was refused.
#[test]
fn a_refused_save_leaves_no_word_of_its_mods_behind() {
    let (mut a, dir) = playing_with_saves("refused-mods");
    let path = dir.join("save_0001.ss2save");
    let save = ss2_game::save_game::SaveGame {
        info: ss2_game::save_game::SaveInfo {
            level_id: TEST_ROOM_ID.into(),
            mods: vec!["gone".into()],
            ..Default::default()
        },
        weapons: None,
        state: vec![1, 2, 3],
    };
    save.write(&path).unwrap();
    crate::save_writer::take_problems(&dir);
    assert!(a.load_save(Some(path.clone())).is_err());
    assert_eq!(
        crate::save_writer::take_problems(&dir),
        Vec::<String>::new()
    );
    // A save that is played says it.
    let good = ss2_game::save_game::SaveGame {
        info: ss2_game::save_game::SaveInfo {
            carry: Some(ss2_game::campaign::PlayerCarry::default()),
            ..save.info
        },
        ..save
    };
    good.write(&path).unwrap();
    assert!(a.load_save(Some(path.clone())).is_ok());
    let said = crate::save_writer::take_problems(&dir);
    assert!(said.len() == 1 && said[0].contains("gone"), "{said:?}");
    let _ = std::fs::remove_file(path.with_extension("bak"));
    let _ = std::fs::remove_file(path);
    drop_saves(&dir);
}

/// T09-853: what the host tells a client while his pause menu is up is taken in that frame, not kept for later.
#[test]
fn a_co_op_client_takes_the_hosts_events_behind_the_pause_menu() {
    use ss2_game::coop::{CoopReplica, PlayerSlot};
    use ss2_game::play::coop_replication::{
        NetEvent, apply_event, apply_snapshot, encode_snapshot, queue_event, take_events,
    };
    let (mut a, dir) = playing_with_saves("client-events");
    let (mut host, host_dir) = playing_with_saves("client-events-host");
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    let Some(Phase::Playing(theirs)) = &mut host.phase else {
        panic!("the host plays");
    };
    theirs.session.seat_player(PlayerSlot(1), "Ann");
    queue_event(&mut theirs.session, &NetEvent::TeamOutOfLives);
    // T09-269: the campaign's end too may come while the menu is up.
    queue_event(&mut theirs.session, &NetEvent::CampaignEnd(String::new()));
    let events = take_events(&mut theirs.session);
    assert!(!events.is_empty());
    let snapshot = encode_snapshot(&theirs.session, PlayerSlot(1));
    let Some(Phase::Playing(mine)) = &mut a.phase else {
        panic!("the client plays");
    };
    mine.session.become_replica(PlayerSlot(1));
    apply_snapshot(&mut mine.session, 1, 0, &snapshot);
    for event in &events {
        apply_event(&mut mine.session, event);
    }
    a.pause();
    a.advance(1.0 / 60.0);
    let Some(Phase::Playing(mine)) = &mut a.phase else {
        panic!("the client plays on");
    };
    assert!(
        mine.session.take_replica_events().is_empty(),
        "nothing waits"
    );
    assert!(mine.team_out, "and it was acted on");
    assert!(a.state.scene == Scene::Playing, "the end takes the screen");
    drop_saves(&dir);
    drop_saves(&host_dir);
}

/// T10-196: a conversation line said in a co-op game while a screen covers it ages with its voice (which is heard), and is
/// not left to show for its whole stay one after another on the way back; with the window out of focus the voice waits,
/// and so does the line.
#[test]
fn a_co_op_conversation_goes_on_behind_the_pause_menu_and_waits_with_a_held_sound() {
    use ss2_ui::hud::Talker;
    // The time a line waits for a held voice is the time the mixer waits before it drops such a voice.
    assert_eq!(
        ss2_ui::hud::messages::HELD_LINE_STALE * 1000.0,
        ss2_audio::mixer::STALE_HELD_MS
    );
    let (mut a, dir) = playing_with_saves("lines-under");
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.pause();
    for i in 0..4 {
        a.hud.say(Talker::Player, &format!("line {i}"), 2.0);
    }
    for _ in 0..140 {
        a.advance(0.1);
    }
    assert!(!a.hud.has_a_line(), "the lines ran out with their voices");
    // The window loses its focus: voices wait where they are, and so do the lines.
    a.hud.say(Talker::Player, "waits", 2.0);
    a.window_focused = false;
    for _ in 0..140 {
        a.advance(0.1);
    }
    assert!(a.hud.has_a_line(), "held with its voice");
    a.window_focused = true;
    for _ in 0..40 {
        a.advance(0.1);
    }
    assert!(!a.hud.has_a_line());
    drop_saves(&dir);
}

/// T10-196: Netricsa's page over a co-op level does not stay as it was opened: the statistics on it and the numbers of the HUD behind it
/// are put right as the level goes on, and the box that was chosen stays.
#[test]
fn netricsas_page_in_a_co_op_level_follows_the_level_as_it_goes_on() {
    let (mut a, dir) = playing_with_saves("page-follows");
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.hud.open_netricsa(
        Vec::new(),
        super::netricsa::sample_level("x", String::new()),
    );
    a.hud.toggle_netricsa_left();
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    playing.hud_state.score = Some(777);
    assert_eq!(
        a.hud.netricsa_level().map(|l| l.kills),
        Some(37),
        "the made-up numbers"
    );
    for _ in 0..14 {
        a.advance(0.1);
    }
    assert!(a.netricsa_open(), "still open");
    assert!(a.hud.netricsa_description(), "the chosen box stays");
    let level = a.hud.netricsa_level().unwrap();
    assert_eq!(
        level.kills, 0,
        "now the level's own numbers, not those it was opened with"
    );
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("playing");
    };
    assert_ne!(
        playing.hud_state.score,
        Some(777),
        "the HUD behind the page was read again"
    );
    drop_saves(&dir);
}

/// T08-113: "Game over" stays until the player rises, whether the word of it or the snapshot he is dead in comes first,
/// and goes when he does although the word of that was lost with his connection.
#[test]
fn a_co_op_clients_game_over_goes_when_he_is_seen_to_rise() {
    use ss2_game::coop::{CoopReplica, NetInput, PlayerSlot, held};
    use ss2_game::play::coop_replication::{
        NetEvent, apply_event, apply_snapshot, encode_snapshot,
    };
    let slot = PlayerSlot(1);
    let (mut a, dir) = playing_with_saves("client-rises");
    let (mut host, host_dir) = playing_with_saves("client-rises-host");
    let Some(Phase::Playing(theirs)) = &mut host.phase else {
        panic!("the host plays");
    };
    theirs.session.set_respawn_on_fire(true);
    theirs.session.seat_player(slot, "Ann");
    // Past the protection of who has just come, which ends some seconds after he first does something.
    let jump = NetInput {
        buttons: held::JUMP,
        ..NetInput::default()
    };
    for _ in 0..600 {
        theirs.session.step_seats(&[(slot, jump)], 1.0 / 60.0);
    }
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    let Some(Phase::Playing(mine)) = &mut a.phase else {
        panic!("the client plays");
    };
    mine.session.become_replica(slot);
    let mut tick = 0;
    // The next snapshot, which must show him so, and whether his screen says "Game over" after it.
    let mut over = |theirs: &PlaySession, alive: bool, word: bool| {
        let Some(Phase::Playing(mine)) = &mut a.phase else {
            panic!("the client plays on");
        };
        tick += 1;
        apply_snapshot(&mut mine.session, tick, 0, &encode_snapshot(theirs, slot));
        if word {
            apply_event(&mut mine.session, &NetEvent::TeamOutOfLives.encode());
        }
        assert_eq!(mine.session.vitals().is_alive(), alive);
        a.advance(1.0 / 60.0);
        match &a.phase {
            Some(Phase::Playing(mine)) => mine.team_out,
            _ => panic!("the client plays on"),
        }
    };
    let host = &mut theirs.session;
    assert!(!over(host, true, false));
    assert!(over(host, true, true), "his death is not here yet");
    host.as_seat(slot, |s| s.hurt_by_world(1.0e6));
    assert_eq!(host.player_info(slot).map(|p| p.alive), Some(false));
    assert!(over(host, false, false));
    assert!(over(host, false, false));
    host.as_seat(slot, |s| s.set_vitals(100.0, 0.0));
    assert!(!over(host, true, false), "he plays again");
    // T08-114: he and the host are out of lives, then somebody joins who has some.
    host.as_seat(slot, |s| s.game_mode_mut().set_lives_state(0, true));
    host.game_mode_mut().set_lives_state(0, true);
    assert!(over(host, true, true));
    assert!(over(host, true, false));
    assert!(host.seat_player(PlayerSlot(2), "Bob"));
    assert!(!over(host, true, false), "Bob plays on for the team");
    drop_saves(&dir);
    drop_saves(&host_dir);
}

/// T09-577: a chapter that has begun is saved, so "Continue" comes back to it.
#[test]
fn a_chapter_that_has_begun_is_autosaved_on_the_next_frame() {
    let (mut a, dir) = playing_with_saves("chapter-autosave");
    let file = dir.join(saves::AUTO_SAVE);
    // Let the save of the level's start happen and land (it is written on a thread of its own, and
    // tests running side by side share its queue), then clear it: the file may be missing when
    // the writer was quick or slow, which is not what this test is about.
    for _ in 0..8 {
        if !a.autosave_due {
            break;
        }
        a.advance(0.01);
    }
    crate::save_writer::flush();
    let _ = std::fs::remove_file(&file);
    a.advance(0.01);
    crate::save_writer::flush();
    assert!(!file.exists(), "nothing is saved without a new chapter");
    a.autosave_due = true;
    a.advance(0.01);
    crate::save_writer::flush();
    assert!(file.exists() && !a.autosave_due);
    drop_saves(&dir);
}

/// T09-578: after a level is finished, "Continue" starts the next one with what was carried out.
#[test]
fn continue_after_a_finished_level_starts_the_next_one_with_the_carry() {
    let (mut a, dir) = playing_with_saves("next-level-autosave");
    let carry = PlayerCarry {
        health: 137,
        armor: 42,
        ..PlayerCarry::default()
    };
    a.autosave_next_level(TEST_ROOM_ID, carry.clone());
    a.leave_game();
    a.continue_game();
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
    assert_eq!(a.pending_carry.as_ref(), Some(&carry));
    assert!(a.pending_load.is_none(), "no state is laid over the level");
    assert!(a.entry_movies, "T09-926: he has not seen its films yet");
    until_playing(&mut a);
    assert_eq!(session(&a).health(), 137.0);
    assert_eq!(session(&a).armor(), 42.0);
    drop_saves(&dir);
}

/// T03-098: F6 hands the save to the save thread, as the automatic save does, so that the frame does not wait for packing
/// and writing it: where the folder cannot be made, the thread reports it, not the key.
#[test]
fn a_quick_save_is_written_by_the_save_thread_not_on_the_frame() {
    let folder = tempfile::tempdir().unwrap();
    let blocker = folder.path().join("a file");
    std::fs::write(&blocker, b"x").unwrap();
    let saves = blocker.join("saves");
    let mut a = app();
    a.save_dir = Some(saves.clone());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    // The automatic save of the level's start met the same wall.
    crate::save_writer::flush();
    let _ = crate::save_writer::take_problems(&saves);
    a.quick_save();
    crate::save_writer::flush();
    let told = crate::save_writer::take_problems(&saves);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("The game was not saved"), "{told:?}");
}

/// T08-022b: a damaged save gives way to the one before it, and the player is told.
#[test]
fn a_damaged_save_loads_its_backup_and_one_without_a_backup_says_why_it_cannot() {
    let folder = tempfile::tempdir().unwrap();
    let mut a = app();
    a.save_dir = Some(folder.path().to_path_buf());
    let quick = folder.path().join(saves::QUICK_SAVE);

    // No backup: the list of the saves opens over the menu; nothing is loaded.
    std::fs::write(&quick, b"SS2RSAVE and junk").unwrap();
    a.continue_game();
    assert!(a.phase.is_none() && a.pending_load.is_none());
    let said = a.slots.as_ref().expect("the list").view().message.unwrap();
    assert_eq!(said, "Cannot continue: the saved game is damaged");
    a.close_slots();
    std::fs::remove_file(&quick).unwrap();

    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.quick_save();
    a.quick_save();
    // T03-098: written by the save thread.
    crate::save_writer::flush();
    std::fs::write(&quick, b"SS2RSAVE and junk").unwrap();
    a.quick_load();
    assert!(a.pending_load.is_some(), "the backup is being loaded");
    let told = crate::save_writer::take_problems(folder.path());
    assert_eq!(
        told,
        ["The saved game is damaged. The one before it was loaded."]
    );
    until_playing(&mut a);
    crate::save_writer::flush();
}

/// T09-875: a game saved in the middle of a conversation says the rest of it when it is loaded: the HUD's lines are the app's,
/// and a load used to start with none, so the rest of a briefing was lost with it.
#[test]
fn a_game_saved_in_a_conversation_says_the_rest_of_it_when_loaded() {
    use ss2_game::entities::{ScriptMessage, Speaker};
    let line = |text: &str| ScriptMessage {
        player: ss2_sim::EntityId::from_u64(1),
        speaker: Speaker::Netricsa,
        sound: None,
        text: text.to_string(),
        stay: 3.0,
        jingle: None,
        clear: false,
        puppet: None,
    };
    let said = |a: &App| a.hud.said_text();
    let until = |a: &mut App, text: &str, frames: usize| {
        for _ in 0..frames {
            if said(a).contains(text) {
                return true;
            }
            run_script(a, [ScriptStep::Frame]);
        }
        said(a).contains(text)
    };
    let folder = tempfile::tempdir().unwrap();
    let mut a = app();
    a.save_dir = Some(folder.path().to_path_buf());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    playing
        .session
        .gameplay_mut()
        .say_again(vec![line("the first line"), line("the second line")]);
    assert!(until(&mut a, "the first line", 30), "the first line is on");
    a.quick_save();
    crate::save_writer::flush();

    a.quick_load();
    until_playing(&mut a);
    assert!(
        // The app's own "Game loaded" has a place of its own (T10-196): it does not hold the script's line back.
        until(&mut a, "the first line", 600),
        "the line that was on is said again: {}",
        said(&a)
    );
    assert!(
        until(&mut a, "the second line", 900),
        "and the one that waited: {}",
        said(&a)
    );
    for _ in 0..900 {
        if said(&a).starts_with("None") {
            break;
        }
        run_script(&mut a, [ScriptStep::Frame]);
    }
    assert!(
        said(&a).starts_with("None"),
        "and then the conversation is over: {}",
        said(&a)
    );
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("playing");
    };
    assert!(playing.said.open().is_empty());
}

/// T08-022c: a save of another version, or of a level this game does not have, is refused in the menu with a plain
/// sentence; the game being played goes on and the file is not touched.
#[test]
fn a_save_that_cannot_be_loaded_says_why_and_leaves_the_game_and_the_file_alone() {
    use ss2_game::save_game::{FORMAT, SaveGame, SaveInfo};
    let folder = tempfile::tempdir().unwrap();
    let mut a = app();
    a.save_dir = Some(folder.path().to_path_buf());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    crate::save_writer::flush();
    let file = |name: &str, level: &str, format: u32| {
        let path = folder.path().join(name);
        let save = SaveGame {
            info: SaveInfo {
                level_id: level.to_string(),
                format,
                build: "99.0.0".to_string(),
                ..SaveInfo::default()
            },
            weapons: None,
            state: vec![1, 2, 3],
        };
        save.write(&path).unwrap();
        path
    };
    let newer = file("newer.ss2save", TEST_ROOM_ID, FORMAT + 1);
    let kept = std::fs::read(&newer).unwrap();
    let said = a.load_save(Some(newer.clone())).unwrap_err();
    assert_eq!(said, "this save was made by a newer version of the game");
    assert_eq!(std::fs::read(&newer).unwrap(), kept);
    // The same layout, a state this build cannot read, from a later version.
    let state = file("state.ss2save", TEST_ROOM_ID, FORMAT);
    let said = a.load_save(Some(state)).unwrap_err();
    assert_eq!(said, "this save was made by a newer version of the game");
    // A level that is not there.
    let gone = file("gone.ss2save", "a_level_of_a_mod_that_is_gone", FORMAT);
    let said = a.load_save(Some(gone)).unwrap_err();
    assert!(said.contains("a_level_of_a_mod_that_is_gone"), "{said}");
    // Nothing was given up for any of them.
    assert!(a.is_playing() && a.pending_load.is_none());
    // T10-208: "New Game" asks before it takes the place of a newer version's automatic save.
    for name in std::fs::read_dir(folder.path()).unwrap() {
        std::fs::remove_file(name.unwrap().path()).unwrap();
    }
    a.refresh_continue();
    assert!(!a.menu.replaces_autosave());
    file(saves::AUTO_SAVE, TEST_ROOM_ID, FORMAT + 1);
    a.refresh_continue();
    assert!(a.menu.replaces_autosave());
    crate::save_writer::flush();
}

/// T08-022c: the copy of the state that the frame takes gives the thread the save the frame would have encoded.
#[test]
fn a_save_encoded_by_the_thread_is_the_save_the_frame_would_have_made() {
    let folder = tempfile::tempdir().unwrap();
    let mut a = app();
    a.save_dir = Some(folder.path().to_path_buf());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    crate::save_writer::flush();
    a.write_save_with("later.ss2save", "", true).unwrap();
    a.write_save_with("now.ss2save", "", false).unwrap();
    crate::save_writer::flush();
    let read = |name: &str| ss2_game::save_game::SaveGame::read(&folder.path().join(name)).unwrap();
    let (later, now) = (read("later.ss2save"), read("now.ss2save"));
    assert!(!now.state.is_empty());
    assert_eq!(later.state, now.state);
    assert_eq!(later.info, now.info);
}

/// T09-579: the carry of a finished level does not reach a new game or a picked level.
#[test]
fn a_new_game_or_a_picked_level_drops_the_carry_of_an_earlier_one() {
    let carry = || {
        Some(PlayerCarry {
            health: 137,
            ..PlayerCarry::default()
        })
    };
    let mut a = app();
    a.pending_carry = carry();
    a.new_campaign(u8::MAX);
    assert!(a.pending_carry.is_none());

    a.pending_carry = carry();
    a.leave_game();
    assert!(a.pending_carry.is_none());

    a.state.scene = Scene::Playing;
    a.phase = Some(Phase::Picking(a.new_picker()));
    a.pending_carry = carry();
    a.take_input(UiInput::Nav(NavInput::Activate));
    a.take_input(UiInput::Nav(NavInput::Activate));
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
    assert!(a.pending_carry.is_none());
}

/// T09-583: a loaded game goes on at its own difficulty, not at the one the settings have, also in
/// the level after it and in the save of a level still to be started.
#[test]
fn a_loaded_campaign_keeps_its_difficulty_through_the_next_levels() {
    use ss2_game::difficulty::Difficulty;
    use ss2_game::rules::GameMode as _;
    let played = |a: &App| session(a).game_mode().rules().difficulty();
    let (mut a, dir) = playing_with_saves("saved-difficulty");
    a.game.gameplay.difficulty = Difficulty::Hard;
    a.start_loading(TEST_ROOM_ID);
    until_playing(&mut a);
    a.quick_save();

    a.game.gameplay.difficulty = Difficulty::Easy;
    a.quick_load();
    // T09-920: the level is built at it, whose enemies' health a death goes back to.
    match &a.phase {
        Some(Phase::Loading(loading)) => assert_eq!(loading.difficulty, Difficulty::Hard),
        _ => panic!("loading"),
    }
    until_playing(&mut a);
    assert_eq!(played(&a), Difficulty::Hard, "the saved level");
    a.start_loading(TEST_ROOM_ID);
    until_playing(&mut a);
    assert_eq!(played(&a), Difficulty::Hard, "the level after it");

    a.autosave_next_level(TEST_ROOM_ID, PlayerCarry::default());
    a.leave_game();
    a.game.gameplay.difficulty = Difficulty::Easy;
    a.continue_game();
    until_playing(&mut a);
    assert_eq!(played(&a), Difficulty::Hard, "a level still to be started");

    let _ = std::fs::remove_file(dir.join(saves::QUICK_SAVE));
    drop_saves(&dir);
}

/// T03-051: a finger dragged up a long level list scrolls it, a tap on it does not, and a finger that lands on a list that
/// still coasts only stops it.
#[test]
fn a_finger_dragged_up_the_level_list_scrolls_it() {
    use ss2_ui::level_select::{LevelPicker, PickerEntry};
    let touch = |id, phase, y| -> ScriptStep {
        InputEvent::Touch {
            id,
            phase,
            x: 900.0,
            y,
        }
        .into()
    };
    let scroll = |a: &App| match &a.phase {
        Some(Phase::Picking(p)) => p.scroll(),
        _ => panic!("not picking"),
    };
    let mut a = app();
    a.state.scene = Scene::Playing;
    let entries = (0..40)
        .map(|i| {
            PickerEntry::new(
                &format!("l{i}"),
                &format!("{:02}_ep", i / 5),
                &format!("Level {i}"),
            )
        })
        .collect();
    a.phase = Some(Phase::Picking(LevelPicker::new(entries)));
    use ss2_platform_api::TouchPhase::{Ended, Moved, Started};
    // A tap scrolls nothing.
    run_script(&mut a, [touch(1, Started, 500.0), touch(1, Ended, 500.0)]);
    assert_eq!(scroll(&a), 0);
    // A drag up the screen (the finger moves 300 pixels up) reads further down the list: about six rows of 56.
    run_script(
        &mut a,
        [
            touch(2, Started, 700.0),
            touch(2, Moved, 600.0),
            touch(2, Moved, 500.0),
            touch(2, Moved, 400.0),
            touch(2, Ended, 400.0),
        ],
    );
    let after = scroll(&a);
    assert!((4..=8).contains(&after), "scrolled to row {after}");
    // And a finger that drags down brings it back.
    run_script(
        &mut a,
        [
            touch(3, Started, 400.0),
            touch(3, Moved, 600.0),
            touch(3, Moved, 900.0),
            touch(3, Ended, 900.0),
        ],
    );
    assert!(scroll(&a) < after);
}

#[test]
fn escape_while_waiting_for_the_host_leaves_the_co_op_game() {
    let mut a = app();
    a.coop_wait = true;
    let press = |key, pressed| {
        PlatformEvent::Input(InputEvent::Key {
            key,
            pressed,
            repeat: false,
        })
    };
    a.event(press(KeyCode::L, true));
    assert!(a.coop_leave.is_none());
    a.event(press(KeyCode::Escape, false));
    assert!(a.coop_leave.is_none());
    a.event(press(KeyCode::Escape, true));
    assert!(a.coop_leave.is_some());
}

#[test]
fn a_serious_bomb_of_another_player_whites_out_less() {
    let glare = SeriousBombGlare::retail();
    let own = bomb_glare_shown(&glare, 0.0, 1.0).expect("the glare starts");
    let other = bomb_glare_shown(&glare, 0.0, OTHER_BOMB_GLARE).expect("the glare starts");
    assert!(other[3] < own[3]);
    assert_eq!(bomb_glare_shown(&glare, 100.0, 1.0), None);
}

fn right_click() -> ScriptStep {
    InputEvent::MouseButton {
        button: MouseButton::Right,
        pressed: true,
    }
    .into()
}

/// T10-163: the right button is Back on a menu.
#[test]
fn the_right_button_goes_back_in_a_menu() {
    let mut a = app();
    a.menu.set_original(true);
    a.menu.open_main();
    let _ = a.menu.open_options_screen();
    assert_eq!(a.menu.screen(), ScreenId::Options);
    run_script(&mut a, [right_click()]);
    assert_eq!(a.menu.screen(), ScreenId::Title);
}

/// T10-018b: a host's pause menu opens the settings of the profile in play too, with no list to change profiles on in the
/// middle of the game, and leaving the page lands on the host's menu again.
#[test]
fn a_hosts_pause_menu_opens_profile_settings_without_the_list() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.menu.set_original(true);
    run_script(&mut a, tap(KeyCode::Escape));
    a.menu.set_coop_role(ss2_ui::CoopRole::Host);
    a.menu.open_pause();
    assert_eq!(a.menu.screen(), ScreenId::PauseHost);
    for _ in 0..3 {
        a.dispatch(UiInput::Nav(NavInput::Down));
    }
    a.dispatch(UiInput::Nav(NavInput::Activate));
    assert!(a.profile_screen.as_ref().is_some_and(|s| s.in_settings()));
    run_script(&mut a, [right_click()]);
    assert!(
        a.profile_screen.is_none(),
        "no profile list behind the page"
    );
    assert_eq!(a.menu.screen(), ScreenId::PauseHost);
    assert!(matches!(a.phase, Some(Phase::Playing(_))));
}

/// T10-163: in the game the right button stays the player's, and on the pause menu's Profile Settings it leaves the page straight
/// for the pause menu, with the game still there.
#[test]
fn the_pause_menus_profile_settings_opens_without_the_list_and_returns_to_the_pause_menu() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    run_script(&mut a, [right_click()]);
    assert_eq!(a.state.scene, Scene::Playing);

    a.menu.set_original(true);
    run_script(&mut a, tap(KeyCode::Escape));
    assert_eq!(a.menu.screen(), ScreenId::PauseOriginal);
    for _ in 0..3 {
        a.dispatch(UiInput::Nav(NavInput::Down));
    }
    a.dispatch(UiInput::Nav(NavInput::Activate));
    assert!(a.profile_screen.as_ref().is_some_and(|s| s.in_settings()));
    run_script(&mut a, [right_click()]);
    assert!(
        a.profile_screen.is_none(),
        "no profile list behind the page"
    );
    assert_eq!(a.menu.screen(), ScreenId::PauseOriginal);
    assert!(matches!(a.phase, Some(Phase::Playing(_))));
}

/// T09-855: the install's model detail counts, but does not undo a quality that saves on the models.
#[test]
fn the_installs_model_detail_does_not_undo_a_saving_quality() {
    assert_eq!(with_install_bias(0.0, -2.0), -2.0);
    assert_eq!(with_install_bias(-0.5, -2.0), -2.5);
    assert_eq!(with_install_bias(2.0, -2.0), 2.0);
    assert_eq!(with_install_bias(1.0, 0.5), 1.5);
}

/// T10-012b: a name edited with the pad gets the keyboard on the screen, which takes the pad until the name is done.
#[test]
fn a_name_edited_with_the_pad_is_typed_on_the_screens_keyboard() {
    use ss2_platform_api::{AppHandler, GamepadButton, PlatformEvent};
    let tmp = tempfile::tempdir().unwrap();
    let (config, saves) = (tmp.path().join("config"), tmp.path().join("saves"));
    let mut a = app();
    a.menu.set_original(true);
    a.settings_path = Some(config.join("settings.toml"));
    a.options_path = Some(config.join("options.toml"));
    a.save_dir = Some(saves.clone());
    a.profiles = Some(crate::profiles::ProfileStore::open(&config, &saves));
    let pad = |a: &mut App, button| {
        for pressed in [true, false] {
            a.event(PlatformEvent::Input(InputEvent::GamepadButton {
                pad: ss2_platform_api::GamepadId(0),
                button,
                pressed,
            }));
        }
    };
    // Single player, down to NEW PROFILE, and A opens its name.
    pad(&mut a, GamepadButton::South);
    a.dispatch(UiInput::Nav(NavInput::Down));
    pad(&mut a, GamepadButton::South);
    assert!(a.profile_naming() && a.pad_in_use);
    let name = |a: &App| a.profile_screen.as_ref().and_then(|s| s.view().naming);
    let preset = name(&a).expect("the popup").text;
    // X deletes a letter, A types the focused one ("q"), then the one to its right.
    pad(&mut a, GamepadButton::West);
    pad(&mut a, GamepadButton::South);
    a.dispatch(UiInput::Nav(NavInput::Right));
    pad(&mut a, GamepadButton::South);
    let typed = name(&a).expect("still up").text;
    assert_eq!(typed, format!("{}qw", &preset[..preset.len() - 1]));
    assert!(
        a.pad_in_use,
        "the keyboard's own keys do not put the pad away"
    );
    // Start finishes the name.
    pad(&mut a, GamepadButton::Start);
    assert!(!a.profile_naming());
    assert_eq!(
        a.profile_screen.as_ref().unwrap().names().last(),
        Some(&typed)
    );
}

/// T09-855: a level change or a lost host closes the page of the player's settings and forgets where it was going.
#[test]
fn a_left_level_takes_the_profile_pages_with_it() {
    for leave in [false, true] {
        let mut a = app();
        a.start_level = Some(TEST_ROOM_ID.to_string());
        until_playing(&mut a);
        a.pause();
        a.open_profile_settings();
        a.dispatch(UiInput::Nav(NavInput::Down));
        a.dispatch(UiInput::Nav(NavInput::Activate));
        assert!(a.profile_screen.is_none(), "the controls page is up");
        if leave {
            a.leave_game();
            a.menu.open_main();
        } else {
            a.start_loading(TEST_ROOM_ID);
            a.menu.open_pause();
        }
        a.profile_trip_return();
        assert!(a.profile_screen.is_none(), "leave: {leave}");

        // And the page itself, open when the host goes on.
        a.open_profile_settings();
        if leave {
            a.leave_game();
        } else {
            a.start_loading(TEST_ROOM_ID);
        }
        assert!(a.profile_screen.is_none(), "leave: {leave}");
    }
}

/// T10-155: a co-op client keeps no record of the host's level among its own.
#[test]
fn a_co_op_client_keeps_no_record_of_the_hosts_level() {
    let (mut a, dir) = playing_with_saves("client-records");
    let records = dir.join("level_records.toml");
    let _ = std::fs::remove_file(&records);
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.leave_level(Some(TEST_ROOM_ID));
    a.leave_level(None);
    assert!(!records.exists());
    drop_saves(&dir);
}

/// T09-855: F1 does not put the cheat panel under a page that is open over the pause menu.
#[test]
fn the_cheat_panel_does_not_open_under_a_page() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.dev.run("sv_cheats 1");
    a.pause();
    a.open_profile_settings();
    assert!(!a.open_cheats_page());
    a.profile_screen = None;
    a.open_coop_menu();
    assert!(!a.open_cheats_page());
    a.coop_screen = None;
    assert!(a.open_cheats_page());
}

/// T09-855: the host is done with the campaign's end first and leaves. The client's own automatic save is not removed
/// with that game's end.
#[test]
fn a_client_whose_host_left_the_campaigns_end_keeps_its_own_autosave() {
    use ss2_game::coop::{CoopReplica, PlayerSlot};
    use ss2_game::play::coop_replication::{
        NetEvent, apply_event, apply_snapshot, encode_snapshot, queue_event, take_events,
    };
    let (mut a, dir) = playing_with_saves("client-end");
    let (mut host, host_dir) = playing_with_saves("client-end-host");
    let file = dir.join(saves::AUTO_SAVE);
    crate::save_writer::flush();
    assert!(file.exists());
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    let Some(Phase::Playing(theirs)) = &mut host.phase else {
        panic!("the host plays");
    };
    theirs.session.seat_player(PlayerSlot(1), "Ann");
    queue_event(&mut theirs.session, &NetEvent::CampaignEnd(String::new()));
    let events = take_events(&mut theirs.session);
    let snapshot = encode_snapshot(&theirs.session, PlayerSlot(1));
    let Some(Phase::Playing(mine)) = &mut a.phase else {
        panic!("the client plays");
    };
    mine.session.become_replica(PlayerSlot(1));
    apply_snapshot(&mut mine.session, 1, 0, &snapshot);
    for event in &events {
        apply_event(&mut mine.session, event);
    }
    a.pause();
    a.advance(1.0 / 60.0);
    assert!(a.level_end.is_some() && a.campaign_ending);
    a.coop_leave = Some("the host is gone".to_owned());
    a.advance(1.0 / 60.0);
    assert!(a.coop.is_none());
    a.leave_statistics();
    assert!(a.phase.is_none(), "the sequence went on to the menu");
    crate::save_writer::flush();
    assert!(file.exists(), "the client's own save stays");
    drop_saves(&dir);
    drop_saves(&host_dir);
}

/// T09-855: the other players' weapons are the host's to step, with its pause menu up too.
#[test]
fn the_other_seats_weapons_go_on_behind_the_hosts_pause_menu() {
    use ss2_game::coop::{NetInput, PlayerSlot};
    let (mut a, dir) = playing_with_saves("seats-behind-menu");
    let game = crate::level_session::GameData::from_vfs(Arc::new(ss2_vfs::MemoryVfs::new()));
    a.levels = Arc::new(Levels::new(Some(game.unwrap())));
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Host { port: 0 },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, TEST_ROOM_ID).unwrap());
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("the host plays");
    };
    let slot = PlayerSlot(1);
    assert!(playing.session.seat_player(slot, "Bob"));
    playing
        .session
        .step_seats(&[(slot, NetInput::default())], 0.01);
    a.pause();
    a.advance(1.0 / 60.0);
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("the host plays on");
    };
    assert_eq!(playing.seat_weapons.here().len(), 1, "Bob has his weapons");
    drop_saves(&dir);
}

/// T09-855: Escape on a joined player's loading screen leaves the game, not for a level list with the session alive.
#[test]
fn a_co_op_client_that_backs_out_of_a_loading_level_leaves_the_game() {
    let mut a = app();
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.start_loading(TEST_ROOM_ID);
    a.dispatch(UiInput::Nav(NavInput::Back));
    a.advance(1.0 / 60.0);
    assert!(a.coop.is_none(), "the session is left");
    assert!(a.phase.is_none());
}

/// T09-855: a D-pad direction let go while a movie plays is not held for the menu after it.
#[test]
fn a_direction_let_go_under_a_movie_is_let_go() {
    let mut a = app();
    let up = |pressed| {
        PlatformEvent::Input(InputEvent::GamepadButton {
            pad: GamepadId(0),
            button: GamepadButton::DPadUp,
            pressed,
        })
    };
    a.event(up(true));
    a.movie = Some(crate::movie_screen::MovieScreen::new(Vec::new()));
    a.event(up(false));
    assert_eq!(a.dpad_xy.1, 0.0);
}

/// T03-146: with the name popup over the save list a thumb that rolls on a button is no scroll: the list is not scrollable then.
#[test]
fn the_save_list_is_not_scrolled_by_a_finger_while_a_popup_is_over_it() {
    let mut a = app();
    a.open_slots(ss2_ui::slot_screen::SlotMode::Save);
    assert!(a.menu_context().scrollable);
    let mut screen = a.slots.take().unwrap();
    screen.handle(UiInput::Nav(NavInput::Activate));
    assert!(screen.naming());
    a.slots = Some(screen);
    assert!(!a.menu_context().scrollable);
}

/// T09-855: the quick load from over the save list closes it, whether there is a quick save or not.
#[test]
fn a_quick_load_over_the_save_list_closes_it() {
    let (mut a, dir) = playing_with_saves("quickload-over-list");
    a.pause();
    a.open_slots(ss2_ui::slot_screen::SlotMode::Load);
    a.key_pressed(KeyCode::F9, false);
    assert!(a.slots.is_none() && a.is_playing());
    drop_saves(&dir);
}

/// T09-855: what was carried to a level that was backed out of, or could not be read, goes with it.
#[test]
fn a_level_that_is_not_coming_takes_its_carried_inventory_along() {
    let mut a = app();
    a.pending_carry = Some(PlayerCarry::default());
    a.start_loading(TEST_ROOM_ID);
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(a.pending_carry.is_none(), "backed out of");
    a.pending_carry = Some(PlayerCarry::default());
    a.start_loading("no-such-level");
    // T09-913: a level that was coming with what the player carried goes to the main menu when it fails, not the list.
    let until = Instant::now() + Duration::from_secs(20);
    while matches!(a.phase, Some(Phase::Loading(_))) {
        assert!(Instant::now() < until, "the load never failed");
        a.advance(0.01);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.pending_carry.is_none(), "failed");
}

/// T03-146: with a finger the Back swipe does not take the player out of the campaign's next level while it loads (a thumb that
/// drifts in from the edge); the Escape key of a PC does, as it did.
#[test]
fn a_back_swipe_does_not_leave_the_loading_of_the_campaigns_next_level_for_a_finger() {
    let mut a = app();
    a.pending_carry = Some(PlayerCarry::default());
    a.start_loading(TEST_ROOM_ID);
    a.touch_prefs.enabled = true;
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(matches!(a.phase, Some(Phase::Loading(_))), "still loading");
    assert!(a.pending_carry.is_some() && a.state.scene == Scene::Playing);
    a.touch_prefs.enabled = false;
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(a.pending_carry.is_none() && a.state.scene == Scene::Menu);
}

/// T10-212: nor out of the loading of any other level, and a guest not out of the co-op game; Escape on a PC leaves both.
#[test]
fn a_back_swipe_leaves_no_loading_level_for_a_finger() {
    for guest in [false, true] {
        let mut a = app();
        if guest {
            let args = crate::coop_runtime::CoopArgs {
                role: crate::coop_runtime::CoopRole::Client {
                    addr: "127.0.0.1:9".into(),
                },
                name: "Ann".into(),
                dedicated: false,
                max_players: None,
                password: String::new(),
            };
            a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
        }
        a.start_loading(TEST_ROOM_ID);
        a.touch_prefs.enabled = true;
        a.dispatch(UiInput::Nav(NavInput::Back));
        assert!(matches!(a.phase, Some(Phase::Loading(_))), "{guest}");
        assert!(a.coop_leave.is_none(), "{guest}");
        a.touch_prefs.enabled = false;
        a.dispatch(UiInput::Nav(NavInput::Back));
        assert_eq!(a.coop_leave.is_some(), guest);
        assert_eq!(matches!(a.phase, Some(Phase::Picking(_))), !guest);
    }
}

/// T09-855: a joined player whose level cannot be read leaves the game.
#[test]
fn a_co_op_client_that_cannot_load_the_level_leaves_the_game() {
    let mut a = app();
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.start_loading("no-such-level");
    until_picking(&mut a);
    a.advance(1.0 / 60.0);
    assert!(a.coop.is_none() && a.phase.is_none());
}

fn until_picking(a: &mut App) {
    let until = Instant::now() + Duration::from_secs(20);
    while !matches!(a.phase, Some(Phase::Picking(_))) {
        assert!(Instant::now() < until, "the load never failed");
        a.advance(0.01);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// T08-113: a second co-op game in the same run is not the first one: nobody of that one "has left", nothing said there
/// is on the screen, and the line that was being typed is not open.
#[test]
fn a_second_co_op_game_begins_without_the_first_ones_chat_and_team() {
    let (mut a, dir) = playing_with_saves("second-co-op");
    let host = |a: &mut App| {
        a.coop_menu_args = Some(crate::coop_runtime::CoopArgs {
            role: crate::coop_runtime::CoopRole::Host { port: 0 },
            name: "Ann".into(),
            dedicated: false,
            max_players: None,
            password: String::new(),
        });
        a.start_loading(TEST_ROOM_ID);
        until_playing(a);
        a.advance(1.0 / 60.0);
        assert!(a.coop.is_some());
    };
    let shown = |a: &App| {
        let mut list = DrawList::default();
        a.chat.draw(&mut list);
        list.texts.len()
    };
    host(&mut a);
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("the host plays");
    };
    assert!(
        playing
            .session
            .seat_player(ss2_game::coop::PlayerSlot(1), "Bob")
    );
    a.advance(1.0 / 60.0);
    assert!(shown(&a) > 0, "Bob has joined the game");
    a.chat.open();
    a.leave_game();
    host(&mut a);
    assert_eq!(shown(&a), 0);
    assert!(!a.chat.is_open());
    drop_saves(&dir);
}

/// T08-114: somebody with lives joins a host whose team has run out of them while his "Game over" screen is up: the game
/// goes on, and nothing offers him to put it back to the chapter's start any more.
#[test]
fn a_joiner_ends_the_hosts_game_over_screen() {
    let (mut a, dir) = playing_with_saves("join-ends-game-over");
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Host { port: 0 },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, TEST_ROOM_ID).unwrap());
    force_game_over(&mut a);
    a.pause();
    a.advance(1.0 / 60.0);
    assert_eq!(a.menu.screen(), ss2_ui::ScreenId::GameOver);
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("the host plays");
    };
    assert!(
        playing
            .session
            .seat_player(ss2_game::coop::PlayerSlot(1), "Bob")
    );
    a.advance(1.0 / 60.0);
    assert_eq!(a.menu.screen(), ss2_ui::ScreenId::PauseHost);
    drop_saves(&dir);
}

/// T08-114: one run of the program hosts, joins, plays alone and hosts again: nothing of a game is in the next one.
#[test]
fn a_run_that_hosts_joins_plays_alone_and_hosts_again_mixes_nothing_up() {
    use crate::coop_runtime::{CoopArgs, CoopRole};
    use ss2_game::coop::PlayerSlot;
    let (mut a, dir) = playing_with_saves("one-run");
    a.leave_game();
    let args = |role| CoopArgs {
        role,
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    let play = |a: &mut App| {
        a.state.scene = Scene::Playing;
        a.start_loading(TEST_ROOM_ID);
        until_playing(a);
        a.advance(1.0 / 60.0);
    };
    let menu_role = |a: &mut App| {
        a.pause();
        let screen = a.menu.screen();
        a.state.scene = Scene::Playing;
        screen
    };
    let host = |a: &mut App| {
        a.coop_from_menu = true;
        a.coop_done = false;
        a.coop_menu_args = Some(args(CoopRole::Host { port: 0 }));
    };
    // He hosts, with a guest, friendly fire and no lives left.
    host(&mut a);
    play(&mut a);
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("the host plays");
    };
    assert!(playing.session.seat_player(PlayerSlot(1), "Bob"));
    playing.session.set_coop_friendly_fire(true);
    playing.team_out = true;
    a.advance(1.0 / 60.0);
    assert_eq!(menu_role(&mut a), ss2_ui::ScreenId::PauseHost);
    assert!(!a.coop_status.is_empty());
    a.leave_game();
    // He joins somebody who does not answer.
    a.coop_from_menu = true;
    let client = args(CoopRole::Client {
        addr: "127.0.0.1:9".into(),
    });
    a.begin_coop_wait(&client);
    a.advance(1.0 / 60.0);
    assert!(a.coop.as_ref().is_some_and(|c| c.is_client()));
    a.leave_game();
    // He sets out to host, and backs out while the level loads.
    host(&mut a);
    a.state.scene = Scene::Playing;
    a.start_loading(TEST_ROOM_ID);
    a.dispatch(UiInput::Nav(NavInput::Back));
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(a.phase.is_none(), "at the main menu");
    // He plays alone.
    play(&mut a);
    assert!(a.coop.is_none(), "nobody can join a game of one's own");
    assert!(!session(&a).friendly_fire_on());
    assert!(!session(&a).game_over());
    assert_eq!(session(&a).seated(), [PlayerSlot::HOST]);
    assert!(a.coop_status.is_empty() && a.spectating.is_none());
    assert!(!matches!(
        menu_role(&mut a),
        ss2_ui::ScreenId::PauseHost | ss2_ui::ScreenId::GameOver
    ));
    a.leave_game();
    // And he hosts again.
    host(&mut a);
    play(&mut a);
    assert!(a.coop.as_ref().is_some_and(|c| !c.is_client()));
    assert_eq!(session(&a).seated(), [PlayerSlot::HOST]);
    assert!(!session(&a).friendly_fire_on());
    assert!(matches!(&a.phase, Some(Phase::Playing(p)) if !p.team_out));
    drop_saves(&dir);
}

/// T09-855: a host back at the level list still services its connection.
#[test]
fn a_host_at_the_level_list_keeps_its_connection_going() {
    let mut a = app();
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Host { port: 0 },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, TEST_ROOM_ID).unwrap());
    a.state.scene = Scene::Playing;
    a.phase = Some(Phase::Picking(a.new_picker()));
    let before = a.coop.as_ref().unwrap().idled_at();
    std::thread::sleep(Duration::from_millis(5));
    a.advance(1.0 / 60.0);
    assert!(a.coop.as_ref().unwrap().idled_at() > before);
}

/// A test room not yet on its GPU, an offscreen one, so that it can be entered; `None` on a machine without any.
fn entering_room(a: &mut App) -> Option<std::sync::MutexGuard<'static, ()>> {
    let gpu = crate::test_frames::gpu_guard();
    let renderer = ss2_render::Renderer::new_offscreen((64, 64)).ok()?;
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(a);
    a.renderer = Some(renderer);
    Some(gpu)
}

/// T09-855: with the pause menu up over a level that waits for a press (a phone's notification shade), a touch is the
/// menu's and does not start the level behind it.
#[test]
fn a_press_on_the_pause_menu_does_not_start_the_level_behind_it() {
    let mut a = app();
    let Some(_gpu) = entering_room(&mut a) else {
        return;
    };
    a.start_key = entry::StartKey::Wanted;
    assert!(a.enter_step(None).unwrap() && a.entering());
    a.start_key = entry::StartKey::Asked;
    a.pause();
    let tap = PlatformEvent::Input(InputEvent::Touch {
        id: 1,
        phase: ss2_platform_api::TouchPhase::Started,
        x: 1.0,
        y: 1.0,
    });
    assert!(!a.start_event(&tap));
    assert!(a.start_key == entry::StartKey::Asked);
}

/// T03-146: a finger put down on the loading screen starts nothing, not even to scroll the description: the level starts when it
/// lifts without having moved.
#[test]
fn a_finger_on_the_loading_screen_starts_the_level_when_it_lifts_in_place() {
    use ss2_platform_api::TouchPhase::{Ended, Moved, Started};
    let mut a = app();
    let Some(_gpu) = entering_room(&mut a) else {
        return;
    };
    a.start_key = entry::StartKey::Wanted;
    assert!(a.enter_step(None).unwrap() && a.entering());
    a.start_key = entry::StartKey::Asked;
    let touch = |phase, x, y| PlatformEvent::Input(InputEvent::Touch { id: 1, phase, x, y });
    assert!(a.start_event(&touch(Started, 100.0, 100.0)));
    assert!(
        a.start_key == entry::StartKey::Asked,
        "landing starts nothing"
    );
    // A drag along the description: it scrolls, and the lift starts nothing either.
    assert!(a.start_event(&touch(Moved, 100.0, 300.0)));
    assert!(a.start_event(&touch(Ended, 100.0, 300.0)));
    assert!(a.start_key == entry::StartKey::Asked, "a drag is no tap");
    // A tap starts it when it lifts.
    assert!(a.start_event(&touch(Started, 100.0, 100.0)));
    assert!(a.start_event(&touch(Moved, 102.0, 101.0)));
    assert!(a.start_key == entry::StartKey::Asked);
    assert!(a.start_event(&touch(Ended, 102.0, 101.0)));
    assert!(
        a.start_key == entry::StartKey::Off,
        "the lift starts the level"
    );
}

/// T09-855: the mouse moved over the loading screen does not turn the view in the level's first frame.
#[test]
fn what_gathered_while_a_level_was_entered_is_dropped() {
    let mut a = app();
    let Some(_gpu) = entering_room(&mut a) else {
        return;
    };
    a.start_key = entry::StartKey::Off;
    a.event(PlatformEvent::Input(InputEvent::MouseMotion {
        dx: 50.0,
        dy: 20.0,
    }));
    let until = Instant::now() + Duration::from_secs(60);
    while a.enter_step(None).unwrap() {
        assert!(Instant::now() < until, "the level is never entered");
    }
    assert_eq!(a.controls.frame(0.016).look, ss2_core::math::Vec2::ZERO);
}

/// T09-855: a loading screen's arrow let go under the pause menu (the releases of a lost focus) is let go.
#[test]
fn an_arrow_of_the_loading_screen_let_go_under_the_menu_is_let_go() {
    let mut a = app();
    a.start_loading(TEST_ROOM_ID);
    a.loading_screen.overflow();
    let arrow = |pressed| {
        PlatformEvent::Input(InputEvent::Key {
            key: KeyCode::ArrowDown,
            pressed,
            repeat: false,
        })
    };
    assert!(a.start_event(&arrow(true)) && a.loading_screen.arrow_held());
    a.state.scene = Scene::Menu;
    assert!(!a.start_event(&arrow(true)), "a press is the menu's");
    a.start_event(&arrow(false));
    assert!(!a.loading_screen.arrow_held());
}

/// T09-855: a weapon key pressed on the loading screen is not the game's, so its release later switches nothing.
#[test]
fn a_weapon_key_pressed_on_the_loading_screen_is_not_the_games() {
    let mut a = app();
    let Some(_gpu) = entering_room(&mut a) else {
        return;
    };
    a.start_key = entry::StartKey::Wanted;
    assert!(a.enter_step(None).unwrap() && a.entering());
    a.start_key = entry::StartKey::Off;
    a.event(PlatformEvent::Input(InputEvent::Key {
        key: KeyCode::B,
        pressed: true,
        repeat: false,
    }));
    let next = ss2_platform_api::Binding::Key(KeyCode::B);
    assert!(a.controls.is_weapon_key(next) && a.is_playing());
    assert!(a.controls.weapon_event(next, false, false).is_none());
}

/// T09-855: Alt+Tab with the button held over a menu's row does not choose it.
#[test]
fn a_press_on_a_menu_ended_by_a_lost_focus_chooses_nothing() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.pause();
    let click = |a: &mut App, at| {
        a.dispatch(UiInput::PointerPressed(at));
        a.dispatch(UiInput::PointerReleased(at));
    };
    // The first thing from the top that a click chooses: "Resume".
    let resume = (0..96)
        .map(|i| ss2_ui::Vec2 {
            x: ss2_ui::geometry::CANVAS_W / 2.0,
            y: ss2_ui::geometry::CANVAS_H * i as f32 / 96.0,
        })
        .find(|&at| {
            click(&mut a, at);
            a.state.scene == Scene::Playing
        })
        .expect("the pause menu has a row that resumes");
    a.pause();
    a.dispatch(UiInput::PointerPressed(resume));
    a.event(PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(
        false,
    )));
    a.dispatch(UiInput::PointerReleased(resume));
    assert_eq!(a.state.scene, Scene::Menu);
}

/// T02-044: the frame that makes an entry and the one that reads the HUD's pictures do no step of the level.
#[test]
fn an_entry_gives_its_start_and_the_huds_pictures_a_frame_each() {
    use super::entry::Turn;
    assert_eq!(
        [0, 1, 2, u8::MAX].map(Turn::of),
        [Turn::Made, Turn::Hud, Turn::Work, Turn::Work]
    );
}

fn held(key: KeyCode) -> ScriptStep {
    InputEvent::Key {
        key,
        pressed: true,
        repeat: true,
    }
    .into()
}

#[test]
fn a_held_enter_or_escape_acts_once_a_press() {
    let mut a = app();
    a.menu.set_original(true);
    a.menu.open_main();
    // OPTIONS is the fourth row of the main menu.
    for _ in 0..3 {
        run_script(&mut a, tap(KeyCode::ArrowDown));
    }
    let main = a.menu_place();
    let mut hub = main.clone();
    for enter in [KeyCode::NumpadEnter, KeyCode::Enter] {
        assert_eq!(a.menu_place(), main);
        run_script(&mut a, [key(enter, true)]);
        hub = a.menu_place();
        assert_ne!(hub, main);
        run_script(&mut a, [held(enter), held(enter)]);
        assert_eq!(a.menu_place(), hub, "a held {enter:?} went on choosing");
        run_script(&mut a, [key(enter, false)]);
        if enter == KeyCode::NumpadEnter {
            run_script(&mut a, tap(KeyCode::Escape));
        }
    }
    // Esc and Backspace that went down in the menu, still held.
    a.menu_keys.extend([KeyCode::Escape, KeyCode::Backspace]);
    run_script(&mut a, [held(KeyCode::Escape), held(KeyCode::Backspace)]);
    assert_eq!(a.menu_place(), hub, "a held Back went on going back");
    run_script(&mut a, tap(KeyCode::Escape));
    assert_ne!(a.menu_place(), hub);
}

#[test]
fn a_held_escape_does_not_pause_the_game_again() {
    let mut a = app();
    let Some(_room) = entering_room(&mut a) else {
        return;
    };
    until_playing(&mut a);
    run_script(&mut a, [held(KeyCode::Escape)]);
    assert!(a.is_playing(), "a repeat of Escape paused the game");
}

#[test]
fn back_is_silent_on_the_main_menu_and_on_a_yes_no_popup() {
    let mut a = app();
    a.menu.set_original(true);
    a.menu.open_main();
    let back = UiInput::Nav(NavInput::Back);
    let swallowed = |a: &mut App| {
        let (before, asked) = (a.menu_place(), a.asks_yes_or_no());
        a.take_input(back);
        a.swallows_back(before.as_ref(), asked)
    };
    assert!(swallowed(&mut a), "the main menu");
    // QUIT is the last row, and asks first.
    run_script(&mut a, tap(KeyCode::ArrowUp));
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(a.asks_yes_or_no());
    assert!(swallowed(&mut a), "the popup");
    assert!(a.asks_yes_or_no(), "Back does not answer it");
    let mut a = app();
    a.menu.set_original(true);
    a.menu.open_main();
    for _ in 0..3 {
        run_script(&mut a, tap(KeyCode::ArrowDown));
    }
    run_script(&mut a, tap(KeyCode::Enter));
    assert!(!swallowed(&mut a), "leaving the options sounds");
}

/// Run `a` as if in a window of the menus' own size, with the mouse over the middle of the main menu's row `row`.
fn pointer_over_row(a: &mut App, row: usize) {
    let r = a.menu.item_rects()[row];
    a.cursor = Vec2 {
        x: r.x + r.w * 0.5,
        y: r.y + r.h * 0.5,
    };
}

#[test]
fn a_mouse_clicks_as_it_goes_down_and_a_finger_as_it_is_lifted() {
    let button = |pressed| -> ScriptStep {
        InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
        .into()
    };
    let menu = || {
        let mut a = app();
        a.menu.set_original(true);
        a.menu.open_main();
        a.test_canvas = Canvas::fit(ss2_ui::CANVAS_W as u32, ss2_ui::CANVAS_H as u32);
        // OPTIONS.
        pointer_over_row(&mut a, 3);
        a
    };
    let mut a = menu();
    run_script(&mut a, [button(true)]);
    assert_eq!(a.menu.screen(), ScreenId::Options, "a mouse's press");
    let hub = a.menu_place();
    run_script(&mut a, [button(false)]);
    assert_eq!(a.menu_place(), hub, "its release says nothing");

    let mut a = menu();
    a.finger_click = true;
    run_script(&mut a, [button(true)]);
    assert_eq!(a.menu.screen(), ScreenId::Title, "a finger landing");
    run_script(&mut a, [button(false)]);
    assert_eq!(a.menu.screen(), ScreenId::Options);
}

#[test]
fn after_a_click_the_row_under_the_resting_pointer_has_the_focus() {
    let mut a = app();
    a.menu.set_original(true);
    a.menu.open_main();
    a.test_canvas = Canvas::fit(ss2_ui::CANVAS_W as u32, ss2_ui::CANVAS_H as u32);
    let rows = a.menu.item_rects();
    // QUIT, the last row, asks first; its "no" lies over another row.
    run_script(&mut a, tap(KeyCode::ArrowUp));
    run_script(&mut a, tap(KeyCode::Enter));
    let grid = || {
        (0..1080).step_by(8).flat_map(|y| {
            (0..1920).step_by(8).map(move |x| Vec2 {
                x: x as f32,
                y: y as f32,
            })
        })
    };
    let (no, row) = grid()
        .find_map(|p| {
            let row = rows.iter().position(|r| r.contains(p))?;
            run_script(&mut a, tap(KeyCode::ArrowLeft));
            let yes = a.menu.question_focus();
            a.take_input(UiInput::PointerMoved(p));
            (yes == Some(true) && a.menu.question_focus() == Some(false)).then_some((p, row))
        })
        .expect("a \"no\" over a row");
    assert_ne!(row, rows.len() - 1);
    a.cursor = no;
    run_script(
        &mut a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        }
        .into()],
    );
    assert!(a.menu.question().is_none());
    assert_eq!(a.menu.focused(), Some(row));
}

#[test]
fn a_button_let_go_that_did_not_go_down_on_the_menu_moves_no_focus() {
    let mut a = app();
    a.menu.set_original(true);
    a.menu.open_main();
    a.test_canvas = Canvas::fit(ss2_ui::CANVAS_W as u32, ss2_ui::CANVAS_H as u32);
    pointer_over_row(&mut a, 3);
    let focus = a.menu.focused();
    assert_ne!(focus, Some(3));
    // The fire button of a game a menu has opened over.
    run_script(
        &mut a,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: false,
        }
        .into()],
    );
    assert_eq!(a.menu.focused(), focus);
}

#[test]
fn a_folder_dropped_on_the_wizard_is_checked_and_a_drop_without_a_wizard_does_nothing() {
    let drop = |p: &str| -> ScriptStep { InputEvent::FileDropped(PathBuf::from(p)).into() };
    // No wizard: nothing happens (and nothing panics).
    let mut a = app();
    assert!(a.wizard.is_none());
    run_script(&mut a, [drop("D:/Serious Sam 2"), ScriptStep::Frame]);
    assert!(a.wizard.is_none());
    assert_eq!(a.menu.screen(), ScreenId::Main);
    // A wizard: the drop starts a check of that folder (the canned host reports it usable).
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let dir = PathBuf::from("D:/Found/Serious Sam 2");
    let mut a = app();
    a.wizard = Some(canned_scene(
        ss2_ui::data_wizard::DataWizard::new(None),
        &dir,
        &opened,
    ));
    settle_wizard(&mut a);
    let dropped = PathBuf::from("D:/Dropped/Serious Sam 2");
    run_script(&mut a, [drop("D:/Dropped/Serious Sam 2")]);
    settle_wizard(&mut a);
    let wizard = a.wizard.as_ref().unwrap().wizard();
    assert_eq!(wizard.view(), ss2_ui::data_wizard::WizardView::Result);
    assert_eq!(wizard.report().unwrap().dir, dropped);
}

/// T09-869: during a scene the team's marks and the names of the others stood where the player's own view had them, over
/// a picture that is seen from elsewhere.
#[test]
fn a_scene_has_no_names_or_marks_of_the_players_own_view() {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    let Some(Phase::Playing(p)) = &mut a.phase else {
        panic!("no level");
    };
    let record = ss2_sim::Record::new(1, "SCameraEntity");
    let made = p.session.gameplay_mut().spawn_records(&[record]);
    let camera = made.entities[0].1.expect("a camera");
    let clip = ss2_format_ans::Animation {
        name: "Default".into(),
        first_frame: 0,
        last_frame: 30,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: Vec::new(),
    };
    let world = p.session.gameplay_mut();
    world.set_camera_animations(camera, vec![clip]);
    let view = p.session.camera();
    let ahead = view.position + view.forward() * 10.0;
    p.ping_marks
        .add(ss2_game::coop::PlayerSlot(1), "Ann", ahead, false);
    p.ping_marks.update(0.0, &view, 1.5);
    a.name_tags = vec![crate::name_tags::NameTag {
        at: (0.5, 0.5),
        text: "Bo".into(),
        alpha: 1.0,
        health: 1.0,
        over: 0.0,
    }];
    let drawn = |a: &mut App| {
        a.draw_list = Default::default();
        a.draw_team_marks(ss2_ui::Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        });
        a.draw_list.texts.len()
    };
    assert_eq!(drawn(&mut a), 3, "the mark, its words and the name");
    let world = |a: &mut App, plays: bool| match &mut a.phase {
        Some(Phase::Playing(p)) if plays => {
            let started = p.session.gameplay_mut();
            assert!(started.replica_camera_start(camera, "Default"));
        }
        Some(Phase::Playing(p)) => p.session.gameplay_mut().replica_camera_stop(),
        _ => panic!("no level"),
    };
    world(&mut a, true);
    assert_eq!(drawn(&mut a), 0);
    world(&mut a, false);
    assert_eq!(drawn(&mut a), 3);
}

/// T09-912: the time a save file says it was written, set by hand so that an order of saves can be made without waiting.
fn written_at(path: &std::path::Path, when: std::time::SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(when))
        .unwrap();
}

/// T09-912: leave the game for the main menu the way "Quit" does.
fn to_the_main_menu(a: &mut App) {
    a.leave_game();
    a.state.scene = Scene::Menu;
    a.menu.open_main();
}

/// T09-912: "New Game" over the campaign's automatic save asks first; only "yes" starts a game, "no" keeps the save.
#[test]
fn a_new_game_asks_before_it_takes_over_the_automatic_save() {
    let (mut a, dir) = playing_with_saves("new-game-asks");
    crate::save_writer::flush();
    let file = dir.join(saves::AUTO_SAVE);
    assert!(file.exists());
    let before = std::fs::read(&file).unwrap();
    to_the_main_menu(&mut a);
    assert!(a.menu.replaces_autosave());
    let nav = |a: &mut App, n| a.dispatch(UiInput::Nav(n));
    a.menu.open_single();
    nav(&mut a, NavInput::Down);
    nav(&mut a, NavInput::Activate);
    assert_eq!(a.menu.screen(), ScreenId::Difficulty);
    nav(&mut a, NavInput::Activate);
    assert!(a.menu.question().is_some(), "it asks first");
    assert!(a.phase.is_none(), "nothing started");
    // "No" (the focus it opens on) keeps everything.
    nav(&mut a, NavInput::Activate);
    assert!(a.menu.question().is_none() && a.phase.is_none());
    crate::save_writer::flush();
    assert_eq!(std::fs::read(&file).unwrap(), before);
    // "Yes" starts the campaign.
    nav(&mut a, NavInput::Activate);
    nav(&mut a, NavInput::Left);
    nav(&mut a, NavInput::Activate);
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
    assert!(!a.custom_run);
    drop_saves(&dir);
}

/// T09-912: without an automatic save there is nothing to lose and nothing is asked.
#[test]
fn a_new_game_without_an_automatic_save_asks_nothing() {
    let (mut a, dir) = playing_with_saves("new-game-no-save");
    crate::save_writer::flush();
    let _ = std::fs::remove_file(dir.join(saves::AUTO_SAVE));
    to_the_main_menu(&mut a);
    assert!(!a.menu.replaces_autosave());
    a.menu.open_single();
    let nav = |a: &mut App, n| a.dispatch(UiInput::Nav(n));
    nav(&mut a, NavInput::Activate);
    assert_eq!(a.menu.screen(), ScreenId::Difficulty);
    nav(&mut a, NavInput::Activate);
    assert!(matches!(a.phase, Some(Phase::Loading(_))), "it starts");
    drop_saves(&dir);
}

/// T09-912: a level picked on its own writes no automatic save: the campaign's stays as it was, and "Continue" still
/// offers it.
#[test]
fn a_custom_level_leaves_the_campaigns_automatic_save_alone() {
    let (mut a, dir) = playing_with_saves("custom-level");
    crate::save_writer::flush();
    let file = dir.join(saves::AUTO_SAVE);
    assert!(file.exists());
    let before = std::fs::read(&file).unwrap();
    written_at(
        &file,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
    );
    to_the_main_menu(&mut a);
    // As the set-up screen's "start game" does for a picked level.
    a.pending_carry = None;
    a.start_loading(TEST_ROOM_ID);
    a.custom_run = true;
    until_playing(&mut a);
    a.autosave();
    a.autosave_due = true;
    a.advance(0.01);
    a.autosave_next_level(TEST_ROOM_ID, PlayerCarry::default());
    crate::save_writer::flush();
    assert_eq!(std::fs::read(&file).unwrap(), before, "the same bytes");
    let when = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert_eq!(
        when,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
        "not written at all"
    );
    // "Continue" is the campaign's save.
    to_the_main_menu(&mut a);
    assert_eq!(a.continue_saves().next(), Some(file));
    drop_saves(&dir);
}

/// T09-912: a loaded game of the campaign's automatic saves is the campaign again; a quick load in a custom level is not.
#[test]
fn a_custom_level_stays_one_through_a_quick_load_and_the_campaign_returns_with_its_save() {
    let (mut a, dir) = playing_with_saves("custom-level-load");
    crate::save_writer::flush();
    a.custom_run = true;
    a.quick_save();
    crate::save_writer::flush();
    a.quick_load();
    assert!(a.custom_run, "a quick save of a custom level");
    until_playing(&mut a);
    let file = dir.join(saves::AUTO_SAVE);
    assert!(a.load_save(Some(file)).is_ok());
    assert!(!a.custom_run, "the campaign's save");
    until_playing(&mut a);
    to_the_main_menu(&mut a);
    // T09-920: the save written last is the custom level's, and it says so.
    a.continue_game();
    assert!(a.custom_run, "from the menu too it is a custom level");
    until_playing(&mut a);
    // One of the campaign's, loaded in a custom level, is the campaign again.
    a.custom_run = false;
    a.quick_save();
    crate::save_writer::flush();
    a.custom_run = true;
    a.quick_load();
    assert!(!a.custom_run, "a quick save of the campaign");
    drop_saves(&dir);
    let _ = std::fs::remove_file(dir.join(saves::QUICK_SAVE));
}

/// T09-920: a custom level that is left (the window closed, the phone's Home) has a file of its own, "Continue" goes on in it, and
/// neither takes the campaign's automatic saves.
#[test]
fn a_custom_level_that_was_left_is_no_campaign_when_it_goes_on() {
    let (mut a, dir) = playing_with_saves("custom-level-left");
    crate::save_writer::flush();
    a.save_where_left_off();
    crate::save_writer::flush();
    let campaign = [saves::AUTO_SAVE, saves::LEFT_OFF_SAVE].map(|file| dir.join(file));
    let long_ago = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    for file in &campaign {
        written_at(file, long_ago);
    }
    let untouched = |when: &str| {
        crate::save_writer::flush();
        for file in &campaign {
            let written = std::fs::metadata(file).unwrap().modified().unwrap();
            assert_eq!(written, long_ago, "{when}: {}", file.display());
        }
    };
    to_the_main_menu(&mut a);
    a.start_loading(TEST_ROOM_ID);
    a.custom_run = true;
    until_playing(&mut a);
    a.save_where_left_off();
    untouched("it is left");
    let left = dir.join("custom_left_off.ss2save");
    assert!(left.exists());

    // The next start of the game.
    to_the_main_menu(&mut a);
    assert_eq!(a.continue_saves().next(), Some(left.clone()));
    a.continue_game();
    until_playing(&mut a);
    assert!(a.custom_run);
    a.autosave();
    a.autosave_next_level(TEST_ROOM_ID, PlayerCarry::default());
    a.save_where_left_off();
    untouched("it goes on");
    // Its end takes its own file and no other.
    a.finish_campaign();
    untouched("it is over");
    assert!(!left.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

fn host_args() -> crate::coop_runtime::CoopArgs {
    crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Host { port: 0 },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    }
}

/// T09-912: a hosted game writes its own automatic saves, "Continue" does not offer them, and the end of the hosted
/// campaign removes only them.
#[test]
fn a_hosted_game_has_automatic_saves_of_its_own() {
    let (mut a, dir) = playing_with_saves("host-saves");
    crate::save_writer::flush();
    let single = dir.join(saves::AUTO_SAVE);
    assert!(single.exists());
    written_at(
        &single,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
    );
    let game = crate::level_session::GameData::from_vfs(Arc::new(ss2_vfs::MemoryVfs::new()));
    a.levels = Arc::new(Levels::new(Some(game.unwrap())));
    a.coop = Some(crate::coop_app::CoopApp::start(&host_args(), TEST_ROOM_ID).unwrap());
    a.autosave();
    a.save_where_left_off();
    crate::save_writer::flush();
    let (hosted, hosted_left) = (
        dir.join(saves::COOP_AUTO_SAVE),
        dir.join(saves::COOP_LEFT_OFF_SAVE),
    );
    assert!(hosted.exists() && hosted_left.exists());
    assert!(!dir.join(saves::LEFT_OFF_SAVE).exists());
    assert_eq!(
        std::fs::metadata(&single).unwrap().modified().unwrap(),
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
        "the single player's save is untouched"
    );
    // The hosted ones are newer, and "Continue" does not take them.
    assert_eq!(a.continue_saves().next(), Some(single.clone()));
    // Its end removes its own.
    a.finish_campaign();
    crate::save_writer::flush();
    assert!(!hosted.exists() && !hosted_left.exists());
    assert!(single.exists(), "the single player's save stays");
    drop_saves(&dir);
}

/// T09-952: F6 of a host does not take the single player's quick save, "Continue" does not offer it, and F9 finds it while he
/// hosts; before there is one, F9 loads the shared one.
#[test]
fn a_host_has_a_quick_save_of_its_own() {
    let (mut a, dir) = playing_with_saves("host-quick");
    a.quick_save();
    crate::save_writer::flush();
    let single = dir.join(saves::QUICK_SAVE);
    let before = std::fs::read(&single).unwrap();
    a.coop = Some(crate::coop_app::CoopApp::start(&host_args(), TEST_ROOM_ID).unwrap());
    assert_eq!(a.quick_loaded(), Some(single.clone()), "none of its own");
    a.quick_save();
    crate::save_writer::flush();
    let hosted = dir.join(saves::COOP_QUICK_SAVE);
    assert!(hosted.exists());
    assert_eq!(std::fs::read(&single).unwrap(), before, "untouched");
    assert!(a.continue_saves().all(|path| path != hosted));
    assert_eq!(a.quick_loaded(), Some(hosted));
    a.coop = None;
    assert_eq!(a.quick_loaded(), Some(single), "played alone again");
    drop_saves(&dir);
}

/// T09-912: closing the window in a game keeps where the player stood, and the write is done before the loop ends.
#[test]
fn closing_the_window_in_a_game_saves_where_the_player_left_off() {
    let (mut a, dir) = playing_with_saves("close-saves");
    crate::save_writer::flush();
    let file = dir.join(saves::LEFT_OFF_SAVE);
    assert!(!file.exists());
    let report = run_script(&mut a, [LifecycleEvent::CloseRequested.into()]);
    assert!(report.exited);
    // No `crate::save_writer::flush()` here: it is on disk at the close.
    assert!(file.exists(), "where the player left off");
    assert!(ss2_game::save_game::SaveInfo::read(&file).is_ok());
    let _ = std::fs::remove_file(&file);
    drop_saves(&dir);
}

/// T03-175: Command+Q on a Mac ends the program with no word of a closed window; the game's own "Quit" is no such end.
#[test]
fn a_program_that_ends_by_itself_saves_where_the_player_left_off() {
    let (mut a, dir) = playing_with_saves("quit-saves");
    crate::save_writer::flush();
    let file = dir.join(saves::LEFT_OFF_SAVE);
    a.exit = true;
    a.exiting();
    assert!(!file.exists(), "the player was asked");
    a.exit = false;
    a.exiting();
    assert!(file.exists(), "where the player left off");
    let _ = std::fs::remove_file(&file);
    drop_saves(&dir);
}

/// T10-228: Enter closed a field with Ctrl still down (Ctrl+V, Enter), and Ctrl was let go outside of it: it counted as held in the next
/// field, where a "v" pasted again.
#[test]
fn a_ctrl_let_go_after_the_field_closed_is_not_held_in_the_next_one() {
    let key = |key, pressed| InputEvent::Key {
        key,
        pressed,
        repeat: false,
    };
    let mut a = app();
    a.wizard_keys = WizardKeys::new(Box::new(ss2_platform_api::MockClipboard::with_text(
        "10.0.0.2",
    )));
    // In the field.
    a.event(key(KeyCode::ControlLeft, true).into());
    a.wizard_keys.map(&key(KeyCode::ControlLeft, true), true);
    let pasted = a.wizard_keys.map(&key(KeyCode::V, true), true);
    assert_eq!(pasted, Some(WizardInput::Text("10.0.0.2".into())));
    // Outside of any.
    a.event(key(KeyCode::ControlLeft, false).into());
    // In the next one.
    assert_eq!(a.wizard_keys.map(&key(KeyCode::V, true), true), None);
    let typed = a.wizard_keys.map(&InputEvent::Text("v".into()), true);
    assert_eq!(typed, Some(WizardInput::Text("v".into())));
}

/// T03-174: a closed terminal or Ctrl+C ends the game as a closed window does; it was gone with nothing kept.
#[test]
fn a_stop_from_outside_saves_where_the_player_left_off() {
    let (mut a, dir) = playing_with_saves("stop-saves");
    crate::save_writer::flush();
    let file = dir.join(saves::LEFT_OFF_SAVE);
    a.stop_asked
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let report = run_script(&mut a, [ScriptStep::Frame]);
    assert!(report.exited);
    assert!(file.exists(), "where the player left off");
    let _ = std::fs::remove_file(&file);
    drop_saves(&dir);
}

/// T09-912: a joined player's close writes nothing.
#[test]
fn closing_the_window_saves_nothing_for_a_client() {
    let (mut a, dir) = playing_with_saves("close-no-save");
    crate::save_writer::flush();
    let file = dir.join(saves::LEFT_OFF_SAVE);
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    let report = run_script(&mut a, [LifecycleEvent::CloseRequested.into()]);
    assert!(report.exited);
    crate::save_writer::flush();
    assert!(!file.exists() && !dir.join(saves::COOP_LEFT_OFF_SAVE).exists());
    a.coop = None;
    drop_saves(&dir);
}

/// T09-912: the game-over screen's Restart Level asks first, and only "yes" loads the level again.
#[test]
fn restart_level_on_the_game_over_screen_asks_first() {
    let (mut a, dir) = playing_with_saves("restart-level-asks");
    a.menu.open_game_over();
    a.state.scene = Scene::Menu;
    let nav = |a: &mut App, n| a.dispatch(UiInput::Nav(n));
    nav(&mut a, NavInput::Down);
    nav(&mut a, NavInput::Activate);
    assert!(a.menu.question().is_some());
    assert!(matches!(a.phase, Some(Phase::Playing(_))), "not restarted");
    nav(&mut a, NavInput::Activate);
    assert!(a.menu.question().is_none() && matches!(a.phase, Some(Phase::Playing(_))));
    nav(&mut a, NavInput::Activate);
    nav(&mut a, NavInput::Left);
    nav(&mut a, NavInput::Activate);
    assert!(matches!(a.phase, Some(Phase::Loading(_))), "restarted");
    drop_saves(&dir);
}

/// T09-912: a save of the level the campaign ended in, made before the end, is not what "Continue" offers; one made later
/// is, and none of the player's own saves is removed.
#[test]
fn continue_does_not_drop_into_the_arena_of_a_finished_campaign() {
    let (mut a, dir) = playing_with_saves("campaign-end-continue");
    crate::save_writer::flush();
    a.quick_save();
    crate::save_writer::flush();
    let quick = dir.join(saves::QUICK_SAVE);
    assert!(quick.exists());
    a.finish_campaign();
    assert!(quick.exists(), "the player's own save stays");
    assert!(!dir.join(saves::AUTO_SAVE).exists());
    assert_eq!(
        std::fs::read_to_string(dir.join(saves::CAMPAIGN_END)).unwrap(),
        TEST_ROOM_ID
    );
    assert_eq!(a.continue_saves().next(), None);
    assert!(!a.menu.replaces_autosave());
    // A save made after the end is a new game's.
    let end = std::fs::metadata(dir.join(saves::CAMPAIGN_END))
        .unwrap()
        .modified()
        .unwrap();
    written_at(&quick, end + Duration::from_secs(5));
    assert_eq!(a.continue_saves().next(), Some(quick.clone()));
    let _ = std::fs::remove_file(&quick);
    let _ = std::fs::remove_file(dir.join(saves::CAMPAIGN_END));
    drop_saves(&dir);
}

/// T09-912: "Continue" goes past a newest file that cannot be read, to the newest that can.
#[test]
fn continue_passes_over_a_save_that_cannot_be_read() {
    let (mut a, dir) = playing_with_saves("continue-unreadable");
    crate::save_writer::flush();
    let good = dir.join(saves::AUTO_SAVE);
    written_at(
        &good,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000),
    );
    // Newest: a file that is not a save; then a whole save of a level this game does not have.
    let junk = dir.join("junk.ss2save");
    std::fs::write(&junk, b"not a save").unwrap();
    written_at(
        &junk,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(3_000),
    );
    let mut other = SaveGame::read(&good).unwrap();
    other.info.level_id = "no_such_level".to_string();
    let missing = dir.join("missing.ss2save");
    other.write(&missing).unwrap();
    written_at(
        &missing,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(2_000),
    );
    to_the_main_menu(&mut a);
    assert!(
        a.menu.screen() == ScreenId::MainContinue,
        "Continue is offered"
    );
    assert_eq!(
        a.continue_saves().collect::<Vec<_>>(),
        vec![missing.clone(), good.clone()],
        "the header of junk does not read"
    );
    a.continue_game();
    assert!(
        matches!(a.phase, Some(Phase::Loading(_))),
        "the good one loads"
    );
    assert!(a.slots.is_none());
    // T09-926: of the whole save he is told, and one of his own stays where it is.
    let told = crate::save_writer::take_problems(&dir);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("A newer save was not loaded: "));
    assert!(missing.exists());
    // With only the unreadable ones left, the player is told.
    to_the_main_menu(&mut a);
    std::fs::remove_file(&good).unwrap();
    a.continue_game();
    assert!(a.phase.is_none());
    assert!(a.slots.is_some(), "the list opens with the reason");
    let _ = std::fs::remove_file(&junk);
    let _ = std::fs::remove_file(&missing);
    drop_saves(&dir);
}

/// T09-926: the campaign is won as its end begins: closed during the last films, the game does not go back to the last fight.
#[test]
fn a_campaign_closed_during_its_last_films_is_finished() {
    for custom in [false, true] {
        let (mut a, dir) = playing_with_saves("closed-at-the-end");
        crate::save_writer::flush();
        a.custom_run = custom;
        a.finish_level(LevelOver {
            next: None,
            missing: None,
            end_movie: Some("END.ogv".to_string()),
        });
        assert!(a.campaign_ending && a.level_end.is_some());
        run_script(&mut a, [LifecycleEvent::CloseRequested.into()]);
        let auto = dir.join(saves::AUTO_SAVE);
        assert!(auto.exists());
        let offered = custom.then_some(auto);
        assert_eq!(a.continue_saves().next(), offered, "custom: {custom}");
        drop_saves(&dir);
    }
}

/// T09-926: an automatic save "Continue" had to pass over (its mod is off) becomes one of the list, so that the next automatic
/// save does not replace it; back in reach it is the newest again.
#[test]
fn an_automatic_save_that_was_passed_over_is_kept() {
    let (mut a, dir) = playing_with_saves("passed-over");
    a.quick_save();
    crate::save_writer::flush();
    let at = |s| std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(s);
    written_at(&dir.join(saves::QUICK_SAVE), at(1_000));
    let auto = dir.join(saves::AUTO_SAVE);
    let mut other = SaveGame::read(&auto).unwrap();
    other.info.level_id = "a_level_of_a_mod".to_string();
    other.write(&auto).unwrap();
    written_at(&auto, at(2_000));
    to_the_main_menu(&mut a);
    crate::save_writer::take_problems(&dir);
    a.continue_game();
    assert!(a.pending_load.is_some(), "the quick save loads");
    assert_eq!(crate::save_writer::take_problems(&dir).len(), 1);
    let kept = dir.join("save_0001.ss2save");
    assert!(!auto.exists());
    assert_eq!(
        SaveGame::read(&kept).unwrap().info.level_id,
        "a_level_of_a_mod"
    );
    assert_eq!(a.continue_saves().next(), Some(kept));
    drop_saves(&dir);
}

/// T09-912: a custom level played to the campaign's end is not the campaign: its end takes neither the campaign's automatic
/// save away nor makes "Continue" skip it.
#[test]
fn the_end_of_a_custom_level_leaves_the_campaigns_save_and_continue_alone() {
    let (mut a, dir) = playing_with_saves("custom-end");
    crate::save_writer::flush();
    let file = dir.join(saves::AUTO_SAVE);
    assert!(file.exists());
    a.custom_run = true;
    a.finish_campaign();
    crate::save_writer::flush();
    assert!(file.exists(), "the campaign's save stays");
    assert!(!dir.join(saves::CAMPAIGN_END).exists());
    assert_eq!(a.continue_saves().next(), Some(file));
    drop_saves(&dir);
}

/// The reload key and the hand grenade's go down.
fn hand_keys() -> [ScriptStep; 2] {
    [KeyCode::R, KeyCode::Period].map(|code| key(code, true))
}

/// T08-025b: a guest's game is recorded and then watched in a program that knows no host: the level loads, the recorded player walks
/// where he walked whatever the watcher presses, and at the end the screen says so.
#[test]
fn a_recorded_co_op_game_is_watched_again() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .unwrap()
        .port();
    let args = |role| crate::coop_runtime::CoopArgs {
        role,
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    let client = |addr: String| args(crate::coop_runtime::CoopRole::Client { addr });
    let mut host = app();
    host.coop_from_menu = true;
    host.coop_menu_args = Some(args(crate::coop_runtime::CoopRole::Host { port }));
    host.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut host);
    let mut guest = app();
    guest.begin_coop_wait(&client(format!("127.0.0.1:{port}")));
    guest.coop.as_mut().unwrap().record_for_test(dir.path());
    let me = ss2_game::coop::PlayerSlot(1);
    let feet = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) if p.session.is_replica() => {
            p.session.player_info(me).map(|i| i.feet)
        }
        _ => None,
    };
    let until = Instant::now() + Duration::from_secs(30);
    let mut walked = Vec::new();
    while walked.len() < 120 {
        assert!(Instant::now() < until, "the guest never played");
        run_script(&mut host, [ScriptStep::Frame]);
        if walked.len() == 20 {
            run_script(&mut guest, [key(KeyCode::W, true)]);
        }
        run_script(&mut guest, [ScriptStep::Frame]);
        walked.extend(feet(&guest));
        std::thread::sleep(Duration::from_millis(8));
    }
    // T08-193: what these keys do for who plays...
    for pressed in hand_keys() {
        run_script(&mut guest, [pressed, ScriptStep::Frame]);
        assert!(guest.coop.as_ref().unwrap().holds_a_press());
        for _ in 0..12 {
            run_script(&mut host, [ScriptStep::Frame]);
            run_script(&mut guest, [ScriptStep::Frame]);
            walked.extend(feet(&guest));
            std::thread::sleep(Duration::from_millis(8));
        }
        assert!(!guest.coop.as_ref().unwrap().holds_a_press());
    }
    let (from, to) = (walked[0], *walked.last().unwrap());
    assert!(from.distance(to) > 2.0, "{from} to {to}");
    drop(guest);
    drop(host);

    let file = std::fs::read_dir(dir.path()).unwrap().next().unwrap();
    let file = file.unwrap().path();
    let mut b = app();
    b.run_menu_commands(vec![MenuCommand::OpenDemos]);
    b.play_demo(&file.to_string_lossy());
    assert!(b.slots.is_none(), "the list is gone");
    assert!(b.failure.is_none() && b.coop_lookup.is_none());
    run_script(&mut b, [key(KeyCode::S, true)]);
    let mut seen = Vec::new();
    let mut said = String::new();
    let until = Instant::now() + Duration::from_secs(30);
    while b.coop.is_some() {
        assert!(Instant::now() < until, "it never ended");
        run_script(&mut b, [ScriptStep::Frame]);
        seen.extend(feet(&b));
        if let Some((text, _)) = b.coop_banner() {
            said = text;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let nearest = |p: ss2_core::math::Vec3| {
        let far = seen.iter().map(|q| p.distance(*q));
        far.fold(f32::MAX, f32::min)
    };
    assert!(walked.iter().all(|p| nearest(*p) < 0.2), "the same way");
    assert!(seen.last().unwrap().distance(to) < 0.2);
    assert_eq!(said, "The recording is over");
    // T08-025c: back to the list it was chosen from.
    assert!(b.state.scene == Scene::Menu && b.failure.is_none());
    let mode = b.slots.as_ref().map(ss2_ui::slot_screen::SlotScreen::mode);
    assert_eq!(mode, Some(ss2_ui::slot_screen::SlotMode::Demos));

    // T08-025e: again, with a menu over it for a while, and then four times as fast.
    b.play_demo(&file.to_string_lossy());
    until_playing(&mut b);
    while feet(&b).is_none() {
        assert!(Instant::now() < until, "it never began");
        run_script(&mut b, [ScriptStep::Frame]);
    }
    // ... they do not do for who watches.
    for pressed in hand_keys() {
        run_script(&mut b, [pressed, ScriptStep::Frame]);
        assert!(!b.coop.as_ref().unwrap().holds_a_press());
    }
    let line = |a: &App| a.coop.as_ref().and_then(|c| c.watch_line());
    assert!(line(&b).unwrap().contains("Jump: play faster"));
    b.state.scene = Scene::Menu;
    b.menu.open_pause();
    let stood = (feet(&b), line(&b));
    for _ in 0..200 {
        run_script(&mut b, [ScriptStep::Frame]);
    }
    assert_eq!(stood, (feet(&b), line(&b)), "it stands behind the menu");
    b.state.scene = Scene::Playing;
    for down in [true, false, true, false] {
        run_script(&mut b, [key(KeyCode::Space, down)]);
        run_script(&mut b, [ScriptStep::Frame]);
    }
    assert!(
        line(&b)
            .unwrap()
            .starts_with("Recording, 4 times as fast: 0:0")
    );
    let mut fast = Vec::new();
    while fast
        .last()
        .is_none_or(|p: &ss2_core::math::Vec3| p.distance(to) > 0.2)
    {
        assert!(b.coop.is_some(), "it ended elsewhere: {:?}", fast.last());
        run_script(&mut b, [ScriptStep::Frame]);
        fast.extend(feet(&b));
    }
    // 150 frames or so were recorded, and it was played in a third of them at most.
    assert!(fast.len() < 60, "{} frames", fast.len());
    b.coop_leave = Some(super::LEFT_COOP.to_owned());
    run_script(&mut b, [ScriptStep::Frame]);
    // One that is none: the list says why.
    std::fs::write(&file, "nothing").unwrap();
    b.play_demo(&file.to_string_lossy());
    let list = b.slots.as_ref().unwrap();
    assert!(list.view().message.unwrap().starts_with("Cannot play: "));
    assert!(b.coop.is_none());
}
