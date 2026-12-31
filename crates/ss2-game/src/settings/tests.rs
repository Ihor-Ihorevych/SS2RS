use super::*;
use ss2_audio_api::NullAudio;
use ss2_ui::settings_model::{Nav, Step};

const SIZES: [(u32, u32); 4] = [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)];

fn screen_for(s: &GameSettings) -> SettingsScreen {
    build_screen(s, &SIZES, 15.0).unwrap()
}

fn default_screen() -> SettingsScreen {
    screen_for(&GameSettings::default())
}

fn all_ids(screen: &SettingsScreen) -> Vec<String> {
    (0..7)
        .flat_map(|t| screen.rows_in(t).iter().map(|r| r.id.clone()))
        .collect()
}

/// A settings value that changes everything away from the defaults.
fn everything_different() -> GameSettings {
    let mut s = GameSettings::default();
    s.video.window_mode = WindowMode::Exclusive;
    s.video.resolution = (2560, 1440);
    s.video.vsync = false;
    s.video.max_fps = 144;
    s.video.crumbs = Some(2);
    s.video.fov = 105.0;
    s.video.ui = ScaleSettings {
        aspect: AspectMode::Letterbox,
        user_scale: 0.75,
    };
    s.quality = QualitySettings::preset(QualityTier::Low);
    s.quality.lod_bias = 1.25;
    s.quality.max_decals = 123;
    s.audio = AudioSettings {
        master: 0.3,
        music: 0.0,
        sfx: 1.0,
        voice: 0.55,
        ui: 0.1,
        movie: 0.35,
        menu_music: false,
        voice_high: false,
        max_sounds: 15,
    };
    s.speech = SpeechSettings {
        netricsa_voice: false,
        netricsa_subtitles: false,
        sam_voice: true,
        sam_subtitles: false,
        npc_voice: false,
        npc_subtitles: true,
    };
    s.gameplay = GameplaySettings {
        difficulty: Difficulty::Serious,
        combo_weapons: true,
        sprinting: true,
        auto_aiming: false,
        auto_weapon_change: AutoChangeWeapon::Off,
        view_bobbing: false,
        auto_jump: false,
        flip_fire_buttons: false,
        prefers_third_person: true,
        vertical_weapons_list: true,
        puppet_radar: crate::radar::RadarPlace::RightBottom,
        puppet_radar_offset: 25,
        mouse_sensitivity: 2.5,
        invert_mouse: true,
        mouse_smoothing: false,
        controller_dead_zone: 0.8,
    };
    s.rules = RulesSettings {
        rocket_jumping: true,
        infinite_ammo: true,
        use_lives: false,
        max_lives: 7,
        enemy_multiplier: 3,
        extra_enemy_strength: 40,
        friendly_fire: true,
        enemy_multiplier_per_player: 150,
        enemy_strength_per_player: 80,
        enemy_max_multiplier: 100,
        respawn_in_place: false,
        weapons_stay: false,
        ammo_stays: false,
        health_armor_stay: false,
        disable_serious_bombs: true,
    };
    s.crosshair = CrosshairSettings {
        picture: Some(11),
        color: Some(4),
        size: Some(1.25),
    };
    s.display = DisplaySettings {
        gamma: DisplaySettings::gamma_of(80),
        brightness: DisplaySettings::brightness_of(30),
        contrast: DisplaySettings::contrast_of(75),
    };
    s.network = NetworkSettings {
        connection: 3,
        max_up_bps: 6_000,
        max_down_bps: 80_000,
    };
    s.accessibility.set("text_scale", "1.5").unwrap();
    s.accessibility.set("colorblind", "tritanopia").unwrap();
    s.accessibility.set("subtitle_size", "extra_large").unwrap();
    s.accessibility
        .set("subtitle_background", "opaque")
        .unwrap();
    for id in ["reduce_flashing", "reduce_motion", "high_contrast"] {
        s.accessibility.set(id, "on").unwrap();
    }
    for id in ["crouch", "sprint"] {
        s.accessibility.set(id, "toggle").unwrap();
    }
    s.accessibility.set("scope", "hold").unwrap();
    s
}

#[test]
fn the_screen_has_seven_tabs_and_a_row_for_every_option_the_game_has() {
    let screen = default_screen();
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
    assert_eq!(screen.rows_in(0).len(), VIDEO_ROWS.len());
    assert_eq!(
        screen.rows_in(1).len(),
        QualitySettings::options().len() + GRAPHICS_EXTRA_ROWS.len() - 1,
        "the texture detail row stands on the Video page, as in the original"
    );
    assert_eq!(
        screen.rows_in(2).len(),
        AUDIO_ROWS.len() + AUDIO_EXTRA_ROWS.len()
    );
    assert_eq!(screen.rows_in(3).len(), GAMEPLAY_ROWS.len());
    assert_eq!(screen.rows_in(4).len(), CONTROLS_ROWS.len());
    assert_eq!(screen.rows_in(5).len(), OPTION_NAMES.len());
    assert_eq!(screen.rows_in(6).len(), NETWORK_ROWS.len());
    let ids = all_ids(&screen);
    for id in VIDEO_ROWS
        .iter()
        .chain(&AUDIO_ROWS)
        .chain(&GAMEPLAY_ROWS)
        .chain(&CONTROLS_ROWS)
        .chain(&NETWORK_ROWS)
        .chain(&GRAPHICS_EXTRA_ROWS)
        .chain(&OPTION_NAMES)
    {
        assert!(ids.iter().any(|i| i == id), "no row {id}");
    }
    for desc in QualitySettings::options() {
        assert!(ids.iter().any(|i| i == desc.name), "no row {}", desc.name);
    }
    // one audio row per bus, in the order of Bus::ALL, and the movie volume after them
    assert_eq!(AUDIO_ROWS.len(), Bus::ALL.len() + 1);
    assert_eq!(AUDIO_ROWS[Bus::ALL.len()], "movie_volume");
    // and every row belongs to a section, in the tab it is on
    for (tab, section) in [
        Section::Video,
        Section::Graphics,
        Section::Audio,
        Section::Gameplay,
        Section::Controls,
        Section::Accessibility,
        Section::Network,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(screen.tab_names()[tab], section.title());
        for row in screen.rows_in(tab) {
            // the original's texture size and quality boxes are on the Video page and are graphics settings
            let expected = if VIDEO_PAGE_QUALITY_ROWS.contains(&row.id.as_str()) {
                Section::Graphics
            } else {
                section
            };
            assert_eq!(section_of(&row.id), Some(expected), "{}", row.id);
        }
    }
    assert_eq!(section_of("nope"), None);
}

#[test]
fn a_screen_shows_exactly_the_settings_it_was_given() {
    for original in [
        GameSettings::default(),
        everything_different(),
        GameSettings {
            quality: QualitySettings::preset(QualityTier::Ultra),
            ..GameSettings::default()
        },
        GameSettings {
            quality: QualitySettings::preset(QualityTier::Medium),
            ..GameSettings::default()
        },
        // a resolution the monitor list does not have
        GameSettings {
            video: VideoSettings {
                resolution: (1000, 700),
                ..VideoSettings::default()
            },
            ..GameSettings::default()
        },
    ] {
        let screen = screen_for(&original);
        assert!(!screen.has_changes());
        assert_eq!(applied_settings(&screen).unwrap(), original);
        assert_eq!(pending_settings(&screen).unwrap(), original);
    }
}

#[test]
fn edits_are_pending_until_apply_and_then_become_the_game_settings() {
    let original = GameSettings::default();
    let mut screen = screen_for(&original);
    screen.set_text("shadows", "low").unwrap();
    screen.set_text("render_scale", "0.7").unwrap();
    screen.set_text("music_volume", "0.2").unwrap();
    screen.set_text("text_scale", "1.3").unwrap();
    screen.set_text("fov", "100").unwrap();
    screen.set_text("vsync", "off").unwrap();
    screen.set_text("aspect", "letterbox").unwrap();
    screen.set_text("ui_scale", "0.8").unwrap();
    screen.set_text("window_mode", "borderless").unwrap();
    screen.set_text("resolution", "2560x1440").unwrap();

    assert_eq!(applied_settings(&screen).unwrap(), original);
    let pending = pending_settings(&screen).unwrap();
    assert_ne!(pending, original);
    assert_eq!(pending.quality.render_scale, 0.7);
    assert_eq!(pending.video.resolution, (2560, 1440));

    let out = screen.apply(10.0).unwrap();
    // ten edits, and the quality row that follows the shadows and the render scale
    assert_eq!(out.changes.len(), 11);
    let now = applied_settings(&screen).unwrap();
    assert_eq!(now, pending);
    assert_eq!(now.audio.music, 0.2);
    assert_eq!(now.audio.master, original.audio.master);
    assert_eq!(now.accessibility.text_scale, 1.3);
    assert_eq!(now.video.window_mode, WindowMode::Borderless);
    assert_eq!(now.video.ui.aspect, AspectMode::Letterbox);
    assert_eq!(now.video.ui.user_scale, 0.8);
    assert_eq!(now.video.fov, 100.0);
    assert!(!now.video.vsync);
    now.quality.validate().unwrap();
}

#[test]
fn revert_throws_the_edits_away_and_reset_goes_to_the_defaults_but_only_after_apply() {
    let custom = everything_different();
    let mut screen = screen_for(&custom);
    screen.set_text("shadows", "high").unwrap();
    screen.revert();
    assert_eq!(pending_settings(&screen).unwrap(), custom);

    screen.reset_all().unwrap();
    assert_eq!(applied_settings(&screen).unwrap(), custom);
    let pending = pending_settings(&screen).unwrap();
    // the resolution default is the fresh install's 1920x1080 when the monitor offers it
    assert_eq!(pending, GameSettings::default());
    assert!(screen.has_changes());
    screen.apply(1.0).unwrap();
    assert_eq!(applied_settings(&screen).unwrap(), GameSettings::default());
}

#[test]
fn the_default_resolution_is_the_largest_when_the_monitor_does_not_offer_the_usual_one() {
    let mut s = GameSettings::default();
    s.video.resolution = (1366, 768);
    let mut screen = build_screen(&s, &[(1366, 768), (1600, 900)], 15.0).unwrap();
    screen.set_text("resolution", "1366x768").unwrap();
    screen.reset_row("resolution").unwrap();
    assert_eq!(screen.pending("resolution"), Some("1600x900"));
    // with no list at all the current resolution is the only one
    let only = build_screen(&s, &[], 15.0).unwrap();
    assert_eq!(
        only.row("resolution").unwrap().kind.expected(),
        "one of 1366x768"
    );
    assert_eq!(only.default_of("resolution"), Some("1366x768"));
}

#[test]
fn the_resolution_list_is_sorted_smallest_first_and_has_each_size_once() {
    let list = resolution_words(&[(1920, 1080), (1280, 720), (1920, 1080)], (1280, 720));
    assert_eq!(list, [(1280, 720), (1920, 1080)]);
    let with_current = resolution_words(&[(1920, 1080), (1280, 720)], (1600, 900));
    assert_eq!(with_current, [(1280, 720), (1600, 900), (1920, 1080)]);
    // same area, different shape: the narrower one first, and neither is lost
    let same_area = resolution_words(&[(1000, 1000)], (500, 2000));
    assert_eq!(same_area, [(500, 2000), (1000, 1000)]);
    // stepping up a resolution goes to a larger one
    let mut screen = default_screen();
    assert_eq!(
        screen.step("resolution", Step::Increase).unwrap(),
        "2560x1440"
    );
    assert_eq!(
        screen.step("resolution", Step::Decrease).unwrap(),
        "1920x1080"
    );
    assert_eq!(
        screen.step("resolution", Step::Decrease).unwrap(),
        "1280x720"
    );
    assert_eq!(parse_size("1280x720"), Some((1280, 720)));
    assert_eq!(parse_size("1280"), None);
    assert_eq!(parse_size("ax720"), None);
    assert_eq!(parse_size("1280xb"), None);
}

