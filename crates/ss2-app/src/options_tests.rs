use super::*;
use ss2_game::settings::{GameSettings, applied_settings_over};
use ss2_platform_api::VideoMode;
use ss2_render_api::quality::{QualitySettings, QualityTier};
use ss2_ui::l10n::StringTable;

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
    assert_eq!(
        resolutions(std::slice::from_ref(&m), None),
        [(1920, 1080), (1280, 720)]
    );
    assert_eq!(resolutions(&[], None), FALLBACK_RESOLUTIONS);
    assert_eq!(
        resolutions(&[monitor(&[(640, 480)], true)], None),
        FALLBACK_RESOLUTIONS
    );
}

/// T10-193: the list is the one of the monitor the window is on, not always the primary one's.
#[test]
fn the_list_is_that_of_the_monitor_the_window_is_on() {
    let main = monitor(&[(1920, 1080), (1280, 720)], true);
    let side = monitor(&[(2560, 1440), (1024, 768)], false);
    let both = [main, side];
    assert_eq!(resolutions(&both, None), [(1920, 1080), (1280, 720)]);
    assert_eq!(resolutions(&both, Some(1)), [(2560, 1440), (1024, 768)]);
    assert_eq!(resolutions(&both, Some(0)), [(1920, 1080), (1280, 720)]);
    // a place that is no monitor falls back to the primary one
    assert_eq!(resolutions(&both, Some(7)), [(1920, 1080), (1280, 720)]);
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
        false,
        &StringTable::new(),
        &crate::options::NetShown {
            languages: &[],
            prefs: &crate::coop_lan::CoopPrefs::default(),
            net_graph: false,
            hosting: false,
        },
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
            "Network",
            "Controller"
        ]
    );
    assert!(panel.on_hub(), "the options open on the hub of pages");
    for shown in ["aspect", "ui_scale"] {
        assert!(screen.row(shown).is_some(), "{shown}");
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
            false,
            &StringTable::new(),
            &crate::options::NetShown {
                languages: &[],
                prefs: &crate::coop_lan::CoopPrefs::default(),
                net_graph: false,
                hosting: false,
            },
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
    assert_eq!(touch.len(), 5, "{with:?}");
    // The tick under a button came last, so that the rows before it kept their places (T03-073).
    assert_eq!(touch.last().map(|id| id.as_str()), Some("touch_haptics"));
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

#[test]
fn the_video_page_has_an_auto_detect_button_that_chooses_the_detected_tier() {
    use ss2_ui::menu::UiInput;
    let build = |can_test| {
        panel(
            &GameSettings::default(),
            &[(1920, 1080)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            None,
            can_test,
            &StringTable::new(),
            &crate::options::NetShown {
                languages: &[],
                prefs: &crate::coop_lan::CoopPrefs::default(),
                net_graph: false,
                hosting: false,
            },
        )
        .unwrap()
    };
    let press = |p: &mut OptionsPanel, n: ss2_core::input::NavInput| p.handle(UiInput::Nav(n));
    use ss2_core::input::NavInput::{Activate, Down, Left, Up};
    // Game, then Video: the second link
    let mut p = build(true);
    press(&mut p, Down);
    press(&mut p, Activate);
    let labels: Vec<_> = p.view().buttons.into_iter().map(|b| b.label).collect();
    assert!(
        labels.iter().any(|l| l == "AUTO DETECT QUALITY"),
        "{labels:?}"
    );
    // up goes to the last button, left back to the first, then right to the second of the four (Auto detect)
    press(&mut p, Up);
    for _ in 0..6 {
        press(&mut p, Left);
    }
    press(&mut p, ss2_core::input::NavInput::Right);
    let out = press(&mut p, Activate);
    // the press asks the host to test; its answer chooses the preset
    assert!(out.auto_detect && !out.applied);
    assert!(p.apply_auto_detect("low").applied);
    assert_eq!(p.screen().applied("quality_preset"), Some("low"));
    // (the decals row is not offered: a preset leaves its value be)
    let mut low = ss2_render_api::quality::QualitySettings::preset(QualityTier::Low);
    low.max_decals = GameSettings::default().quality.max_decals;
    assert_eq!(
        ss2_game::settings::applied_settings(p.screen())
            .unwrap()
            .quality,
        low
    );
    // without a renderer's report there is no button
    let mut p = build(false);
    press(&mut p, Down);
    press(&mut p, Activate);
    let labels: Vec<_> = p.view().buttons.into_iter().map(|b| b.label).collect();
    assert!(!labels.iter().any(|l| l.contains("AUTO")), "{labels:?}");
}

#[test]
fn the_captions_come_from_the_installs_text_tables_where_it_has_them() {
    let build = |strings: &StringTable| {
        panel(
            &GameSettings::default(),
            &[(1920, 1080)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            None,
            false,
            strings,
            &crate::options::NetShown {
                languages: &[],
                prefs: &crate::coop_lan::CoopPrefs::default(),
                net_graph: false,
                hosting: false,
            },
        )
        .unwrap()
    };
    let caption = |p: &OptionsPanel, id: &str| {
        (0..p.screen().tab_names().len())
            .flat_map(|t| p.screen().rows_in(t).iter())
            .find(|r| r.id == id)
            .map(|r| r.label.clone())
            .unwrap()
    };
    // no table: the captions as written
    let plain = build(&StringTable::new());
    assert_eq!(caption(&plain, "quality_preset"), "Quality");
    assert_eq!(caption(&plain, "fov"), "Field of view");
    // a table with the original's keys: those captions change, the rows without a key and the pages without one do not
    let mut german = StringTable::new();
    german.add_table(
        "2\nVideoOptions.opslQuality.Name=Qualitaet\nGameOptions.opslSamVoice.Name=Sam-Stimme\nVideoOptions.lblCaption.Name=VIDEOOPTIONEN\n",
    );
    let p = build(&german);
    assert_eq!(caption(&p, "quality_preset"), "Qualitaet");
    assert_eq!(caption(&p, "sam_voice"), "Sam-Stimme");
    assert_eq!(caption(&p, "fov"), "Field of view");
    assert_eq!(caption(&p, "sam_subtitles"), "Sam subtitles");
    let titles: Vec<_> = p
        .hub()
        .unwrap()
        .pages
        .iter()
        .map(|page| page.title.clone())
        .collect();
    assert!(titles.contains(&"VIDEOOPTIONEN".to_owned()), "{titles:?}");
    assert!(titles.contains(&"AUDIO OPTIONS".to_owned()));
}

#[test]
fn the_rules_of_a_co_op_game_show_on_the_game_page_only_for_a_host() {
    use ss2_game::settings::COOP_ONLY_ROWS;
    let build = |hosting| {
        let prefs = crate::coop_lan::CoopPrefs::default();
        panel(
            &GameSettings::default(),
            &[(1920, 1080)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            None,
            false,
            &StringTable::new(),
            &crate::options::NetShown {
                languages: &[],
                prefs: &prefs,
                net_graph: false,
                hosting,
            },
        )
        .unwrap()
    };
    let has = |p: &OptionsPanel, id: &str| {
        (0..p.screen().tab_names().len()).any(|t| p.screen().rows_in(t).iter().any(|r| r.id == id))
    };
    let (alone, host) = (build(false), build(true));
    for id in COOP_ONLY_ROWS {
        assert!(!has(&alone, id), "{id} shows without a host");
        assert!(has(&host, id), "{id} is missing for a host");
    }
    assert!(has(&alone, "max_lives") && has(&alone, "rocket_jumping"));
    // The Network page has the co-op preferences either way.
    for id in [
        "player_name",
        "host_port",
        "max_players",
        "net_graph",
        "scoreboard_ping",
    ] {
        assert!(has(&alone, id), "{id}");
    }
}

#[test]
fn the_cutscene_white_flash_is_softened_and_a_fade_to_black_is_not() {
    use crate::cutscene_view::{CutsceneFrame, fade_overlay};
    let frame = |fade| CutsceneFrame {
        camera: ss2_render_api::Camera {
            position: ss2_core::math::Vec3::ZERO,
            rotation: ss2_core::math::Quat::IDENTITY,
            projection: ss2_render_api::Projection::Perspective {
                fov_y: 1.0,
                near: 0.1,
            },
        },
        picture: crate::cutscene_view::PxRect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        },
        bars: Vec::new(),
        fade: fade_overlay(fade),
        entity: ss2_sim::EntityId::default(),
    };
    assert_eq!(
        frame(2.0).soften_flash(0.25).fade,
        Some([1.0, 1.0, 1.0, 0.25])
    );
    assert_eq!(
        frame(0.0).soften_flash(0.25).fade,
        Some([0.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(frame(2.0).soften_flash(1.0), frame(2.0));
}

/// T10-168: a window size kept from a bigger screen is brought down to this one, and one that fits is left as it was.
#[test]
fn a_saved_window_size_is_no_larger_than_the_monitor() {
    let small = MonitorInfo {
        size: (1366, 768),
        ..monitor(&[(1366, 768), (1280, 720)], true)
    };
    let other = MonitorInfo {
        size: (3840, 2160),
        ..monitor(&[(3840, 2160)], false)
    };
    let both = [other, small];
    assert_eq!(
        fit_saved_size((2560, 1440), &both),
        (1366, 768),
        "the primary decides"
    );
    assert_eq!(fit_saved_size((3840, 1080), &both), (1366, 768));
    assert_eq!(
        fit_saved_size((1280, 720), &both),
        (1280, 720),
        "what fits stays"
    );
    assert_eq!(fit_saved_size((1366, 768), &both), (1366, 768));
    assert_eq!(
        fit_saved_size((2560, 1440), &[]),
        (2560, 1440),
        "no monitor, no change"
    );
    let unknown = MonitorInfo {
        size: (0, 0),
        ..monitor(&[], true)
    };
    assert_eq!(fit_saved_size((2560, 1440), &[unknown]), (2560, 1440));
}

/// T03-112: a phone's screen is always filled whole. Its video page has no rows of a window, says nothing about Apply, and
/// what the settings hold of the window stays as it was.
#[test]
fn a_phone_is_offered_no_window_to_choose() {
    use ss2_core::input::NavInput;
    use ss2_ui::UiInput;
    let mut game = GameSettings::default();
    game.video.resolution = (1600, 900);
    let line = |phone: bool| {
        let hidden = hidden_rows(phone, false);
        let net = crate::net_options::rows();
        let screen = build_screen_with_all_rows(
            &game,
            &[(1600, 900)],
            CONFIRM_SECS,
            &hidden,
            Vec::new(),
            Vec::new(),
            net,
        )
        .unwrap();
        for id in WINDOW_ROWS {
            assert_eq!(screen.row(id).is_none(), phone, "{id}");
        }
        assert_eq!(applied_settings_over(&screen, &game).unwrap(), game);
        let mut panel = OptionsPanel::new(screen);
        // From the tabs down to the first row, and on to one without a line of its own.
        while panel.screen().focused() != "vsync" {
            panel.handle(UiInput::Nav(NavInput::Down));
        }
        panel.view().hint.to_owned()
    };
    assert!(line(false).contains("wait for Apply"));
    assert_eq!(
        line(true),
        "Left and right change a value; it takes effect at once."
    );
}

/// T10-053: a row of the options that only this game has, its hint and its words are said in German; T10-194: and in Russian. The
/// words that read the same in a language and in English are named here.
#[test]
fn every_row_the_original_has_no_box_for_is_said_in_german_and_in_russian() {
    const SAME_GERMAN: [&str; 12] = [
        "Normal",
        "Optimal",
        "CONTROLLER",
        "Ultra",
        "Gamma",
        "Bloom",
        "FXAA",
        "Magenta",
        "Cyan",
        "Serious",
        "Tourist",
        "Uzi / Minigun",
    ];
    // The two weapon rows that are made of names of weapons (a name stays in Latin letters, as the weapons' own screens write it).
    const SAME_RUSSIAN: [&str; 3] = ["FXAA", "Colt / Zap gun", "Uzi / Minigun"];
    for (folder, same) in [("deu", &SAME_GERMAN[..]), ("rus", &SAME_RUSSIAN[..])] {
        every_row_the_original_has_no_box_for_is_said(folder, same);
    }
}

fn every_row_the_original_has_no_box_for_is_said(folder: &str, same: &[&str]) {
    use ss2_game::settings::labels;
    let own = ss2_ui::l10n::own_table(folder);
    let build = |strings: &StringTable| {
        panel(
            &GameSettings::default(),
            &[(1920, 1080), (1280, 720)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            Some(ss2_platform::touch_controls::TouchSettings::default()),
            true,
            strings,
            &crate::options::NetShown {
                languages: &[folder.to_owned()],
                prefs: &crate::coop_lan::CoopPrefs::default(),
                net_graph: false,
                hosting: true,
            },
        )
        .unwrap()
    };
    let (english, said) = (build(&StringTable::new()), build(&own));
    let mut missing = Vec::new();
    for tab in 0..english.screen().tab_names().len() {
        for row in english.screen().rows_in(tab) {
            let other = said.screen().row(&row.id).unwrap();
            // T10-195: a row of the original's own boxes reads in the language too (its key is the original's).
            if other.label == row.label && !same.contains(&row.label.as_str()) {
                missing.push(format!("ROW {} | {}", row.id, row.label));
            }
            let hint = ss2_ui::say_menu(&own, "Panel", row.hint);
            if !row.hint.is_empty() && hint == row.hint {
                missing.push(format!("HINT {} | {}", row.id, row.hint));
            }
            // A sign the menu's font lacks is drawn as a question mark (T10-215).
            let value = english.screen().display_value(&row.id).unwrap();
            assert!(value.is_ascii(), "{}: {value}", row.id);
            for (word, shown) in english.screen().words_of(&row.id) {
                let Some(key) = labels::word_key(&row.id, &word, &shown) else {
                    continue;
                };
                if own.translate(&format!("{key}={shown}")) == shown
                    && !same.contains(&shown.as_str())
                {
                    missing.push(format!("WORD {key} | {shown}"));
                }
            }
        }
    }
    // The pages of the hub and the buttons under the rows.
    let (hub, said_hub) = (english.hub().unwrap(), said.hub().unwrap());
    for (before, after) in hub.pages.iter().zip(&said_hub.pages) {
        if before.title == after.title && !same.contains(&before.title.as_str()) {
            missing.push(format!("PAGE {}", before.title));
        }
    }
    for (before, after) in [
        (&hub.buttons.auto_detect, &said_hub.buttons.auto_detect),
        (&hub.buttons.defaults, &said_hub.buttons.defaults),
        (&hub.buttons.apply, &said_hub.buttons.apply),
        (&hub.buttons.back, &said_hub.buttons.back),
    ] {
        if before == after {
            missing.push(format!("BUTTON {before}"));
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "{folder}:\n{}", missing.join("\n"));
}

/// T10-195: the language row shows each language in its own words ("Deutsch", "Русский", "English"), the stored value stays the folder's name.
#[test]
fn the_language_row_names_each_language_in_its_own_words() {
    use ss2_game::settings::labels;
    let shown = |locale: &str, language: &str| {
        let game = GameSettings {
            language: language.to_owned(),
            ..GameSettings::default()
        };
        let p = panel(
            &game,
            &[(1920, 1080)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            None,
            true,
            &ss2_ui::l10n::own_table(locale),
            &crate::options::NetShown {
                languages: &["deu".to_owned(), "rus".to_owned(), "xyz".to_owned()],
                prefs: &crate::coop_lan::CoopPrefs::default(),
                net_graph: false,
                hosting: false,
            },
        )
        .unwrap();
        let screen = p.screen();
        (
            screen.display_value(LANGUAGE_ROW).unwrap(),
            screen.pending(LANGUAGE_ROW).unwrap().to_owned(),
        )
    };
    for locale in ["deu", "rus", "enu"] {
        assert_eq!(
            shown(locale, "deu"),
            ("Deutsch".to_owned(), "deu".to_owned())
        );
        assert_eq!(
            shown(locale, "rus"),
            ("Русский".to_owned(), "rus".to_owned())
        );
        let (name, stored) = shown(locale, "xyz");
        assert_eq!(stored, "xyz");
        assert!(
            name.eq_ignore_ascii_case("xyz"),
            "an unknown folder keeps its name: {name}"
        );
    }
    assert_eq!(labels::language_name("DEU"), Some("Deutsch"));
    assert_eq!(labels::language_name("english"), Some("English"));
    assert_eq!(labels::language_name("FRA"), Some("Français"));
    assert_eq!(labels::language_name("esn"), Some("Español"));
    assert_eq!(labels::language_name("plk"), Some("Polski"));
    assert_eq!(labels::language_name("xyz"), None);
}

/// T10-195: the output device row's first word is said in the language; the names of the system's devices stay as the system gives them.
#[test]
fn the_output_device_row_says_its_first_word_in_the_language() {
    for (folder, word) in [("deu", "Systemstandard"), ("rus", "Системное")] {
        let p = panel(
            &GameSettings::default(),
            &[(1920, 1080)],
            &KeyMap::standard(),
            &KeyMap::standard(),
            None,
            true,
            &ss2_ui::l10n::own_table(folder),
            &crate::options::NetShown {
                languages: &[],
                prefs: &crate::coop_lan::CoopPrefs::default(),
                net_graph: false,
                hosting: false,
            },
        )
        .unwrap();
        let shown = p
            .screen()
            .display_value(ss2_game::settings::OUTPUT_DEVICE_ROW)
            .unwrap();
        assert_eq!(shown, word);
        assert_eq!(
            p.screen().pending(ss2_game::settings::OUTPUT_DEVICE_ROW),
            Some(ss2_game::settings::SYSTEM_DEFAULT_DEVICE)
        );
    }
}

/// T03-129: "no limit" in a phone's older options file was nobody's choice.
#[test]
fn a_phone_starts_at_60_frames_a_second_and_keeps_what_its_player_chose() {
    assert_eq!(phone_limit("", 0), 60);
    let old = GameSettings::default().options_text();
    assert_eq!(phone_limit(&old, 0), 60, "written down with another option");
    assert_eq!(phone_limit(&old, 120), 120);
    let own = format!("{PHONE_LIMIT_KNOWN}\n{old}");
    assert_eq!(phone_limit(&own, 0), 0, "chosen since");
    assert_eq!(phone_limit(&own, 30), 30);
    // The line does not hurt the file.
    let mut game = GameSettings::default();
    game.video.max_fps = 90;
    let text = format!("{PHONE_LIMIT_KNOWN}\n{}", game.options_text());
    assert_eq!(GameSettings::default().with_options_text(&text), game);
}

/// T10-205: "Default settings" goes back to the preset the machine started with, on every row of it, and not to High.
#[test]
fn default_settings_are_those_the_machine_started_with() {
    use ss2_game::settings::QUALITY_PRESET_ROW;
    use ss2_render_api::quality::{QualitySettings, QualityTier};
    let mut p = panel(
        &GameSettings::default(),
        &[(1920, 1080)],
        &KeyMap::standard(),
        &KeyMap::standard(),
        None,
        false,
        &StringTable::new(),
        &crate::options::NetShown {
            languages: &[],
            prefs: &crate::coop_lan::CoopPrefs::default(),
            net_graph: false,
            hosting: false,
        },
    )
    .unwrap();
    assert_eq!(p.screen().default_of(QUALITY_PRESET_ROW), Some("high"));
    p.default_to_preset(QUALITY_PRESET_ROW, "no such preset");
    assert_eq!(p.screen().default_of(QUALITY_PRESET_ROW), Some("high"));
    for tier in [QualityTier::Medium, QualityTier::Low] {
        p.default_to_preset(QUALITY_PRESET_ROW, tier.name());
        let mut screen = p.screen().clone();
        assert_eq!(
            screen.pending(QUALITY_PRESET_ROW),
            Some("high"),
            "nothing changes yet"
        );
        let want = QualitySettings::preset(tier);
        let ids: Vec<String> = (0..screen.tab_names().len())
            .flat_map(|t| screen.rows_in(t).iter().map(|r| r.id.clone()))
            .collect();
        for id in &ids {
            screen.reset_row(id).unwrap();
        }
        assert_eq!(screen.pending(QUALITY_PRESET_ROW), Some(tier.name()));
        for option in QualitySettings::options() {
            if let Some(got) = screen.pending(option.name) {
                assert_eq!(
                    Some(got.to_owned()),
                    want.get(option.name),
                    "{}",
                    option.name
                );
            }
        }
    }
}

/// T10-208: a file that a power cut left as zeros is not the player's options, and is not written over.
#[test]
fn a_file_that_is_no_text_is_kept_under_another_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("options.toml");
    std::fs::write(&path, [0; 64]).unwrap();
    let loaded = load(&Settings::default(), Some(&path));
    save(&path, &loaded.game).unwrap();
    let kept = std::fs::read(ss2_core::replace::aside(&path)).unwrap();
    assert_eq!(kept, [0; 64]);
    assert!(crate::write_trouble::take_notice().is_some());
    let _ = load(&Settings::default(), Some(&path));
    assert_eq!(crate::write_trouble::take_notice(), None);
}
