use super::*;
use ss2_game::settings::{GameSettings, applied_settings_over};
use ss2_platform_api::VideoMode;
use ss2_render_api::quality::{QualitySettings, QualityTier};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ss2rs-options-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn monitor(modes: &[(u32, u32)], primary: bool) -> MonitorInfo {
    MonitorInfo {
        name: "Test".into(),
        size: (2560, 1440),
        position: (0, 0),
        scale_factor: 1.0,
        primary,
        modes: modes
            .iter()
            .map(|&(width, height)| VideoMode {
                width,
                height,
                refresh_millihertz: 60_000,
                bit_depth: 32,
            })
            .collect(),
    }
}

#[test]
fn the_options_file_sits_beside_the_settings_file() {
    assert_eq!(
        options_file(Path::new("C:/cfg/SS2RS/settings.toml")),
        Path::new("C:/cfg/SS2RS/options.toml")
    );
    assert_eq!(
        options_file(Path::new("settings.toml")),
        Path::new("options.toml")
    );
}

#[test]
fn what_is_saved_comes_back_after_a_restart() {
    let dir = scratch("save");
    let path = dir.join("options.toml");
    // the quality and the rest, as chosen on the screen
    let mut game = GameSettings {
        quality: QualitySettings::preset(QualityTier::Low),
        ..GameSettings::default()
    };
    game.quality.lod_bias = 1.25;
    game.video.fov = 95.0;
    game.video.resolution = (1600, 900);
    game.gameplay.mouse_sensitivity = 1.5;
    game.gameplay.invert_mouse = true;
    game.audio.voice = 0.4;
    game.accessibility.set("high_contrast", "on").unwrap();
    // the settings file keeps its own share
    let mut core = Settings::default();
    game.write_core(&mut core);
    save(&path, &game).unwrap();
    let back = load(&core, Some(&path));
    assert_eq!(back.game, game);
    assert!(back.quality_chosen);
    assert!(!path.with_extension("toml.tmp").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_an_options_file_the_settings_file_alone_counts_and_no_quality_is_chosen() {
    let dir = scratch("none");
    let core = Settings {
        vsync: false,
        fullscreen: true,
        ..Settings::default()
    };
    let loaded = load(&core, Some(&dir.join("options.toml")));
    assert_eq!(loaded.game, GameSettings::from_core(&core));
    assert!(!loaded.quality_chosen);
    assert_eq!(load(&core, None), loaded);
    // a file that is not text of ours is ignored the same way
    std::fs::create_dir_all(&dir).unwrap();
    let junk = dir.join("options.toml");
    std::fs::write(&junk, [0xff, 0xfe, 0x00, 0x01]).unwrap();
    assert_eq!(load(&core, Some(&junk)), loaded);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn saving_creates_the_folder_and_replaces_an_old_file() {
    let dir = scratch("replace");
    let path = dir.join("deeper").join("options.toml");
    save(&path, &GameSettings::default()).unwrap();
    let mut game = GameSettings::default();
    game.video.fov = 60.0;
    save(&path, &game).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("fov = \"60\""), "{text}");
    assert_eq!(text.matches("fov =").count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_screen_offers_the_monitors_resolutions_or_common_ones() {
    let m = monitor(&[(1920, 1080), (1280, 720), (640, 480), (1920, 1080)], true);
    assert_eq!(resolutions(&[m]), [(1920, 1080), (1280, 720)]);
    assert_eq!(resolutions(&[]), FALLBACK_RESOLUTIONS);
    assert_eq!(
        resolutions(&[monitor(&[(640, 480)], true)]),
        FALLBACK_RESOLUTIONS
    );
}

#[test]
fn the_panel_hides_what_the_app_cannot_use_and_reads_back_with_it_intact() {
    let mut game = GameSettings::default();
    game.video.ui.user_scale = 0.75;
    let panel = panel(
        &game,
        &[(1920, 1080), (1280, 720)],
        &KeyMap::standard(),
        &KeyMap::standard(),
        None,
    )
    .unwrap();
    let screen = panel.screen();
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
    assert!(panel.on_hub(), "the options open on the hub of pages");
    for hidden in HIDDEN_ROWS {
        assert!(screen.row(hidden).is_none(), "{hidden}");
    }
    assert_eq!(screen.row("difficulty").unwrap().label, "Difficulty");
    assert_eq!(applied_settings_over(screen, &game).unwrap(), game);
}

#[test]
fn the_mouse_settings_scale_and_flip_the_look() {
    let plain = GameplaySettings::default();
    let look = Vec2::new(4.0, -2.0);
    assert_eq!(scaled_look(look, &plain), look);
    let fast = GameplaySettings {
        mouse_sensitivity: 2.0,
        ..plain
    };
    assert_eq!(scaled_look(look, &fast), Vec2::new(8.0, -4.0));
    let inverted = GameplaySettings {
        invert_mouse: true,
        ..plain
    };
    assert_eq!(scaled_look(look, &inverted), Vec2::new(4.0, 2.0));
    let both = GameplaySettings {
        mouse_sensitivity: 0.5,
        invert_mouse: true,
        ..plain
    };
    assert_eq!(scaled_look(look, &both), Vec2::new(2.0, 1.0));
    assert_eq!(scaled_look(Vec2::ZERO, &both), Vec2::ZERO);
}

#[test]
fn the_field_of_view_setting_widens_and_narrows_the_view_and_the_default_changes_nothing() {
    let camera = |fov_y| Camera {
        projection: Projection::Perspective { fov_y, near: 0.1 },
        ..Camera::default()
    };
    let fov = |c: &Camera| match c.projection {
        Projection::Perspective { fov_y, .. } => fov_y,
        Projection::Orthographic { .. } => unreachable!(),
    };
    let aspect = 16.0 / 9.0;
    let game = main_view_fov_y(aspect);
    assert_eq!(
        fov(&with_fov(camera(game), aspect, MAIN_FOV_X_AT_4_3_DEG)),
        game
    );
    assert!(fov(&with_fov(camera(game), aspect, 110.0)) > game);
    assert!(fov(&with_fov(camera(game), aspect, 60.0)) < game);
    // a zoom (a smaller field of view) stays in proportion
    let zoomed = with_fov(camera(game * 0.5), aspect, 110.0);
    let unzoomed = with_fov(camera(game), aspect, 110.0);
    assert!((fov(&zoomed) * 2.0 - fov(&unzoomed)).abs() < 1e-6);
    // the chosen value is what the game's own function gives
    assert!((fov(&unzoomed) - main_view_fov_y_for(110.0, aspect)).abs() < 1e-6);
}

#[test]
fn the_touch_rows_are_on_the_controls_tab_only_while_the_touch_controls_are_on() {
    let rows_of = |touch| {
        let panel = panel(
            &GameSettings::default(),
            &[(1920, 1080)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            touch,
        )
        .unwrap();
        let screen = panel.screen();
        let controls = screen
            .tab_names()
            .iter()
            .position(|t| *t == "Controls")
            .unwrap();
        screen
            .rows_in(controls)
            .iter()
            .map(|r| r.id.clone())
            .collect::<Vec<_>>()
    };
    assert!(!rows_of(None).iter().any(|id| id.starts_with("touch_")));
    let with = rows_of(Some(ss2_platform::touch_controls::TouchSettings::default()));
    let touch: Vec<_> = with.iter().filter(|id| id.starts_with("touch_")).collect();
    assert_eq!(touch.len(), 4, "{with:?}");
    // After the mouse rows and before the keys.
    let first = with.iter().position(|id| id.starts_with("touch_")).unwrap();
    let mouse = with
        .iter()
        .position(|id| id == "mouse_sensitivity")
        .unwrap();
    let key = with
        .iter()
        .position(|id| id.starts_with(ss2_game::settings::KEY_ROW_PREFIX))
        .unwrap();
    assert!(mouse < first && first < key);
}