#[test]
fn a_setting_that_is_out_of_range_is_refused_when_the_screen_is_built() {
    let mut s = GameSettings::default();
    s.quality.render_scale = 5.0;
    let e = build_screen(&s, &SIZES, 15.0).unwrap_err();
    assert_eq!(e.to_string(), "render_scale takes a number from 0.5 to 1");
    let mut s = GameSettings::default();
    s.video.fov = f32::NAN;
    assert!(build_screen(&s, &SIZES, 15.0).is_err());
    let mut s = GameSettings::default();
    s.video.fov = 200.0;
    assert_eq!(
        build_screen(&s, &SIZES, 15.0).unwrap_err().to_string(),
        "fov takes a number from 30 to 120"
    );
    let mut s = GameSettings::default();
    s.audio.sfx = 1.5;
    assert!(build_screen(&s, &SIZES, 15.0).is_err());
    let mut s = GameSettings::default();
    s.video.ui.user_scale = 2.0;
    assert!(build_screen(&s, &SIZES, 15.0).is_err());
    assert!(build_screen(&GameSettings::default(), &SIZES, 0.0).is_err());
}

#[test]
fn the_graphics_rows_say_no_in_the_same_words_and_for_the_same_values_as_the_settings_themselves() {
    let probes = [
        "", " ", "abc", "NaN", "nan", "inf", "-inf", "-1", "-0.5", "0", "0.0", "0.1", "0.25",
        "0.5", "0.50", "0.75", "1", "1.0", "1.5", "2", "2.0", "3", "3.5", "4", "8", "16", "17",
        "50", "100", "999", "1000", "1001", "1e3", "on", "ON", " off ", "true", "no", "yes", "1 ",
        "off", "low", "Medium", "HIGH", "ultra", "fxaa", "msaa2", "MSAA4", "quarter", "half",
        "full", "0,5",
    ];
    let screen = default_screen();
    let mut agreed = 0;
    for desc in QualitySettings::options() {
        for probe in probes {
            let mut real = QualitySettings::default();
            let real_result = real.set(desc.name, probe);
            let mut model = screen.clone();
            let model_result = model.set_text(desc.name, probe);
            match (real_result, model_result) {
                (Ok(()), Ok(text)) => {
                    assert_eq!(
                        real.get(desc.name).as_deref(),
                        Some(text.as_str()),
                        "{} = {probe:?}",
                        desc.name
                    );
                    agreed += 1;
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "{} = {probe:?}", desc.name);
                    agreed += 1;
                }
                (a, b) => panic!(
                    "{} = {probe:?}: the setting says {a:?}, the screen {b:?}",
                    desc.name
                ),
            }
        }
    }
    assert_eq!(agreed, 10 * probes.len());
}

#[test]
fn the_accessibility_rows_say_no_in_the_same_words_and_for_the_same_values_as_the_settings_themselves()
 {
    let probes = [
        "",
        "abc",
        "NaN",
        "inf",
        "-1",
        "0",
        "0.7",
        "0.8",
        "0.80",
        "1",
        "1.5",
        "2",
        "2.0",
        "2.1",
        "3",
        "on",
        "OFF",
        "true",
        "no",
        "1",
        "hold",
        "Toggle",
        " hold ",
        "holdtoggle",
        "off",
        "protanopia",
        "Deuteranopia",
        "tritanopia",
        "achromatopsia",
        "small",
        "medium",
        "large",
        "extra_large",
        "extra large",
        "none",
        "translucent",
        "opaque",
        "clear",
    ];
    let screen = default_screen();
    let mut agreed = 0;
    for id in OPTION_NAMES {
        for probe in probes {
            let mut real = AccessibilitySettings::default();
            let real_result = real.set(id, probe);
            let mut model = screen.clone();
            let model_result = model.set_text(id, probe);
            match (real_result, model_result) {
                (Ok(()), Ok(text)) => {
                    assert_eq!(
                        real.get(id).as_deref(),
                        Some(text.as_str()),
                        "{id} = {probe:?}"
                    );
                    agreed += 1;
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "{id} = {probe:?}");
                    agreed += 1;
                }
                (a, b) => panic!("{id} = {probe:?}: the setting says {a:?}, the screen {b:?}"),
            }
        }
    }
    assert_eq!(agreed, 10 * probes.len());
}

#[test]
fn stepping_any_row_any_number_of_times_always_gives_a_value_the_game_accepts() {
    let mut screen = default_screen();
    for id in all_ids(&screen) {
        for dir in [Step::Increase, Step::Decrease, Step::Increase] {
            for _ in 0..45 {
                screen.step(&id, dir).unwrap();
                let pending =
                    pending_settings(&screen).unwrap_or_else(|e| panic!("{id} after a step: {e}"));
                pending.quality.validate().unwrap();
                assert!((FOV_RANGE.0..=FOV_RANGE.1).contains(&pending.video.fov));
                assert!((0.5..=1.0).contains(&pending.video.ui.user_scale));
                for v in [
                    pending.audio.master,
                    pending.audio.music,
                    pending.audio.sfx,
                    pending.audio.voice,
                    pending.audio.ui,
                ] {
                    assert!((0.0..=1.0).contains(&v), "{id}: {v}");
                }
                let (lo, hi) = (0.8, 2.0);
                assert!((lo..=hi).contains(&pending.accessibility.text_scale));
            }
        }
    }
}

#[test]
fn every_range_row_walks_its_whole_grid_with_short_numbers() {
    let screen = default_screen();
    for id in all_ids(&screen) {
        let RowKind::Range { min, max, step } = screen.row(&id).unwrap().kind else {
            continue;
        };
        let mut walk = screen.clone();
        // A wrapping row never stays at an end, so it is put there.
        if screen.row(&id).unwrap().wraps {
            walk.set_text(&id, &min.to_string()).unwrap();
        } else {
            for _ in 0..200 {
                walk.step(&id, Step::Decrease).unwrap();
            }
        }
        assert_eq!(
            walk.pending(&id),
            Some(min.to_string().as_str()),
            "{id} floor"
        );
        let mut texts = vec![walk.pending(&id).unwrap().to_owned()];
        for _ in 0..200 {
            let t = walk.step(&id, Step::Increase).unwrap();
            // A wrapping row comes back to the floor: that is the end of the grid.
            if texts.first() == Some(&t) && texts.len() > 1 {
                break;
            }
            if texts.last() != Some(&t) {
                texts.push(t);
            }
        }
        assert_eq!(texts.last().unwrap(), &max.to_string(), "{id} ceiling");
        // every number is at most three decimals: no float noise like 0.90000004
        for t in &texts {
            let decimals = t.split_once('.').map_or(0, |(_, d)| d.len());
            assert!(decimals <= 3, "{id}: {t}");
        }
        let expected = ((max - min) / step).ceil() as usize + 1;
        assert_eq!(texts.len(), expected, "{id}: {texts:?}");
    }
}

#[test]
fn changing_the_window_or_the_resolution_asks_first_and_other_changes_do_not() {
    for (id, text) in [("window_mode", "exclusive"), ("resolution", "1280x720")] {
        let mut screen = default_screen();
        screen.set_text(id, text).unwrap();
        let out = screen.apply(50.0).unwrap();
        assert_eq!(out.confirm_until, Some(65.0), "{id}");
    }
    for (id, text) in [
        ("vsync", "off"),
        ("fov", "90"),
        ("aspect", "letterbox"),
        ("ui_scale", "0.9"),
        ("shadows", "off"),
        ("render_scale", "0.6"),
        ("master_volume", "0.1"),
        ("text_scale", "1.5"),
        ("crouch", "toggle"),
    ] {
        let mut screen = default_screen();
        screen.set_text(id, text).unwrap();
        let out = screen.apply(50.0).unwrap();
        // a graphics row also moves the quality row (it now reads `custom`)
        let expected = if QualitySettings::options().iter().any(|o| o.name == id) {
            2
        } else {
            1
        };
        assert_eq!(out.changes.len(), expected, "{id}");
        assert_eq!(out.confirm_until, None, "{id}");
    }
}

#[test]
fn if_the_player_does_not_keep_a_new_resolution_the_old_settings_come_back() {
    let before = GameSettings::default();
    let mut screen = screen_for(&before);
    screen.set_text("resolution", "3840x2160").unwrap();
    screen.set_text("window_mode", "exclusive").unwrap();
    screen.set_text("shadows", "off").unwrap();
    screen.apply(0.0).unwrap();
    assert_eq!(
        applied_settings(&screen).unwrap().video.resolution,
        (3840, 2160)
    );
    assert_eq!(
        screen.confirm_prompt(4.0).as_deref(),
        Some("Keep these settings? Reverting in 11 s")
    );
    assert_eq!(screen.tick(14.9), None);
    let undo = screen.tick(15.0).expect("time is up");
    assert_eq!(
        affected_sections(&undo),
        [Section::Video, Section::Graphics]
    );
    assert_eq!(applied_settings(&screen).unwrap(), before);
    assert_eq!(pending_settings(&screen).unwrap(), before);
}

#[test]
fn what_changed_says_which_parts_of_the_game_to_reapply() {
    let mut screen = default_screen();
    assert!(affected_sections(&screen.changed()).is_empty());
    screen.set_text("master_volume", "0.5").unwrap();
    screen.set_text("sfx_volume", "0.5").unwrap();
    assert_eq!(affected_sections(&screen.changed()), [Section::Audio]);
    screen.set_text("high_contrast", "on").unwrap();
    screen.set_text("bloom", "off").unwrap();
    screen.set_text("fov", "70").unwrap();
    assert_eq!(
        affected_sections(&screen.changed()),
        [
            Section::Video,
            Section::Graphics,
            Section::Audio,
            Section::Accessibility
        ]
    );
    let unknown = [Change {
        id: "nope".into(),
        from: "a".into(),
        to: "b".into(),
    }];
    assert!(affected_sections(&unknown).is_empty());
    // the order and repeats of the input do not matter
    let change = |id: &str| Change {
        id: id.into(),
        from: "a".into(),
        to: "b".into(),
    };
    let shuffled = [
        change("music_volume"),
        change("shadows"),
        change("fov"),
        change("high_contrast"),
        change("sfx_volume"),
        change("vsync"),
    ];
    assert_eq!(
        affected_sections(&shuffled),
        [
            Section::Video,
            Section::Graphics,
            Section::Audio,
            Section::Accessibility
        ]
    );
}

#[test]
fn a_quality_preset_sets_every_graphics_row_and_names_itself() {
    let mut screen = default_screen();
    // a fresh install is the default tier
    assert_eq!(quality_label_of(&screen), "high");
    for tier in QualityTier::ALL {
        set_quality_preset(&mut screen, tier).unwrap();
        assert_eq!(quality_label_of(&screen), tier.name());
        assert_eq!(
            pending_settings(&screen).unwrap().quality,
            QualitySettings::preset(tier)
        );
    }
    // the applied values did not move
    assert_eq!(applied_settings(&screen).unwrap(), GameSettings::default());
    // changing one value after a preset makes it Custom, and the preset's other values stay
    set_quality_preset(&mut screen, QualityTier::Medium).unwrap();
    screen.step("bloom", Step::Increase).unwrap();
    assert_eq!(quality_label_of(&screen), "Custom");
    assert_eq!(screen.pending("shadows"), Some("low"));
    screen.set_text("bloom", "on").unwrap();
    assert_eq!(quality_label_of(&screen), "medium");
    // the other tabs are untouched
    assert_eq!(screen.pending("fov"), Some("80"));
    // an edit to a non-graphics row does not change the label
    screen.set_text("fov", "100").unwrap();
    assert_eq!(quality_label_of(&screen), "medium");
}

#[test]
fn a_preset_cannot_be_set_while_a_confirmation_is_open() {
    let mut screen = default_screen();
    screen.set_text("window_mode", "borderless").unwrap();
    screen.apply(0.0).unwrap();
    assert_eq!(
        set_quality_preset(&mut screen, QualityTier::Low),
        Err(SettingsError::Locked)
    );
    assert_eq!(quality_label_of(&screen), "high");
    assert_eq!(screen.pending("shadows"), Some("medium")); // the default tier
}

