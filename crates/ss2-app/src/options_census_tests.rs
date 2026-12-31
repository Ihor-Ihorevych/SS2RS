//! T10-168: every row of the options screens, from the row on the screen to what the game holds, to the files and back. The test walks the
//! model of the screens as the app builds it, so a row that is added and reaches nothing fails here.

use std::path::Path;

use ss2_render_api::quality::QualitySettings;
use ss2_ui::settings_model::{RowKind, SettingsScreen};

use super::*;

/// The rows that have no value of their own or are not set by a plain text: a preset selector follows the rows it stands for, and the connection
/// type follows its two limits (both are tested where they are made).
const FOLLOWERS: [&str; 1] = ["quality_preset"];

/// What the app keeps of the options, to compare before and after a row moved.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    game: GameSettings,
    keys: KeyMap,
    touch: ss2_platform::touch_controls::TouchSettings,
    prefs: crate::coop_lan::CoopPrefs,
    net_graph: bool,
}

fn held(a: &App) -> Held {
    Held {
        game: a.game.clone(),
        keys: a.controls.keys().clone(),
        touch: a.touch_prefs.settings,
        prefs: a.coop_ux.prefs.clone(),
        net_graph: a.dev.net_graph_on(),
    }
}

/// An app with its files in `dir`, the touch controls on and the options screen built the way a host of a co-op game sees it.
fn app_with_options(dir: &Path) -> App {
    let path = dir.join("settings.toml");
    let mut a = App::new(
        Settings::load_from(&path),
        Some(path),
        None,
        None,
        Levels::new(None),
    );
    a.touch_prefs.enabled = true;
    a.open_options();
    a
}

/// A value of the row that is not the one it shows, `None` for a row that takes nothing from a plain text.
fn other_value(screen: &SettingsScreen, id: &str) -> Option<String> {
    let row = screen.row(id)?;
    let now = screen.applied(id)?;
    match &row.kind {
        RowKind::Choice(words) => words.iter().find(|w| w.as_str() != now).cloned(),
        RowKind::Range { min, max, .. } => {
            let at: f32 = now.parse().ok()?;
            let to = if (at - max).abs() > f32::EPSILON {
                *max
            } else {
                *min
            };
            Some(to.to_string())
        }
        RowKind::Count { min, max, .. } => {
            let at: u32 = now.parse().ok()?;
            Some(if at == *max { *min } else { *max }.to_string())
        }
        RowKind::Toggle => Some(if now == "on" { "off" } else { "on" }.to_owned()),
        RowKind::Key => {
            let pad = id.starts_with(ss2_ui::options_panel::PAD_ROW_PREFIX);
            let (first, second) = if pad {
                ("Left Bumper", "Right Bumper")
            } else {
                ("F10", "F11")
            };
            Some(if now == first { second } else { first }.to_owned())
        }
        RowKind::Text { .. } => Some(if now == "Zed" { "Yan" } else { "Zed" }.to_owned()),
    }
}

fn ids_of(screen: &SettingsScreen) -> Vec<String> {
    (0..screen.tab_names().len())
        .flat_map(|t| screen.rows_in(t).iter().map(|r| r.id.clone()))
        .collect()
}