#[test]
fn rows_read_the_way_a_player_expects() {
    let screen = default_screen();
    let show = |id| screen.display_value(id).unwrap();
    assert_eq!(show("window_mode"), "Windowed");
    assert_eq!(show("resolution"), "1920x1080");
    assert_eq!(show("vsync"), "On");
    assert_eq!(show("fov"), "80°");
    assert_eq!(show("aspect"), "Spread out");
    assert_eq!(show("ui_scale"), "100%");
    assert_eq!(show("shadows"), "Medium");
    assert_eq!(show("anisotropy"), "8x");
    assert_eq!(show("render_scale"), "100%");
    assert_eq!(show("view_distance"), "100%");
    assert_eq!(show("particle_density"), "85%");
    assert_eq!(show("lod_bias"), "0");
    assert_eq!(show("max_decals"), "400");
    assert_eq!(show("dynamic_resolution"), "Off");
    assert_eq!(show("master_volume"), "80%");
    assert_eq!(show("music_volume"), "60%");
    assert_eq!(show("voice_volume"), "100%");
    assert_eq!(show("text_scale"), "100%");
    assert_eq!(show("subtitle_size"), "Medium");
    assert_eq!(show("colorblind"), "Off");
    assert_eq!(show("crouch"), "Hold");
    assert_eq!(show("reduce_motion"), "Off");
    let labels: Vec<_> = screen.rows_in(1).iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels[0], "Shadows");
    assert_eq!(labels[1], "Anisotropic filtering");
    assert_eq!(humanize_id("some_new_option"), "Some new option");
    assert_eq!(quality_label("some_new_option"), "Some new option");
}

#[test]
fn the_defaults_of_the_rows_are_the_defaults_of_the_settings() {
    let screen = default_screen();
    for desc in QualitySettings::options() {
        assert_eq!(
            screen.default_of(desc.name),
            QualitySettings::default().get(desc.name).as_deref(),
            "{}",
            desc.name
        );
    }
    for id in OPTION_NAMES {
        assert_eq!(
            screen.default_of(id),
            AccessibilitySettings::default().get(id).as_deref(),
            "{id}"
        );
    }
    let core = Settings::default();
    assert_eq!(
        screen.default_of("master_volume"),
        Some(core.master_volume.to_string().as_str())
    );
    assert_eq!(
        screen.default_of("music_volume"),
        Some(core.music_volume.to_string().as_str())
    );
    assert_eq!(
        screen.default_of("sfx_volume"),
        Some(core.sfx_volume.to_string().as_str())
    );
    assert_eq!(screen.default_of("voice_volume"), Some("1"));
    assert_eq!(screen.default_of("ui_volume"), Some("1"));
    // The movie volume starts where the original's audio page does.
    assert_eq!(screen.default_of("movie_volume"), Some("0.9"));
    assert_eq!(screen.default_of("vsync"), Some(on_off(core.vsync)));
    assert_eq!(screen.default_of("fov"), Some("80"));
    assert_eq!(DEFAULT_FOV, 80.0);
    // a fresh screen has nothing to apply and every row at its default
    assert!(!screen.has_changes());
    for tab in 0..4 {
        assert!(screen.view(tab).iter().all(|r| r.is_default));
    }
    // rows with nothing special: all of the pending values are the defaults
    assert_eq!(pending_settings(&screen).unwrap(), GameSettings::default());
    assert_eq!(GameSettings::default().video.fov, DEFAULT_FOV);
    assert_eq!(
        GameSettings::default().video.window_mode,
        WindowMode::Windowed
    );
    assert!(GameSettings::default().video.vsync);
    assert_eq!(GameSettings::default().video.resolution, (1920, 1080));
    assert_eq!(UI_SCALE_RANGE, (0.5, 1.0));
}

#[test]
fn the_volumes_reach_the_mixer_and_come_back() {
    let mut audio = NullAudio::new();
    assert_eq!(
        AudioSettings::read(&audio),
        AudioSettings {
            master: 1.0,
            music: 1.0,
            sfx: 1.0,
            voice: 1.0,
            ui: 1.0,
            movie: DEFAULT_MOVIE_VOLUME,
            ..AudioSettings::default()
        }
    );
    let v = AudioSettings {
        master: 0.3,
        music: 0.0,
        sfx: 0.6,
        voice: 0.9,
        ui: 0.1,
        movie: DEFAULT_MOVIE_VOLUME,
        ..AudioSettings::default()
    };
    v.apply(&mut audio);
    assert_eq!(AudioSettings::read(&audio), v);
    assert_eq!(audio.bus_volume(Bus::Master), 0.3);
    assert_eq!(audio.bus_volume(Bus::Music), 0.0);
    assert_eq!(audio.bus_volume(Bus::Sfx), 0.6);
    assert_eq!(audio.bus_volume(Bus::Voice), 0.9);
    assert_eq!(audio.bus_volume(Bus::Ui), 0.1);
    for bus in Bus::ALL {
        assert!(v.volume(bus).is_some());
    }
    // the screen's applied volumes go straight to the mixer
    let mut screen = default_screen();
    screen.set_text("voice_volume", "0.4").unwrap();
    screen.apply(0.0).unwrap();
    applied_settings(&screen).unwrap().audio.apply(&mut audio);
    assert_eq!(audio.bus_volume(Bus::Voice), 0.4);
    assert_eq!(
        audio.bus_volume(Bus::Master),
        AudioSettings::default().master
    );
}

#[test]
fn the_settings_file_values_go_in_and_out() {
    let core = Settings {
        vsync: false,
        fullscreen: true,
        master_volume: 0.25,
        music_volume: 0.5,
        sfx_volume: 0.75,
        sky_fog: false,
        difficulty: "hard".to_owned(),
        combo_weapons: false,
        vertical_weapons_list: false,
    };
    let s = GameSettings::from_core(&core);
    // Values the settings screen does not edit survive writing it back.
    let mut back = Settings {
        sky_fog: true,
        ..core.clone()
    };
    s.write_core(&mut back);
    assert!(back.sky_fog);
    assert!(!s.video.vsync);
    assert_eq!(s.video.window_mode, WindowMode::Borderless);
    assert_eq!(
        (s.audio.master, s.audio.music, s.audio.sfx),
        (0.25, 0.5, 0.75)
    );
    assert_eq!(s.gameplay.difficulty, Difficulty::Hard);
    // the rest is the defaults
    assert_eq!(s.quality, QualitySettings::default());
    assert_eq!(s.audio.voice, 1.0);
    let windowed = GameSettings::from_core(&Settings::default());
    assert_eq!(windowed.video.window_mode, WindowMode::Windowed);
    assert!(windowed.video.vsync);
    assert_eq!(windowed, GameSettings::default());

    let mut out = Settings::default();
    s.write_core(&mut out);
    assert_eq!(out, core);
    let mut exclusive = s.clone();
    exclusive.video.window_mode = WindowMode::Exclusive;
    exclusive.write_core(&mut out);
    assert!(out.fullscreen);
    exclusive.video.window_mode = WindowMode::Windowed;
    exclusive.write_core(&mut out);
    assert!(!out.fullscreen);
}

#[test]
fn the_window_request_carries_the_mode_and_the_resolution() {
    let v = VideoSettings {
        window_mode: WindowMode::Exclusive,
        resolution: (2560, 1440),
        ..VideoSettings::default()
    };
    let r = v.display_request();
    assert_eq!(r.mode, WindowMode::Exclusive);
    assert_eq!(r.resolution, Some((2560, 1440)));
    assert_eq!(r.monitor, None);
    assert_eq!(r.refresh_hz, None);
}

#[test]
fn the_screen_can_be_driven_with_navigation_inputs_alone() {
    use ss2_core::input::NavInput;
    let mut screen = default_screen();
    // Video tab: focus the vsync row (eighth) and flip it, then change the tab and lower the music volume
    for _ in 0..7 {
        screen.press(NavInput::Down).unwrap();
    }
    assert_eq!(screen.focused(), "vsync");
    assert_eq!(screen.press(NavInput::Activate), Ok(Nav::Changed));
    assert_eq!(screen.pending("vsync"), Some("off"));
    screen.next_tab();
    screen.next_tab();
    assert_eq!(screen.focused(), "master_volume");
    // the effects volume stands before the music volume, as on the original's audio page
    screen.press(NavInput::Down).unwrap();
    assert_eq!(screen.focused(), "sfx_volume");
    assert_eq!(screen.press(NavInput::Left), Ok(Nav::Changed));
    assert_eq!(screen.pending("sfx_volume"), Some("0.7"));
    assert_eq!(screen.changed().len(), 2);
    let out = screen.apply(0.0).unwrap();
    assert_eq!(out.changes.len(), 2);
    let now = applied_settings(&screen).unwrap();
    assert!(!now.video.vsync);
    assert_eq!(now.audio.sfx, 0.7);
}

#[test]
fn an_option_this_build_does_not_know_still_gets_a_usable_row() {
    // `QualitySettings` may gain options before this file does: they get a label made from the name and a step of a twentieth of the range.
    let range = quality_row(&OptionDesc {
        name: "new_thing",
        kind: OptionKind::Range { min: 1.0, max: 3.0 },
    });
    assert_eq!(range.label, "New thing");
    assert_eq!(
        range.kind,
        RowKind::Range {
            min: 1.0,
            max: 3.0,
            step: 0.1
        }
    );
    assert_eq!(range.format, ValueFormat::Plain);
    assert_eq!(range.default, "1");
    let choice = quality_row(&OptionDesc {
        name: "mode_thing",
        kind: OptionKind::Choice(&["first", "second", "third"]),
    });
    assert_eq!(choice.default, "first");
    assert_eq!(
        choice.kind,
        RowKind::Choice(vec!["first".into(), "second".into(), "third".into()])
    );
    let count = quality_row(&OptionDesc {
        name: "other_thing",
        kind: OptionKind::Count { min: 0, max: 100 },
    });
    assert_eq!(
        count.kind,
        RowKind::Count {
            min: 0,
            max: 100,
            step: 5
        }
    );
    assert_eq!(count.default, "0");
    let small = quality_row(&OptionDesc {
        name: "small_thing",
        kind: OptionKind::Count { min: 0, max: 10 },
    });
    assert_eq!(
        small.kind,
        RowKind::Count {
            min: 0,
            max: 10,
            step: 1
        }
    );
    let decals = quality_row(&OptionDesc {
        name: "max_decals",
        kind: OptionKind::Count { min: 0, max: 1000 },
    });
    assert_eq!(
        decals.kind,
        RowKind::Count {
            min: 0,
            max: 1000,
            step: 50
        }
    );
    let toggle = quality_row(&OptionDesc {
        name: "t",
        kind: OptionKind::Toggle,
    });
    assert_eq!(toggle.kind, RowKind::Toggle);
    assert_eq!(toggle.default, "off");
    assert_eq!(humanize_id(""), "");
    assert!(accessibility_row("nope").is_none());
}

#[test]
fn the_steps_of_the_graphics_rows_are_the_ones_documented() {
    let screen = default_screen();
    let step_of = |id: &str| match screen.row(id).unwrap().kind {
        RowKind::Range { step, .. } => step,
        _ => panic!("{id} is not a range"),
    };
    assert_eq!(step_of("lod_bias"), 0.25);
    assert_eq!(step_of("view_distance"), 0.1);
    assert_eq!(step_of("particle_density"), 0.05);
    assert_eq!(step_of("render_scale"), 0.05);
    assert_eq!(step_of("fov"), 5.0);
    assert_eq!(step_of("ui_scale"), 0.05);
    assert_eq!(step_of("text_scale"), 0.1);
    assert_eq!(step_of("master_volume"), 0.1);
    // formats
    for id in [
        "view_distance",
        "particle_density",
        "render_scale",
        "ui_scale",
        "text_scale",
        "master_volume",
        "music_volume",
        "sfx_volume",
        "voice_volume",
        "ui_volume",
        "movie_volume",
    ] {
        assert_eq!(screen.row(id).unwrap().format, ValueFormat::Percent, "{id}");
    }
    for id in ["lod_bias", "max_decals", "shadows", "bloom"] {
        assert_eq!(screen.row(id).unwrap().format, ValueFormat::Plain, "{id}");
    }
    assert_eq!(screen.row("fov").unwrap().format, ValueFormat::Suffix("°"));
    assert_eq!(
        screen.row("anisotropy").unwrap().format,
        ValueFormat::Suffix("x")
    );
    // risky rows are exactly the window mode and the resolution
    let risky: Vec<_> = all_ids(&screen)
        .into_iter()
        .filter(|id| screen.row(id).unwrap().risky)
        .collect();
    assert_eq!(risky, ["window_mode", "resolution"]);
}

// ------------------------------------------------------------------ T04-052: the app's use of the screen

#[test]
fn the_gameplay_tab_has_the_weapon_options_and_the_mouse() {
    let screen = default_screen();
    let ids: Vec<&str> = screen.rows_in(3).iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, GAMEPLAY_ROWS);
    let ids: Vec<&str> = screen.rows_in(4).iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "mouse_sensitivity",
            "invert_mouse",
            "mouse_smoothing",
            "controller_dead_zone"
        ]
    );
    assert_eq!(screen.row("combo_weapons").unwrap().label, "Combo weapons");
    assert_eq!(
        screen.row("vertical_weapons_list").unwrap().label,
        "Vertical weapons list"
    );
    let mut screen = default_screen();
    screen.set_text("mouse_sensitivity", "2").unwrap();
    screen.set_text("invert_mouse", "on").unwrap();
    assert_eq!(
        screen.row("mouse_smoothing").unwrap().label,
        "Mouse smoothing"
    );
    screen.set_text("mouse_smoothing", "off").unwrap();
    screen.set_text("combo_weapons", "on").unwrap();
    assert!(screen.set_text("mouse_sensitivity", "9").is_err());
    screen.apply(0.0).unwrap();
    let g = applied_settings(&screen).unwrap().gameplay;
    assert_eq!(
        (g.mouse_sensitivity, g.invert_mouse, g.combo_weapons),
        (2.0, true, true)
    );
    assert!(
        !g.mouse_smoothing && GameplaySettings::default().mouse_smoothing,
        "smoothing is on until the player turns it off"
    );
    assert_eq!(
        (g.mouse_sensitivity, g.invert_mouse, g.combo_weapons),
        (2.0, true, true)
    );
    assert!(screen.changed().is_empty(), "applied");
}

#[test]
fn the_weapon_options_go_through_the_settings_file() {
    let core = Settings {
        combo_weapons: true,
        vertical_weapons_list: true,
        ..Settings::default()
    };
    let s = GameSettings::from_core(&core);
    assert!(s.gameplay.combo_weapons && s.gameplay.vertical_weapons_list);
    let mut out = Settings::default();
    s.write_core(&mut out);
    assert_eq!(out, core);
}

#[test]
fn rows_can_be_left_out_and_keep_the_value_they_had() {
    let mut base = GameSettings::default();
    base.video.ui = ScaleSettings {
        aspect: AspectMode::Letterbox,
        user_scale: 0.75,
    };
    let screen =
        build_screen_without(&base, &SIZES, 15.0, &["aspect", "ui_scale", "nope"]).unwrap();
    assert_eq!(screen.rows_in(0).len(), VIDEO_ROWS.len() - 2);
    assert!(screen.row("aspect").is_none() && screen.row("ui_scale").is_none());
    assert_eq!(applied_settings_over(&screen, &base).unwrap(), base);
    // without a base the left-out rows are the defaults
    assert_eq!(
        applied_settings(&screen).unwrap().video.ui,
        ScaleSettings::default()
    );
    let mut screen = screen;
    screen.set_text("fov", "100").unwrap();
    assert_eq!(
        pending_settings_over(&screen, &base).unwrap().video.ui,
        base.video.ui
    );
    assert_eq!(
        pending_settings_over(&screen, &base).unwrap().video.fov,
        100.0
    );
}

#[test]
fn the_options_text_round_trips_what_the_settings_file_cannot_hold() {
    // what a restart has: the settings file first, the options text over it
    let mut s = everything_different();
    s.video.window_mode = WindowMode::Exclusive;
    let mut file = Settings::default();
    s.write_core(&mut file);
    let text = s.options_text();
    assert!(!text.contains("vsync") && !text.contains("master_volume"));
    assert!(text.contains("render_scale") && text.contains("mouse_sensitivity = \"2.5\""));
    let back = GameSettings::from_core(&file).with_options_text(&text);
    assert_eq!(back, s);
}

#[test]
fn the_options_text_never_fails_and_never_overrides_the_settings_file() {
    let base = GameSettings::default();
    let junk = "# comment
nonsense
fov = \"500\"
shadows = \"purple\"
bloom = \"off\"
vsync = \"off\"
master_volume = \"0\"
                resolution = \"10x10\"
colorblind = \"deuteranopia\"
unknown_row = \"1\"
=
";
    let got = base.clone().with_options_text(junk);
    let mut want = base.clone();
    want.quality.set("bloom", "off").unwrap();
    want.accessibility
        .set("colorblind", "deuteranopia")
        .unwrap();
    assert_eq!(
        got, want,
        "only the valid values of rows the options file keeps"
    );
    assert_eq!(base.clone().with_options_text(""), base);
    // a good resolution is taken
    let got = base.clone().with_options_text(
        "resolution = \"1600x900\"
",
    );
    assert_eq!(got.video.resolution, (1600, 900));
}

#[test]
fn the_window_mode_of_the_options_text_gives_way_to_the_settings_file() {
    let text = "window_mode = \"exclusive\"
";
    // fullscreen in the settings file: the options file says which kind
    let fullscreen = GameSettings::from_core(&Settings {
        fullscreen: true,
        ..Settings::default()
    });
    assert_eq!(
        fullscreen.clone().with_options_text(text).video.window_mode,
        WindowMode::Exclusive
    );
    assert_eq!(
        fullscreen
            .with_options_text(
                "window_mode = \"windowed\"
"
            )
            .video
            .window_mode,
        WindowMode::Borderless,
        "the settings file says fullscreen"
    );
    // windowed in the settings file: a stale "exclusive" is ignored
    let windowed = GameSettings::from_core(&Settings::default());
    assert_eq!(
        windowed.with_options_text(text).video.window_mode,
        WindowMode::Windowed
    );
}

#[test]
fn a_saved_graphics_choice_is_told_from_a_file_without_one() {
    assert!(!options_text_has_quality(""));
    assert!(!options_text_has_quality(
        "fov = \"80\"
"
    ));
    assert!(options_text_has_quality(
        &GameSettings::default().options_text()
    ));
    assert!(options_text_has_quality("bloom = \"on\""));
}

#[test]
fn the_anti_aliasing_row_offers_the_original_levels_and_is_saved_once_chosen() {
    let screen = default_screen();
    let row = screen.row("msaa").unwrap();
    assert_eq!(row.label, "Anti-aliasing");
    assert_eq!(screen.display_value("msaa").unwrap(), "4x");
    // The original's levels, then the post-process smoothing.
    let RowKind::Choice(words) = &row.kind else {
        panic!("a choice row");
    };
    assert_eq!(words, &["off", "2x", "4x", "8x", "16x", "FXAA"]);
    // Not chosen yet: the options text leaves the line out, so the install's Sam2.ini still decides.
    assert!(!options_text_has_row(
        &GameSettings::default().options_text(),
        "msaa"
    ));
    // Chosen: it is saved and comes back as the same level.
    let mut s = GameSettings::default();
    s.video.anti_aliasing = Some(4);
    let text = s.options_text();
    assert!(text.contains("msaa = \"16x\""));
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.video.anti_aliasing, Some(4));
    assert_eq!(back, s);
}

#[test]
fn the_anti_aliasing_row_lists_only_what_the_device_can_do() {
    use super::{AA_FXAA_LEVEL, aa_level_bits, aa_word, aa_words};
    // A phone that multisamples 4 and 8 only: no 2x, no 16x, FXAA always.
    let bits = aa_level_bits(&[4, 8]);
    assert_eq!(aa_words(bits), ["off", "4x", "8x", "FXAA"]);
    // A level the device lacks shows as the nearest lower one, as the renderer lowers it; off is the floor.
    assert_eq!(aa_word(1, bits), "off");
    assert_eq!(aa_word(2, bits), "4x");
    assert_eq!(aa_word(4, bits), "8x");
    assert_eq!(aa_word(AA_FXAA_LEVEL, bits), "FXAA");
    // No multisampling at all.
    assert_eq!(aa_words(aa_level_bits(&[])), ["off", "FXAA"]);
    assert_eq!(aa_word(2, aa_level_bits(&[])), "off");
    // A device with everything lists every word; a number the table lacks reads as the last.
    assert_eq!(aa_words(aa_level_bits(&[2, 4, 8, 16])).len(), 6);
    assert_eq!(aa_word(200, aa_level_bits(&[2, 4, 8, 16])), "FXAA");
    // FXAA is a choice that is saved and comes back.
    let mut s = GameSettings::default();
    s.video.anti_aliasing = Some(AA_FXAA_LEVEL);
    let text = s.options_text();
    assert!(text.contains("msaa = \"FXAA\""), "{text}");
    assert_eq!(GameSettings::default().with_options_text(&text), s);
}

#[test]
fn an_options_file_from_before_the_graphics_anti_aliasing_row_still_loads() {
    // The old Graphics-tab row is gone: its line is skipped, and the rest of the file is read as before.
    let text = "anti_aliasing = \"fxaa\"\nmsaa = \"8x\"\nbloom = \"off\"\n";
    let back = GameSettings::default().with_options_text(text);
    assert_eq!(back.video.anti_aliasing, Some(3));
    assert!(!back.quality.bloom);
    assert_eq!(back.quality.get("anti_aliasing"), None);
    assert!(
        options_text_has_quality(text),
        "bloom is still a graphics setting"
    );
    assert!(!options_text_has_quality("anti_aliasing = \"fxaa\"\n"));
}

#[test]
fn the_crosshair_rows_are_on_the_gameplay_tab_and_read_back() {
    let mut screen = build_screen(&everything_different(), &[], 15.0).unwrap();
    assert_eq!(
        screen.row("crosshair_picture").unwrap().label,
        "Crosshair picture"
    );
    assert_eq!(screen.applied("crosshair_picture"), Some("12"));
    assert_eq!(screen.applied("crosshair_color"), Some("yellow"));
    assert_eq!(screen.applied("crosshair_size"), Some("1.25"));
    assert_eq!(
        applied_settings(&screen).unwrap().crosshair,
        everything_different().crosshair
    );
    // A pick on the screen reaches the settings once applied.
    screen.set_text("crosshair_color", "red").unwrap();
    screen.apply(0.0).unwrap();
    assert_eq!(applied_settings(&screen).unwrap().crosshair.color, Some(1));
}

#[test]
fn an_unchosen_crosshair_stays_out_of_the_options_text_and_a_chosen_default_stays_in() {
    let none = GameSettings::default();
    assert_eq!(none.crosshair, CrosshairSettings::default());
    assert!(!none.options_text().contains("crosshair"));
    assert_eq!(
        GameSettings::default().with_options_text(&none.options_text()),
        none
    );
    // The first picture, white, the slider's default: chosen all the same, and kept over a restart.
    let mine = GameSettings {
        crosshair: CrosshairSettings {
            picture: Some(0),
            color: Some(0),
            size: Some(DEFAULT_CROSSHAIR_SIZE),
        },
        ..GameSettings::default()
    };
    let text = mine.options_text();
    assert!(text.contains("crosshair_picture = \"1\""), "{text}");
    assert_eq!(GameSettings::default().with_options_text(&text), mine);
    // A hand-edited line the row refuses is ignored.
    let got = GameSettings::default().with_options_text(
        "crosshair_picture = \"99\"\ncrosshair_color = \"plaid\"\ncrosshair_size = \"9\"\n",
    );
    assert_eq!(got.crosshair, CrosshairSettings::default());
}

// ------------------------------------------------------------------ T10-092: the hub and the network page

#[test]
fn the_hub_has_the_originals_four_links_and_a_page_for_every_tab() {
    let screen = default_screen();
    let hub = options_hub(&screen).unwrap();
    let title = |page: usize| hub.pages[page].title.as_str();
    // the order the links stand in on the original's screen
    let entries: Vec<&str> = hub.entries.iter().map(|&p| title(p)).collect();
    assert_eq!(
        entries,
        [
            "GAME OPTIONS",
            "VIDEO OPTIONS",
            "AUDIO OPTIONS",
            "NETWORK OPTIONS"
        ]
    );
    // every tab is a page once, so every row can be reached, and the pages that open from another say so
    let mut tabs: Vec<usize> = hub.pages.iter().map(|p| p.tab).collect();
    tabs.sort_unstable();
    assert_eq!(tabs, (0..screen.tab_names().len()).collect::<Vec<_>>());
    let opens =
        |page: usize| -> Vec<&str> { hub.pages[page].links.iter().map(|&l| title(l)).collect() };
    assert_eq!(opens(0), ["ADVANCED VIDEO OPTIONS"]);
    assert_eq!(opens(3), ["CONTROLS", "ACCESSIBILITY"]);
    let tab_of = |page: &str| {
        let p = hub.pages.iter().find(|p| p.title == page).unwrap();
        screen.tab_names()[p.tab]
    };
    assert_eq!(tab_of("ADVANCED VIDEO OPTIONS"), "Graphics");
    assert_eq!(tab_of("GAME OPTIONS"), "Gameplay");
}