/// Where the game reads each row (T10-168), so that a row with no reader is found when it is added: a new id of the screen that is not named here fails
/// `every_row_has_a_reader`. What each line says was followed in the code, not guessed; `*` stands for the rest of a name.
fn reader_of(id: &str) -> Option<&'static str> {
    Some(match id {
        "window_mode" | "resolution" => {
            "PlatformWindow::set_display in apply_game_settings, the window at start"
        }
        "msaa" => "the next level load (Renderer::set_msaa; the hint says so)",
        "crumbs" => "the next level load (Levels::set_crumbs_level; the hint says so)",
        "debris" => "Debris::set_limit every frame of a level",
        "texture_detail" | "anisotropy" => "Renderer::set_world_sampling in apply_game_settings",
        "shadows" => "the shadow passes of the frame (App::quality)",
        "lod_bias" | "view_distance" => {
            "Renderer::set_lod_bias and set_view_distance in apply_game_settings"
        }
        "particle_density" => "ParticleView::set_density each frame",
        "bloom" => "the blooms of the frame (App::quality)",
        "render_scale" | "dynamic_resolution" => {
            "App::rebuild_dynamic_resolution and the render scale of the frame"
        }
        "vsync" => "AppState::apply, Effects::set_vsync",
        "max_fps" => "frame_limit::in_force every frame",
        "fov" => "options::with_fov for every camera of the frame",
        "gamma" | "brightness" | "contrast" => "display_ramp::ramp, Renderer::set_gamma_ramp",
        "aspect" | "ui_scale" => "set_ui_scale and HudView::set_user_scale",
        "master_volume" | "music_volume" | "sfx_volume" => {
            "AudioSettings::apply on the mixer buses"
        }
        "voice_volume" | "ui_volume" => "AppAudio::set_extra_volumes",
        "movie_volume" => "movie_screen::movie_gain",
        "menu_music" => "AppAudio::menu_music",
        "voice_level" => "AppAudio::set_voice_attenuation",
        "sound_count" => "AppAudio::set_max_sounds",
        "output_device" => "AppAudio::set_output_device",
        "difficulty" => "PlaySession::set_difficulty (the host's, not a guest's)",
        "netricsa_voice" | "netricsa_subtitles" | "sam_voice" | "sam_subtitles" | "npc_voice"
        | "npc_subtitles" => "SpeechSettings in the speech sounds, the HUD and the movies",
        "puppet_radar" | "puppet_radar_offset" => "the HUD's radar each frame",
        "combo_weapons" => "settings_in_force, WeaponInput::set_combo_weapons",
        "sprinting" => "GameRules::set_sprint_enabled",
        "auto_aim" => "PlayControls::set_auto_aiming",
        "auto_weapon_change" => "PlayerWeapons::set_auto_change each frame",
        "view_bobbing" | "auto_jump" => {
            "PlaySession::set_view_bobbing and set_auto_jump each frame"
        }
        "flip_fire_buttons" => "PlayControls::set_flip_fire each frame",
        "prefers_third_person" => {
            "PlaySession::set_third_person when a level starts and after a death"
        }
        "vertical_weapons_list" => "hud_view::weapon_list each frame",
        "crosshair_picture" | "crosshair_color" | "crosshair_size" => "App::crosshair",
        "rocket_jumping"
        | "infinite_ammo"
        | "use_lives"
        | "max_lives"
        | "enemy_multiplier"
        | "extra_enemy_strength" => "App::set_session_rules (the host's)",
        "language" => "App::load_language",
        "mouse_sensitivity" | "invert_mouse" => "options::scaled_look",
        "mouse_smoothing" => "PlayControls::set_mouse_smoothing",
        "controller_dead_zone" => "ss2_platform::gamepad::shared_stick_dead_zone",
        "touch_scale" | "touch_opacity" | "touch_left_handed" | "touch_look_speed" => {
            "TouchControls::set_settings"
        }
        "touch_haptics" => "App::feed_touch_outputs (the tick under a pressed button)",
        "text_scale"
        | "colorblind"
        | "subtitle_size"
        | "subtitle_background"
        | "reduce_flashing"
        | "reduce_motion"
        | "high_contrast"
        | "crouch"
        | "sprint"
        | "scope" => "AccessibilitySettings in the HUD, the menus, the picture and the controls",
        "player_name" | "host_port" | "max_players" | "net_graph" | "scoreboard_ping"
        | "open_router_port" | "record_games" => "App::net_options_applied",
        "look_for_updates" => "App::look_for_updates at the next start",
        id if id.starts_with("key_") => "KeyMap in PlayControls (the file bindings.toml)",
        _ => return None,
    })
}

#[test]
fn every_row_of_every_page_reaches_what_it_names_and_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with_options(dir.path());
    let ids = ids_of(a.menu.options_screen().expect("the screen is built"));
    assert!(ids.len() > 120, "{} rows", ids.len());
    {
        let screen = a.menu.options_screen().unwrap();
        for (t, name) in screen.tab_names().iter().enumerate() {
            let line: Vec<&str> = screen.rows_in(t).iter().map(|r| r.id.as_str()).collect();
            eprintln!("TAB {name}: {}", line.join(" "));
        }
    }
    let start = held(&a);
    let mut silent: Vec<String> = Vec::new();
    for id in &ids {
        if FOLLOWERS.contains(&id.as_str()) {
            continue;
        }
        let screen = a.menu.options_screen().unwrap();
        let Some(value) = other_value(screen, id) else {
            continue;
        };
        let before = held(&a);
        a.menu.load_option(id, &value);
        let shown = a
            .menu
            .options_screen()
            .unwrap()
            .applied(id)
            .map(str::to_owned);
        assert_ne!(shown.as_deref(), Some("???"), "{id}");
        a.options_applied();
        if held(&a) == before {
            silent.push(format!("{id} -> {value}"));
        }
        // and back to what it was: Defaults of a single row
        let default = a
            .menu
            .options_screen()
            .unwrap()
            .default_of(id)
            .unwrap()
            .to_owned();
        a.menu.load_option(id, &default);
        a.options_applied();
    }
    assert!(
        silent.is_empty(),
        "rows that change nothing the app holds: {silent:#?}"
    );
    // Row by row put back to its default, the app holds what it started with (what nobody chose stays unchosen only until a row is set).
    let mut now = held(&a);
    let mut then = start.clone();
    for h in [&mut now, &mut then] {
        h.game.video.anti_aliasing = None;
        h.game.crosshair = ss2_game::settings::CrosshairSettings::default();
        h.game.quality = QualitySettings::default();
        h.game.network = ss2_game::settings::NetworkSettings::default();
        // the original's "not set" (-1) reads 1 on its row, and a row put to 1 is 1
        h.game.rules.enemy_multiplier = h.game.rules.enemy_multiplier.max(1);
    }
    assert_eq!(now.game, then.game);
    assert_eq!(now.keys, then.keys);
    assert_eq!(now.touch, then.touch);
    assert_eq!(now.prefs.host_port(), then.prefs.host_port());
    assert_eq!(now.prefs.host_max_players(), then.prefs.host_max_players());
}