#[test]
fn a_screen_without_a_tab_has_no_hub() {
    let screen = build_screen_without(&GameSettings::default(), &SIZES, 15.0, &[]).unwrap();
    assert!(options_hub(&screen).is_ok());
    let lone = SettingsScreen::new(
        vec![TabSpec::new(
            "Video",
            vec![RowSpec::new(
                "vsync",
                "Vertical sync",
                RowKind::Toggle,
                "on",
            )],
        )],
        15.0,
    )
    .unwrap();
    assert!(options_hub(&lone).unwrap_err().contains("Graphics"));
}

#[test]
fn the_pages_list_their_rows_in_the_originals_order() {
    let screen = default_screen();
    let ids =
        |tab: usize| -> Vec<String> { screen.rows_in(tab).iter().map(|r| r.id.clone()).collect() };
    // video: display mode, resolution, anti-aliasing (its page starts so), then what the original has no row for
    assert_eq!(&ids(0)[..3], ["window_mode", "resolution", "msaa"]);
    // audio: master, effects, music
    assert_eq!(
        &ids(2)[..3],
        ["master_volume", "sfx_volume", "music_volume"]
    );
    // network: the connection type, then the downstream and the upstream limit
    assert_eq!(ids(6), ["connection_type", "max_bps_down", "max_bps_up"]);
}

#[test]
fn the_network_page_has_the_originals_presets_ranges_and_defaults() {
    let defaults = NetworkSettings::default();
    assert_eq!(CONNECTION_WORDS[defaults.connection], "Cable/ADSL");
    assert_eq!(defaults.limits(), (7_500, 100_000));
    assert_eq!(
        (defaults.max_up_bps, defaults.max_down_bps),
        (7_500, 100_000)
    );
    let screen = default_screen();
    let row = |id: &str| screen.row(id).unwrap().kind.clone();
    assert_eq!(
        row("max_bps_up"),
        RowKind::Count {
            min: 2_000,
            max: 10_000,
            step: 500
        }
    );
    assert_eq!(
        row("max_bps_down"),
        RowKind::Count {
            min: 10_000,
            max: 200_000,
            step: 5_000
        }
    );
    let RowKind::Choice(words) = row("connection_type") else {
        panic!("a choice");
    };
    assert_eq!(words, ["56k modem", "ISDN", "Cable/ADSL", "Custom"]);
    // a preset's limits are the preset's, the custom type's are the two chosen
    for (connection, preset) in CONNECTION_PRESETS.iter().enumerate() {
        let n = NetworkSettings {
            connection,
            max_up_bps: 2_000,
            max_down_bps: 10_000,
        };
        assert_eq!(n.limits(), *preset);
    }
    let custom = NetworkSettings {
        connection: 3,
        max_up_bps: 6_000,
        max_down_bps: 80_000,
    };
    assert_eq!(custom.limits(), (6_000, 80_000));
}

#[test]
fn the_network_options_survive_the_options_file_and_an_older_file_has_the_defaults() {
    let game = GameSettings {
        network: NetworkSettings {
            connection: 3,
            max_up_bps: 6_500,
            max_down_bps: 85_000,
        },
        ..GameSettings::default()
    };
    let text = game.options_text();
    for line in [
        "connection_type = \"Custom\"",
        "max_bps_down = \"85000\"",
        "max_bps_up = \"6500\"",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.network, game.network);
    // a file written before the network page existed has no such line: the defaults stay
    let older: String = text
        .lines()
        .filter(|l| !l.starts_with("connection_type") && !l.starts_with("max_bps"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert_eq!(
        GameSettings::default().with_options_text(&older).network,
        NetworkSettings::default()
    );
    // a value out of the row's range is refused and the default stays
    let wild = "connection_type = \"Custom\"\nmax_bps_up = \"1\"\nmax_bps_down = \"nine\"\n";
    let n = GameSettings::default().with_options_text(wild).network;
    // the limits left are a preset's pair, so the row shows that type, as the original's box does
    assert_eq!(n.connection, DEFAULT_CONNECTION);
    assert_eq!((n.max_up_bps, n.max_down_bps), (7_500, 100_000));
}

#[test]
fn the_display_rows_are_the_originals_sliders_and_start_on_the_shipped_values() {
    let screen = default_screen();
    for id in ["gamma", "brightness", "contrast"] {
        let row = screen.row(id).unwrap();
        assert_eq!(
            row.kind,
            RowKind::Count {
                min: 0,
                max: 100,
                step: 2
            },
            "{id}"
        );
        assert_eq!(row.default, "50");
        assert_eq!(screen.applied(id), Some("50"));
    }
    // Gamma on the video page, brightness and contrast on the advanced one.
    assert_eq!(section_of("gamma"), Some(Section::Video));
    assert_eq!(section_of("brightness"), Some(Section::Graphics));
    assert_eq!(section_of("contrast"), Some(Section::Graphics));
    // A slider position is the original's value: gamma 0.5 to 1.5, brightness -0.5 to 0.5, contrast 0 to 2.
    let at = |gamma: u32, brightness: u32, contrast: u32| {
        let mut screen = default_screen();
        screen.set_text("gamma", &gamma.to_string()).unwrap();
        screen
            .set_text("brightness", &brightness.to_string())
            .unwrap();
        screen.set_text("contrast", &contrast.to_string()).unwrap();
        screen.apply(0.0).unwrap();
        applied_settings(&screen).unwrap().display
    };
    assert_eq!(at(50, 50, 50), DisplaySettings::default());
    assert_eq!(
        at(0, 0, 0),
        DisplaySettings {
            gamma: 0.5,
            brightness: -0.5,
            contrast: 0.0
        }
    );
    assert_eq!(
        at(100, 100, 100),
        DisplaySettings {
            gamma: 1.5,
            brightness: 0.5,
            contrast: 2.0
        }
    );
    assert_eq!(
        DisplaySettings::gamma_slider(DisplaySettings::gamma_of(80)),
        80
    );
    assert_eq!(DisplaySettings::brightness_slider(-0.2), 30);
    assert_eq!(DisplaySettings::contrast_slider(1.5), 75);
}

#[test]
fn the_display_values_are_saved_and_an_older_options_file_loads_the_shipped_ones() {
    let mut mine = GameSettings::default();
    mine.display.gamma = DisplaySettings::gamma_of(70);
    mine.display.contrast = 0.5;
    let text = mine.options_text();
    assert!(text.contains("gamma = \"70\""), "{text}");
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.display, mine.display);
    // A file from before the rows has no such lines.
    let old = "fov = \"90\"\nvsync = \"off\"\n";
    assert_eq!(
        GameSettings::default().with_options_text(old).display,
        DisplaySettings::default()
    );
    // A hand-edited value outside the slider is refused, the row keeps the shipped value.
    let wild = "gamma = \"900\"\nbrightness = \"x\"\n";
    assert_eq!(
        GameSettings::default().with_options_text(wild).display,
        DisplaySettings::default()
    );
}

#[test]
fn the_controller_dead_zone_starts_at_the_originals_slider_default_and_is_saved() {
    // The original's slider starts at 50 of 100.
    assert_eq!(GameplaySettings::default().controller_dead_zone, 0.5);
    let screen = default_screen();
    let row = screen.row("controller_dead_zone").unwrap();
    assert_eq!(row.label, "Controller dead zone");
    assert_eq!(screen.applied("controller_dead_zone"), Some("0.5"));
    // An options file written before the row existed leaves the default.
    let old = GameSettings::default().with_options_text("mouse_sensitivity = \"2\"\n");
    assert_eq!(old.gameplay.controller_dead_zone, 0.5);
    // A chosen value is written and read back; a value outside the slider is refused (the row keeps its default).
    let mut chosen = GameSettings::default();
    chosen.gameplay.controller_dead_zone = 0.25;
    let text = chosen.options_text();
    assert!(text.contains("controller_dead_zone = \"0.25\""), "{text}");
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.gameplay.controller_dead_zone, 0.25);
    let bad = GameSettings::default().with_options_text("controller_dead_zone = \"7\"\n");
    assert_eq!(bad.gameplay.controller_dead_zone, 0.5);
}

#[test]
fn the_movie_volume_is_a_row_after_the_music_that_is_saved_and_read_back() {
    let screen = build_screen(&GameSettings::default(), &[(1280, 720)], 15.0).unwrap();
    let audio = screen
        .tab_names()
        .iter()
        .position(|t| *t == Section::Audio.title())
        .unwrap();
    let ids: Vec<&str> = screen
        .rows_in(audio)
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        ids[..4],
        [
            "master_volume",
            "sfx_volume",
            "music_volume",
            "movie_volume"
        ]
    );
    let mut s = GameSettings::default();
    s.audio.movie = 0.3;
    let text = s.options_text();
    assert!(text.contains("movie_volume = \"0.3\""), "{text}");
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.audio.movie, 0.3);
    // An options file from before the row has none: the default stays.
    let old = GameSettings::default().with_options_text("voice_volume = \"0.5\"\n");
    assert_eq!(old.audio.movie, DEFAULT_MOVIE_VOLUME);
    assert_eq!(old.audio.voice, 0.5);
}

#[test]
fn the_sprinting_and_maximum_fps_rows_start_on_and_without_a_limit() {
    let mut screen = default_screen();
    assert_eq!(screen.row("sprinting").unwrap().default, "on");
    assert_eq!(screen.row("combo_weapons").unwrap().default, "on");
    assert_eq!(screen.row("max_fps").unwrap().default, "no limit");
    for want in ["30", "60", "90", "120", "144", "240", "no limit"] {
        screen.set_text("max_fps", want).unwrap();
        assert_eq!(
            pending_settings(&screen).unwrap().video.max_fps,
            want.parse().unwrap_or(0)
        );
    }
    assert!(screen.set_text("max_fps", "75").is_err());
    screen.set_text("sprinting", "off").unwrap();
    assert!(!pending_settings(&screen).unwrap().gameplay.sprinting);
}

#[test]
fn a_frame_rate_limit_and_sprinting_are_kept_in_the_options_text_and_an_older_file_has_neither() {
    let mut s = GameSettings::default();
    s.video.max_fps = 90;
    s.gameplay.sprinting = false;
    let text = s.options_text();
    assert!(options_text_has_row(&text, "max_fps"));
    assert!(options_text_has_row(&text, "sprinting"));
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!((back.video.max_fps, back.gameplay.sprinting), (90, false));
    // A file from before the rows keeps the defaults; a limit the row does not list is refused.
    let old = GameSettings::default().with_options_text("fov = \"90\"\nmax_fps = \"75\"\n");
    assert_eq!((old.video.max_fps, old.gameplay.sprinting), (0, true));
    // T10-202: "off" of a version that started with it off is no choice; "on" was one.
    for (head, word, want) in [
        (OPTIONS_HEAD, "off", true),
        (OPTIONS_HEAD, "on", true),
        ("", "off", false),
    ] {
        let old =
            GameSettings::default().with_options_text(&format!("{head}\nsprinting = \"{word}\"\n"));
        assert_eq!(old.gameplay.sprinting, want, "{head} {word}");
    }
}

#[test]
fn the_quality_row_on_the_video_page_sets_the_graphics_rows_and_the_anti_aliasing() {
    let mut screen = default_screen();
    // it stands after the texture size, after the anti-aliasing, as on the original's Video page
    let ids: Vec<String> = screen.rows_in(0).iter().map(|r| r.id.clone()).collect();
    assert_eq!(
        &ids[2..5],
        ["msaa", "texture_detail", "quality_preset"],
        "{ids:?}"
    );
    assert_eq!(screen.pending("quality_preset"), Some("high"));
    for tier in QualityTier::ALL {
        screen.set_text("quality_preset", tier.name()).unwrap();
        let pending = pending_settings(&screen).unwrap();
        assert_eq!(pending.quality, QualitySettings::preset(tier), "{tier:?}");
        // the texture size is one of the graphics rows
        assert_eq!(
            screen.pending("texture_detail"),
            QualitySettings::preset(tier)
                .get("texture_detail")
                .as_deref()
        );
    }
    // the anti-aliasing follows the preset: the lowest has none, the best has 4x
    screen.set_text("quality_preset", "low").unwrap();
    assert_eq!(screen.pending("msaa"), Some("off"));
    screen.set_text("quality_preset", "ultra").unwrap();
    assert_eq!(screen.pending("msaa"), Some("4x"));
    // choosing a preset chooses its anti-aliasing too, also at 4x, the level the row shows before any choice
    assert_eq!(
        pending_settings(&screen).unwrap().video.anti_aliasing,
        Some(2)
    );
    screen.set_text("quality_preset", "medium").unwrap();
    assert_eq!(screen.pending("msaa"), Some("2x"));
    assert_eq!(
        pending_settings(&screen).unwrap().video.anti_aliasing,
        Some(1)
    );
    screen.set_text("quality_preset", "ultra").unwrap();
    // one row off the preset reads `custom`; the Video page's own texture row counts too
    screen.set_text("texture_detail", "half").unwrap();
    assert_eq!(screen.pending("quality_preset"), Some("custom"));
    screen.set_text("texture_detail", "full").unwrap();
    assert_eq!(screen.pending("quality_preset"), Some("ultra"));
    // nothing was applied by choosing
    assert_eq!(applied_settings(&screen).unwrap(), GameSettings::default());
}

#[test]
fn the_quality_row_is_not_saved_but_its_rows_are_and_it_reads_back_as_the_preset() {
    let mut chosen = GameSettings {
        quality: QualitySettings::preset(QualityTier::Low),
        ..GameSettings::default()
    };
    chosen.video.anti_aliasing = Some(0);
    let text = chosen.options_text();
    assert!(!options_text_has_row(&text, "quality_preset"), "{text}");
    assert!(options_text_has_row(&text, "texture_detail"));
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.quality, chosen.quality);
    assert_eq!(back.video.anti_aliasing, Some(0));
    assert_eq!(screen_for(&back).applied("quality_preset"), Some("low"));
    // a hand-written line for the row is ignored
    let back = GameSettings::default().with_options_text("quality_preset = \"low\"\n");
    assert_eq!(back, GameSettings::default());
    // a screen without a graphics row has no quality row (it could not set it) and still builds
    let screen = build_screen_without(&chosen, &SIZES, 15.0, &["bloom"]).unwrap();
    assert!(screen.row("bloom").is_none() && screen.row("quality_preset").is_none());
}

#[test]
fn the_default_settings_button_of_the_video_page_puts_the_quality_back_to_the_default() {
    let mut screen = screen_for(&GameSettings {
        quality: QualitySettings::preset(QualityTier::Low),
        ..GameSettings::default()
    });
    assert_eq!(screen.applied("quality_preset"), Some("low")); // anti-aliasing nobody chose counts as the preset's
    screen.reset_row("quality_preset").unwrap();
    assert_eq!(
        pending_settings(&screen).unwrap().quality,
        QualitySettings::default()
    );
    assert_eq!(screen.pending("quality_preset"), Some("high"));
}

#[test]
fn the_audio_page_has_the_menu_music_and_voice_boxes_after_its_four_sliders() {
    let mut screen = default_screen();
    let ids: Vec<String> = screen.rows_in(2).iter().map(|r| r.id.clone()).collect();
    assert_eq!(
        &ids[..7],
        [
            "master_volume",
            "sfx_volume",
            "music_volume",
            "movie_volume",
            "menu_music",
            "voice_level",
            "sound_count"
        ]
    );
    // on and high as the original starts
    assert_eq!(screen.pending("menu_music"), Some("on"));
    assert_eq!(screen.pending("voice_level"), Some("high"));
    assert_eq!(screen.display_value("voice_level").as_deref(), Some("High"));
    screen.set_text("menu_music", "off").unwrap();
    screen.set_text("voice_level", "low").unwrap();
    // each is one change, applied at once, and neither asks for a confirmation
    let out = screen.apply(0.0).unwrap();
    assert_eq!(out.changes.len(), 2);
    assert_eq!(out.confirm_until, None);
    let audio = applied_settings(&screen).unwrap().audio;
    assert!(!audio.menu_music && !audio.voice_high);
    assert_eq!(audio.voice_attenuation(), VOICE_ATTENUATION_LOW);
    assert_eq!(
        AudioSettings::default().voice_attenuation(),
        VOICE_ATTENUATION_HIGH
    );
    assert_eq!(section_of("menu_music"), Some(Section::Audio));
    assert_eq!(section_of("voice_level"), Some(Section::Audio));
}

#[test]
fn the_game_page_has_the_six_speech_boxes_and_each_reads_back() {
    let mut screen = default_screen();
    let ids: Vec<String> = screen.rows_in(3).iter().map(|r| r.id.clone()).collect();
    assert_eq!(
        &ids[1..7],
        [
            "netricsa_voice",
            "netricsa_subtitles",
            "sam_voice",
            "sam_subtitles",
            "npc_voice",
            "npc_subtitles"
        ]
    );
    for id in &ids[1..7] {
        assert_eq!(screen.pending(id), Some("on"), "{id}");
        assert_eq!(section_of(id), Some(Section::Gameplay));
    }
    screen.set_text("sam_voice", "off").unwrap();
    screen.set_text("npc_subtitles", "off").unwrap();
    screen.apply(0.0).unwrap();
    let speech = applied_settings(&screen).unwrap().speech;
    assert_eq!(
        speech,
        SpeechSettings {
            sam_voice: false,
            npc_subtitles: false,
            ..SpeechSettings::default()
        }
    );
    // each speaker has its own pair
    assert!(!speech.voice_of(Speaker::Player) && speech.subtitles_of(Speaker::Player));
    assert!(speech.voice_of(Speaker::Puppet) && !speech.subtitles_of(Speaker::Puppet));
    assert!(speech.voice_of(Speaker::Netricsa) && speech.subtitles_of(Speaker::Netricsa));
}

#[test]
fn the_audio_and_speech_choices_are_saved_and_an_older_file_has_the_defaults() {
    let mut chosen = GameSettings::default();
    chosen.audio.menu_music = false;
    chosen.audio.voice_high = false;
    chosen.speech.netricsa_subtitles = false;
    chosen.speech.npc_voice = false;
    let text = chosen.options_text();
    for line in [
        "menu_music = \"off\"",
        "voice_level = \"low\"",
        "netricsa_subtitles = \"off\"",
        "npc_voice = \"off\"",
        "sam_voice = \"on\"",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!((back.audio, back.speech), (chosen.audio, chosen.speech));
    // a file from before these rows: everything stays as it was (on, high)
    let old = GameSettings::default().with_options_text("fov = \"90\"\n");
    assert_eq!(old.speech, SpeechSettings::default());
    assert!(old.audio.menu_music && old.audio.voice_high);
    assert_eq!(old.video.fov, 90.0);
}

#[test]
fn every_row_with_a_key_has_the_originals_key_shape_and_pages_translate_by_title() {
    use super::labels::{localize, page_key, row_key};
    let screen = default_screen();
    let mut with_key = 0;
    for tab in 0..screen.tab_names().len() {
        for row in screen.rows_in(tab) {
            if let Some(key) = row_key(&row.id) {
                with_key += 1;
                let parts: Vec<&str> = key.split('.').collect();
                assert_eq!(parts.len(), 3, "{key}");
                assert_eq!(parts[2], "Name", "{key}");
                assert!(parts[1].starts_with(['o', 's', 'i']), "{key}");
            }
        }
    }
    assert!(with_key >= 30, "{with_key} rows have a key");
    // rows of ours that the original has no box for keep their words
    assert_eq!(row_key("fov"), None);
    assert_eq!(row_key("ui_volume"), None);
    // every page the hub names has a key (ours for the pages that open from the game page)
    let mut screen = default_screen();
    let mut hub = options_hub(&screen).unwrap();
    let titled: Vec<String> = hub.pages.iter().map(|p| p.title.clone()).collect();
    assert_eq!(
        titled.iter().filter(|t| page_key(t).is_some()).count(),
        7,
        "{titled:?}"
    );
    // a lookup that upper-cases the English text shows up on every row and every page (rows of ours have a key of ours)
    localize(&mut screen, Some(&mut hub), &|t| {
        t.split_once('=').map_or(t, |(_, e)| e).to_uppercase()
    });
    assert_eq!(screen.row("quality_preset").unwrap().label, "QUALITY");
    assert_eq!(screen.row("fov").unwrap().label, "FIELD OF VIEW");
    assert!(hub.pages.iter().any(|p| p.title == "VIDEO OPTIONS"));
}

#[test]
fn the_rule_rows_start_at_the_originals_defaults() {
    let screen = default_screen();
    let defaults = GameRuleToggles::SINGLE_PLAYER;
    let text = |id: &str| screen.applied(id).unwrap().to_owned();
    assert_eq!(text("rocket_jumping"), "off");
    assert_eq!(text("infinite_ammo"), "off");
    assert_eq!(text("use_lives"), "on");
    assert_eq!(text("max_lives"), defaults.max_lives.to_string());
    assert_eq!(text("enemy_multiplier"), "1", "-1 (not set) reads as 1");
    assert_eq!(text("extra_enemy_strength"), "0");
    assert_eq!(text("friendly_fire"), "off");
    assert_eq!(
        text("enemy_multiplier_per_player"),
        "0",
        "-1 (not set) reads as 0"
    );
    assert_eq!(text("enemy_strength_per_player"), "50");
    // Nothing moved: the settings read back exactly as they were, the "not set" values included.
    let back = applied_settings(&screen).unwrap();
    assert_eq!(back.rules, RulesSettings::default());
    assert_eq!(
        RulesSettings::default().over(GameRuleToggles::default()),
        defaults
    );
}

#[test]
fn the_coop_rule_rows_show_only_when_asked_for() {
    let game = GameSettings::default();
    let alone = build_screen_without(&game, &SIZES, 15.0, &COOP_ONLY_ROWS).unwrap();
    let hosting = build_screen_without(&game, &SIZES, 15.0, &[]).unwrap();
    for id in COOP_ONLY_ROWS {
        assert!(alone.row(id).is_none(), "{id} shows without a host");
        assert!(hosting.row(id).is_some(), "{id} is missing for a host");
    }
    for id in RULE_ROWS.iter().filter(|id| !COOP_ONLY_ROWS.contains(id)) {
        assert!(alone.row(id).is_some(), "{id} must always show");
    }
    // A hidden row keeps its value from the settings in force.
    let mut custom = GameSettings::default();
    custom.rules.friendly_fire = true;
    custom.rules.enemy_strength_per_player = 120;
    let hidden = build_screen_without(&custom, &SIZES, 15.0, &COOP_ONLY_ROWS).unwrap();
    let back = applied_settings_over(&hidden, &custom).unwrap();
    assert_eq!(back.rules, custom.rules);
}

#[test]
fn the_rule_rows_have_a_hint_and_the_coop_ones_say_co_op() {
    let screen = default_screen();
    for id in RULE_ROWS {
        let row = screen.row(id).unwrap();
        assert!(!row.hint.is_empty(), "{id} has no hint");
    }
    for id in COOP_ONLY_ROWS {
        assert!(screen.row(id).unwrap().label.contains("co-op"), "{id}");
    }
}

#[test]
fn editing_the_rule_rows_reaches_the_toggles() {
    let mut screen = default_screen();
    screen.set_text("rocket_jumping", "on").unwrap();
    screen.set_text("use_lives", "off").unwrap();
    screen.set_text("max_lives", "9").unwrap();
    screen.set_text("enemy_multiplier", "4").unwrap();
    screen.set_text("friendly_fire", "on").unwrap();
    assert!(
        screen.set_text("max_lives", "0").is_err(),
        "at least one life"
    );
    assert!(screen.set_text("max_lives", "100").is_err());
    screen.apply(0.0).unwrap();
    let rules = applied_settings(&screen).unwrap().rules;
    let toggles = rules.over(GameRuleToggles {
        sprint_enabled: true,
        use_combo_weapons: true,
        ..GameRuleToggles::SINGLE_PLAYER
    });
    assert!(toggles.rocket_jumping_enabled && toggles.friendly_fire && !toggles.use_lives);
    assert_eq!((toggles.max_lives, toggles.enemy_multiplier), (9, 4));
    assert!(
        toggles.sprint_enabled && toggles.use_combo_weapons,
        "sprinting and combo weapons are not these rules'"
    );
}

#[test]
fn the_rules_round_trip_through_the_options_text() {
    let s = everything_different();
    let text = s.options_text();
    for id in RULE_ROWS {
        assert!(options_text_has_row(&text, id), "{id} is not saved");
    }
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.rules, s.rules);
    // An older file has no rule lines: the defaults.
    let old = GameSettings::default().with_options_text("fov = \"90\"\n");
    assert_eq!(old.rules, RulesSettings::default());
    // A value outside a row is refused and leaves the default.
    let bad =
        GameSettings::default().with_options_text("max_lives = \"0\"\nuse_lives = \"maybe\"\n");
    assert_eq!(bad.rules, RulesSettings::default());
}