/// Every row set to a value of its own, kept, and read by an app that starts again from the same files.
#[test]
fn everything_chosen_is_there_again_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with_options(dir.path());
    let ids = ids_of(a.menu.options_screen().unwrap());
    for id in &ids {
        if FOLLOWERS.contains(&id.as_str()) {
            continue;
        }
        if let Some(value) = other_value(a.menu.options_screen().unwrap(), id) {
            a.menu.load_option(id, &value);
        }
    }
    a.options_applied();
    let mut b = app_with_options(dir.path());
    b.options_applied();
    let (x, y) = (held(&a), held(&b));
    assert_eq!(x.game, y.game, "options.toml and settings.toml");
    assert_eq!(x.keys, y.keys, "bindings.toml");
    assert_eq!(x.touch, y.touch, "touch.toml");
    assert_eq!(x.prefs, y.prefs, "coop.toml");
}

#[test]
fn every_row_has_a_reader_and_no_row_nothing_reads_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    let a = app_with_options(dir.path());
    let screen = a.menu.options_screen().unwrap();
    let mut unread = Vec::new();
    for id in ids_of(screen) {
        if id != "quality_preset" && reader_of(&id).is_none() && !id.starts_with("key_pad_") {
            unread.push(id);
        }
    }
    assert!(
        unread.is_empty(),
        "rows nothing is known to read: {unread:?}"
    );
    for id in ss2_game::settings::UNUSED_ROWS {
        assert!(
            screen.row(id).is_none(),
            "{id} does nothing and is not offered"
        );
    }
}

/// An app in the test room with the options screen open, as when the player paused.
fn paused_in_the_test_room(dir: &Path) -> App {
    let mut a = app_with_options(dir);
    a.start_level = Some(crate::play::TEST_ROOM_ID.to_string());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !a.is_playing() {
        assert!(std::time::Instant::now() < until, "the level never loaded");
        ss2_platform_api::run_script(&mut a, [ss2_platform_api::ScriptStep::Frame]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    a.open_options();
    a
}

fn toggles_of(a: &App) -> ss2_game::rules::GameRuleToggles {
    match &a.phase {
        Some(Phase::Playing(p)) => *p.session.game_mode().rules().toggles(),
        _ => panic!("not playing"),
    }
}

/// The rows that act in a running level reach it at once for the host, and a guest's own never override the host's game.
#[test]
fn the_rules_of_the_game_page_reach_a_running_level_of_a_host_and_not_of_a_guest() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = paused_in_the_test_room(dir.path());
    assert!(toggles_of(&a).sprint_enabled && !toggles_of(&a).infinite_ammo);
    for (id, value) in [
        ("sprinting", "off"),
        ("infinite_ammo", "on"),
        ("rocket_jumping", "on"),
    ] {
        a.menu.load_option(id, value);
    }
    a.options_applied();
    let t = toggles_of(&a);
    assert!(
        !t.sprint_enabled && t.infinite_ammo && t.rocket_jumping_enabled,
        "{t:?}"
    );
    // a guest plays the host's rules: his rows are kept for his own games and change nothing of this one
    a.coop = Some(a_guest());
    for (id, value) in [("infinite_ammo", "off"), ("use_lives", "off")] {
        a.menu.load_option(id, value);
    }
    let before = toggles_of(&a);
    a.options_applied();
    assert_eq!(toggles_of(&a), before);
    assert!(!a.game.rules.infinite_ammo, "it is kept for his own game");
}

pub(super) fn a_guest() -> crate::coop_app::CoopApp {
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    crate::coop_app::CoopApp::start(&args, "").unwrap()
}