/// T09-891: four more boxes of the original's advanced options, each at the value a new profile of it has.
#[test]
fn the_player_s_own_options_start_as_in_the_original_and_an_older_file_has_none() {
    let mut screen = default_screen();
    let want = GameplaySettings {
        auto_weapon_change: AutoChangeWeapon::On,
        view_bobbing: true,
        auto_jump: true,
        flip_fire_buttons: true,
        ..GameplaySettings::default()
    };
    assert_eq!(pending_settings(&screen).unwrap().gameplay, want);
    for (word, rule) in [
        ("off", AutoChangeWeapon::Off),
        ("only if stronger", AutoChangeWeapon::OnlyIfStronger),
        ("on", AutoChangeWeapon::On),
    ] {
        screen.set_text("auto_weapon_change", word).unwrap();
        let g = pending_settings(&screen).unwrap().gameplay;
        assert_eq!(g.auto_weapon_change, rule);
    }
    assert!(screen.set_text("auto_weapon_change", "perhaps").is_err());
    let text = everything_different().options_text();
    let back = GameSettings::default().with_options_text(&text).gameplay;
    assert_eq!(back.auto_weapon_change, AutoChangeWeapon::Off);
    assert!(!back.view_bobbing && !back.auto_jump && !back.flip_fire_buttons);
    // A file of 0.1.1 has no such rows.
    let old = GameSettings::default().with_options_text("auto_aim = \"off\"\n");
    assert!(!old.gameplay.auto_aiming);
    assert_eq!(
        GameplaySettings {
            auto_aiming: true,
            ..old.gameplay
        },
        want
    );
}

#[test]
fn a_value_a_row_cannot_show_stays_until_the_row_moves() {
    let mut base = GameSettings::default();
    base.rules.enemy_multiplier = 0;
    base.rules.enemy_multiplier_per_player = 900;
    let screen = screen_for(&base);
    assert_eq!(screen.applied("enemy_multiplier_per_player"), Some("500"));
    assert_eq!(
        applied_settings_over(&screen, &base).unwrap().rules,
        base.rules
    );
}

#[test]
fn the_auto_aim_and_third_person_rows_start_on_and_off_and_are_kept_in_the_options_text() {
    let mut screen = default_screen();
    assert_eq!(screen.row("auto_aim").unwrap().default, "on");
    assert_eq!(screen.row("prefers_third_person").unwrap().default, "off");
    screen.set_text("auto_aim", "off").unwrap();
    screen.set_text("prefers_third_person", "on").unwrap();
    let g = pending_settings(&screen).unwrap().gameplay;
    assert!(!g.auto_aiming && g.prefers_third_person);
    let mut s = GameSettings::default();
    s.gameplay.auto_aiming = false;
    s.gameplay.prefers_third_person = true;
    let text = s.options_text();
    let back = GameSettings::default().with_options_text(&text);
    assert!(!back.gameplay.auto_aiming && back.gameplay.prefers_third_person);
    // A file from before the rows keeps the defaults.
    let old = GameSettings::default().with_options_text("fov = \"90\"\n");
    assert!(old.gameplay.auto_aiming && !old.gameplay.prefers_third_person);
}

#[test]
fn the_sound_count_and_the_crumbs_level_are_chosen_saved_and_default_as_before() {
    let mut screen = screen_for(&GameSettings::default());
    assert_eq!(screen.pending("sound_count"), Some("25"));
    assert_eq!(screen.pending("crumbs"), Some("as installed"));
    for count in SOUND_COUNT_WORDS {
        screen.set_text("sound_count", count).unwrap();
        let chosen = pending_settings(&screen).unwrap();
        assert_eq!(chosen.audio.max_sounds.to_string(), count);
    }
    for (level, word) in CRUMB_WORDS.iter().enumerate().skip(1) {
        screen.set_text("crumbs", word).unwrap();
        let chosen = pending_settings(&screen).unwrap();
        assert_eq!(chosen.video.crumbs.map(usize::from), Some(level - 1));
        let back = GameSettings::default().with_options_text(&chosen.options_text());
        assert_eq!(
            (back.audio, back.video.crumbs),
            (chosen.audio, chosen.video.crumbs)
        );
    }
    assert!(screen.set_text("sound_count", "40").is_err());
    // A file saved before these rows.
    let old = GameSettings::default().with_options_text("fov = \"90\"\n");
    assert_eq!(
        (old.audio.max_sounds, old.video.crumbs),
        (DEFAULT_MAX_SOUNDS, None)
    );
    assert_eq!(section_of("sound_count"), Some(Section::Audio));
    assert_eq!(section_of("crumbs"), Some(Section::Video));
}

/// T09-291: the puppet radar is off unless chosen (also for a file from before the row), and a chosen place is kept.
#[test]
fn the_puppet_radar_row_starts_off_and_is_kept_in_the_options_text() {
    use crate::radar::RadarPlace;
    let mut screen = default_screen();
    assert_eq!(screen.row("puppet_radar").unwrap().default, "off");
    screen.set_text("puppet_radar", "center bottom").unwrap();
    assert_eq!(
        pending_settings(&screen).unwrap().gameplay.puppet_radar,
        RadarPlace::CenterBottom
    );
    let mut s = GameSettings::default();
    assert_eq!(s.gameplay.puppet_radar, RadarPlace::Off);
    s.gameplay.puppet_radar = RadarPlace::LeftMiddle;
    let back = GameSettings::default().with_options_text(&s.options_text());
    assert_eq!(back.gameplay.puppet_radar, RadarPlace::LeftMiddle);
    let old = GameSettings::default().with_options_text("fov = \"90\"\n");
    assert_eq!(old.gameplay.puppet_radar, RadarPlace::Off);
}

#[test]
fn the_language_is_saved_and_kept_even_when_no_folder_offers_it() {
    let chosen = GameSettings {
        language: "deu".to_owned(),
        ..GameSettings::default()
    };
    let text = chosen.options_text();
    assert!(text.contains("language = \"deu\""), "{text}");
    assert_eq!(
        GameSettings::default().with_options_text(&text).language,
        "deu"
    );
    assert_eq!(
        chosen
            .clone()
            .with_options_text("language = \"auto\"")
            .language,
        ""
    );
    assert_eq!(
        chosen.with_options_text("language = \"../x\"").language,
        "deu"
    );
}

#[test]
fn the_language_row_offers_the_folders_of_the_install() {
    let mut screen = build_screen(&GameSettings::default(), &[], 15.0).unwrap();
    let words = language_words(&["deu".to_owned()], "");
    assert_eq!(words, ["auto", "english", "deu"]);
    assert!(screen.set_choices(LANGUAGE_ROW, words));
    screen.set_text(LANGUAGE_ROW, "deu").unwrap();
    assert_eq!(pending_settings(&screen).unwrap().language, "deu");
    assert!(!screen.set_choices(LANGUAGE_ROW, vec!["english".to_owned()]));
}

#[test]
fn the_output_device_is_chosen_saved_and_kept_while_it_is_unplugged() {
    let devices = ["Headphones (USB_Audio)".to_owned()];
    let mut screen = screen_for(&GameSettings::default());
    assert_eq!(screen.pending(OUTPUT_DEVICE_ROW), Some("System default"));
    let words = output_device_words(&devices, None);
    assert_eq!(words, ["System default", "Headphones (USB_Audio)"]);
    assert!(screen.set_choices(OUTPUT_DEVICE_ROW, words));
    screen.set_text(OUTPUT_DEVICE_ROW, &devices[0]).unwrap();
    // A device's name is shown as the system spells it.
    assert_eq!(
        screen.display_value(OUTPUT_DEVICE_ROW).as_deref(),
        Some("Headphones (USB_Audio)")
    );
    let chosen = pending_settings(&screen).unwrap();
    assert_eq!(chosen.output_device.as_deref(), Some(devices[0].as_str()));
    // The file keeps it, and a start without the device neither refuses nor forgets it.
    let text = chosen.options_text();
    let loaded = GameSettings::default().with_options_text(&text);
    assert_eq!(loaded.output_device, chosen.output_device);
    assert!(
        loaded
            .options_text()
            .contains("output_device = \"Headphones")
    );
    assert_eq!(
        screen_for(&loaded).pending(OUTPUT_DEVICE_ROW),
        Some("Headphones (USB_Audio)")
    );
    assert_eq!(
        output_device_words(&[], loaded.output_device.as_deref()),
        ["System default", "Headphones (USB_Audio)"]
    );
    assert!(
        !GameSettings::default()
            .options_text()
            .contains("output_device")
    );
    // Words without the value the row holds are refused.
    let mut screen = screen_for(&loaded);
    assert!(!screen.set_choices(OUTPUT_DEVICE_ROW, output_device_words(&[], None)));
}

#[test]
fn anti_aliasing_nobody_chose_counts_as_the_preset_and_is_not_saved() {
    let low = GameSettings {
        quality: QualitySettings::preset(QualityTier::Low),
        ..GameSettings::default()
    };
    assert_eq!(low.video.anti_aliasing, None);
    let screen = screen_for(&low);
    assert_eq!(screen.applied("quality_preset"), Some("low"));
    let back = applied_settings_over(&screen, &low).unwrap();
    assert_eq!(back.video.anti_aliasing, None);
}

#[test]
fn a_capped_preset_keeps_the_cap_and_still_reads_as_the_preset() {
    let mut screen = default_screen();
    screen.cap_presets("render_scale", 0.75);
    screen.set_text("quality_preset", "ultra").unwrap();
    assert_eq!(
        pending_settings(&screen).unwrap().quality.render_scale,
        0.75
    );
    assert_eq!(screen.pending("quality_preset"), Some("ultra"));
}

/// T03-129: a phone starts at 60 frames a second, and *Reset to defaults* returns there.
#[test]
fn a_row_can_be_given_another_default() {
    let mut screen = default_screen();
    screen.set_default("max_fps", "60");
    screen.set_default("max_fps", "75");
    screen.set_default("no such row", "60");
    assert_eq!(screen.pending("max_fps"), Some("no limit"), "not chosen");
    screen.reset_row("max_fps").unwrap();
    assert_eq!(pending_settings(&screen).unwrap().video.max_fps, 60);
}

#[test]
fn the_radar_offset_is_a_row_that_is_saved() {
    let mut screen = default_screen();
    screen.set_text("puppet_radar_offset", "-35").unwrap();
    let chosen = pending_settings(&screen).unwrap();
    assert_eq!(chosen.gameplay.puppet_radar_offset, -35);
    let back = GameSettings::default().with_options_text(&chosen.options_text());
    assert_eq!(back.gameplay.puppet_radar_offset, -35);
}

#[test]
fn the_choice_words_and_buttons_go_through_the_text_tables() {
    let mut screen = default_screen();
    let mut hub = options_hub(&screen).unwrap();
    labels::localize(&mut screen, Some(&mut hub), &|t| {
        let key = t.split_once('=').unwrap().0;
        match key {
            "VideoOptions.opslDisplayMode.Option01" => "Fenster".to_owned(),
            "VideoOptions.btnDefaultSettings.Name" => "STANDARD".to_owned(),
            _ => t.split_once('=').unwrap().1.to_owned(),
        }
    });
    screen.set_text("window_mode", "windowed").unwrap();
    assert_eq!(
        screen.display_value("window_mode").as_deref(),
        Some("Fenster")
    );
    assert_eq!(screen.pending("window_mode"), Some("windowed"));
    assert_eq!(hub.buttons.defaults, "STANDARD");
    assert_eq!(hub.buttons.apply, "APPLY");
}

#[test]
fn a_word_has_the_originals_option_key_where_its_box_says_the_same() {
    let key = |id, word, shown| labels::word_key(id, word, shown);
    assert_eq!(
        key("puppet_radar", "left middle", "Left middle").as_deref(),
        Some("GameOptions.opslShowPuppetRadar.Option05")
    );
    assert_eq!(
        key("sam_voice", "off", "Off").as_deref(),
        Some("GameOptions.opslSamVoice.Option01")
    );
    assert_eq!(
        key("shadows", "low", "Low").as_deref(),
        Some("SS2RSOptions.Row.shadows.Low")
    );
    assert_eq!(
        key("shadows", "off", "Off").as_deref(),
        Some("SS2RSOptions.Word.Off")
    );
    assert_eq!(key("resolution", "1920x1080", "1920x1080"), None);
    assert_eq!(key("language", "deu", "Deutsch"), None);
}

#[test]
fn default_settings_keeps_the_cap_and_chooses_no_anti_aliasing() {
    let mut screen = default_screen();
    screen.cap_presets("render_scale", 0.75);
    screen.set_text("quality_preset", "low").unwrap();
    screen.reset_row("quality_preset").unwrap();
    assert_eq!(screen.pending("quality_preset"), Some("high"));
    assert_eq!(
        pending_settings(&screen).unwrap().quality.render_scale,
        0.75
    );
    let mut untouched = default_screen();
    untouched.reset_row("quality_preset").unwrap();
    untouched.reset_row("msaa").unwrap();
    assert_eq!(
        pending_settings(&untouched).unwrap().video.anti_aliasing,
        None
    );
}

#[test]
fn a_hidden_anti_aliasing_row_keeps_the_level_nobody_chose() {
    let base = GameSettings::default();
    let screen = build_screen_without(&base, &SIZES, 15.0, &["msaa"]).unwrap();
    let back = applied_settings_over(&screen, &base).unwrap();
    assert_eq!(back.video.anti_aliasing, None);
}

#[test]
fn the_debris_row_keeps_the_number_of_pieces() {
    let mut screen = default_screen();
    assert_eq!(screen.row("debris").unwrap().default, "20");
    for (word, want) in [("off", 0), ("40", 40)] {
        screen.set_text("debris", word).unwrap();
        assert_eq!(pending_settings(&screen).unwrap().video.max_debris, want);
    }
    assert!(screen.set_text("debris", "256").is_err());
    let mut s = GameSettings::default();
    s.video.max_debris = 0;
    let text = s.options_text();
    assert!(options_text_has_row(&text, "debris"));
    assert_eq!(
        GameSettings::default()
            .with_options_text(&text)
            .video
            .max_debris,
        0
    );
}

#[test]
fn the_pads_rows_stand_on_a_controller_page_behind_the_controls() {
    let row = |id: &str| RowSpec::new(id, "Jump", RowKind::Key, "");
    let screen = build_screen_with_keys(
        &GameSettings::default(),
        &[],
        15.0,
        &[],
        vec![row("key_jump"), row("key_pad_jump")],
    )
    .expect("a screen");
    let tabs = screen.tab_names();
    assert_eq!(tabs.last(), Some(&CONTROLLER_TAB));
    let ids =
        |tab: usize| -> Vec<&str> { screen.rows_in(tab).iter().map(|r| r.id.as_str()).collect() };
    assert_eq!(
        ids(tabs.len() - 1),
        ["controller_dead_zone", "key_pad_jump"]
    );
    assert!(ids(4).contains(&"key_jump"));
    assert!(!ids(4).contains(&"controller_dead_zone"));
    assert_eq!(section_of("key_pad_jump"), Some(Section::Controls));

    let hub = options_hub(&screen).expect("a hub");
    let page = |title: &str| hub.pages.iter().position(|p| p.title == title).unwrap();
    assert_eq!(hub.pages[page("CONTROLS")].links, [page("CONTROLLER")]);
    assert_eq!(hub.pages[page("CONTROLLER")].tab, tabs.len() - 1);
}

/// T10-012b: the connection type sets the two limits, an edited limit makes it Custom, and stepping passes Custom by.
#[test]
fn the_connection_limits_follow_the_connection_type() {
    let mut current = GameSettings::default();
    current.network.connection = 1;
    let mut screen = build_screen(&current, &SIZES, 15.0).unwrap();
    assert_eq!(screen.pending("max_bps_down"), Some("65536"));
    assert_eq!(screen.pending("max_bps_up"), Some("5000"));
    screen.set_text("connection_type", "56k modem").unwrap();
    assert_eq!(screen.pending("max_bps_down"), Some("12000"));
    assert_eq!(screen.pending("max_bps_up"), Some("3000"));
    screen.set_text("max_bps_up", "3500").unwrap();
    assert_eq!(screen.pending("connection_type"), Some("Custom"));
    screen.set_text("connection_type", "Cable/ADSL").unwrap();
    screen.step("connection_type", Step::Increase).unwrap();
    assert_eq!(screen.pending("connection_type"), Some("56k modem"));
    screen.step("connection_type", Step::Decrease).unwrap();
    assert_eq!(screen.pending("connection_type"), Some("Cable/ADSL"));
    // a file written with a type and the limits of another keeps its type
    let old = "connection_type = \"ISDN\"\nmax_bps_down = \"100000\"\nmax_bps_up = \"7500\"\n";
    let n = GameSettings::default().with_options_text(old).network;
    assert_eq!((n.connection, n.limits()), (1, (5_000, 65_536)));
}

/// T10-163: the original's integer boxes wrap from one end to the other, its sliders stop.
#[test]
fn a_number_box_wraps_at_its_ends() {
    let mut screen = build_screen(&GameSettings::default(), &SIZES, 15.0).unwrap();
    for (id, low, high) in [
        ("max_bps_up", "2000", "10000"),
        ("max_bps_down", "10000", "200000"),
        ("puppet_radar_offset", "-200", "200"),
    ] {
        screen.set_text(id, high).unwrap();
        assert_eq!(screen.step(id, Step::Increase).unwrap(), low, "{id}");
        assert_eq!(screen.step(id, Step::Decrease).unwrap(), high, "{id}");
    }
    screen.set_text("gamma", "100").unwrap();
    assert_eq!(screen.step("gamma", Step::Increase).unwrap(), "100");
}

/// T10-164: the "enemy max multiplier" has no row, and the single player set-up chooses it: the options file
/// keeps it, and the largest multiplier of the original's box (11X) comes back whole.
#[test]
fn the_multipliers_of_the_single_player_set_up_are_kept() {
    let mut s = GameSettings::default();
    assert!(!options_text_has_row(
        &s.options_text(),
        "enemy_max_multiplier"
    ));
    s.rules.enemy_max_multiplier = 300;
    s.rules.enemy_multiplier = 11;
    let back = GameSettings::default().with_options_text(&s.options_text());
    assert_eq!(back.rules.enemy_max_multiplier, 300);
    assert_eq!(back.rules.enemy_multiplier, 11);
}

/// T10-164: the level started last is kept with the profile's options.
#[test]
fn the_last_level_is_kept() {
    let mut s = GameSettings::default();
    assert!(!options_text_has_row(&s.options_text(), "last_level"));
    s.last_level = "1_2_village".to_string();
    let back = GameSettings::default().with_options_text(&s.options_text());
    assert_eq!(back.last_level, "1_2_village");
    // A change on the options screen does not lose it.
    let read = applied_settings_over(&screen_for(&s), &s).expect("the screen reads");
    assert_eq!(read.last_level, "1_2_village");
}

/// T10-168: a row nothing reads is left off the screen without costing the quality row, and its value is neither lost nor changed by a preset.
#[test]
fn the_rows_nothing_reads_are_left_off_and_the_quality_row_stays() {
    let mut base = GameSettings::default();
    base.quality.max_decals = 123;
    base.network = NetworkSettings {
        connection: 0,
        max_up_bps: 3_000,
        max_down_bps: 12_000,
    };
    // as the app builds it: the Network page keeps the co-op rows of the host
    let host_row = RowSpec::new("player_name", "Player name", RowKind::Toggle, "off");
    let mut screen = build_screen_with_all_rows(
        &base,
        &SIZES,
        15.0,
        &UNUSED_ROWS,
        Vec::new(),
        Vec::new(),
        vec![host_row],
    )
    .unwrap();
    for id in UNUSED_ROWS {
        assert!(screen.row(id).is_none(), "{id}");
    }
    assert!(
        screen.row(QUALITY_PRESET_ROW).is_some(),
        "the quality row stays"
    );
    // a preset sets what is there and leaves what is not
    for tier in QualityTier::ALL {
        screen.set_text(QUALITY_PRESET_ROW, tier.name()).unwrap();
        let mut want = QualitySettings::preset(tier);
        want.max_decals = 123;
        let got = pending_settings_over(&screen, &base).unwrap();
        assert_eq!(got.quality, want, "{tier:?}");
        assert_eq!(got.network, base.network);
    }
    // and one row off the preset still reads custom, then the preset again
    screen.set_text("shadows", "off").unwrap();
    assert_eq!(screen.pending(QUALITY_PRESET_ROW), Some("custom"));
    // the file keeps the values of the rows that are off the screen
    let text = base.options_text();
    assert!(text.contains("max_decals = \"123\""), "{text}");
    assert_eq!(GameSettings::default().with_options_text(&text), base);
    // a row that something reads is still not left out by this: the old rule holds for it
    let without_bloom = build_screen_without(&base, &SIZES, 15.0, &["bloom"]).unwrap();
    assert!(without_bloom.row(QUALITY_PRESET_ROW).is_none());
}

#[test]
fn the_monitor_of_a_fullscreen_window_is_kept_in_the_options_text_and_is_no_row() {
    let mut game = GameSettings::default();
    assert!(
        !game.options_text().contains("monitor"),
        "the primary is no line"
    );
    game.video.monitor = "DELL U2415".to_owned();
    let text = game.options_text();
    assert!(text.contains("monitor = \"DELL U2415\""), "{text}");
    let back = GameSettings::default().with_options_text(&text);
    assert_eq!(back.video.monitor, "DELL U2415");
    // the start asks for it by name; a change in the menu asks for where the window is
    assert_eq!(
        back.video.display_request().monitor.as_deref(),
        Some("DELL U2415")
    );
    assert_eq!(back.video.display_request_here().monitor, None);
    // an older file has no line: the primary
    let old = GameSettings::default().with_options_text("vsync = \"on\"\n");
    assert_eq!(old.video.monitor, "");
    assert_eq!(old.video.display_request().monitor, None);
    // what the screen reads back does not lose it
    let screen = screen_for(&back);
    assert_eq!(applied_settings_over(&screen, &back).unwrap(), back);
    // a name that would break the line is not written
    game.video.monitor = "a\"b".to_owned();
    assert!(!game.options_text().contains("monitor"));
}

#[test]
fn the_resolution_row_asks_nothing_in_borderless_and_says_why() {
    let mut screen = default_screen();
    let row = screen.row("resolution").unwrap();
    assert!(!row.hint.is_empty());
    assert!(screen.is_risky("resolution"));
    screen.set_text("window_mode", "borderless").unwrap();
    assert!(!screen.is_risky("resolution"), "nothing uses it there");
    assert!(screen.is_risky("window_mode"));
    screen.set_text("window_mode", "exclusive").unwrap();
    assert!(screen.is_risky("resolution"));
}

#[test]
fn a_rule_reads_back_as_the_options_file_spells_it() {
    let game = GameSettings::default()
        .with_rule("infinite_ammo", "on")
        .unwrap();
    assert_eq!(game.rule_text("infinite_ammo").as_deref(), Some("on"));
    assert_eq!(
        GameSettings::default()
            .rule_text("infinite_ammo")
            .as_deref(),
        Some("off")
    );
    assert_eq!(game.rule_text("difficulty"), None);
}
