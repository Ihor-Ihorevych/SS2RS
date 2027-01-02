//! `ss2-app` — the SS2RS client: a placeholder-skin menu, the first-run data-location wizard and the level player.
//!
//! The program lives in this library so that two thin entry points can share it: `src/main.rs` (the desktop
//! executable) and the `ss2-android` crate (the Android `NativeActivity` library, T03-006). Both call [`run`].

mod ampules;
mod anim_sound;
mod app;
mod app_hot_reload;
mod audio_out;
mod beam_view;
mod blob_shadow;
mod burning_sound;
mod cli;
mod cold_breath;
mod combat_particles;
mod controls;
// T08-040: co-op in the app: the connection (`coop_app`), the real endpoints (`coop_net`) and the loops (`coop_runtime`).
mod app_icon;
mod character_page;
mod chat;
mod coop_app;
mod coop_discovery;
mod coop_impair;
mod coop_keys;
mod coop_lan;
#[allow(dead_code)] // the loops' accessors are for the tests and the next lane (T08-041)
mod coop_net;
mod coop_resolve;
#[allow(dead_code)]
mod coop_runtime;
mod coop_setup;
mod coop_shot;
mod coop_showing;
mod coop_tape;
mod coop_upnp;
mod coop_watch;
mod crosshair;
mod cutscene_view;
mod data_location;
#[cfg(test)]
mod data_location_tests;
mod debris_view;
mod demo_compare;
mod demo_pickups;
mod demo_view;
mod demo_view_model;
mod demo_view_sim;
mod demo_view_stage;
mod dev_console;
mod dev_layers;
mod diagnostics;
mod diamond_glow;
mod display_ramp;
mod door_render;
mod door_sound;
pub mod driver_watch;
mod enemy_sound;
mod failure;
mod fight_log;
mod flicker;
mod flicker_scan;
mod frame_limit;
mod frame_reads;
mod frame_stats;
mod game_sound;
mod gpu_scale;
mod hud_assets;
#[cfg(test)]
mod hud_shot_tests;
mod hud_text_fx;
mod hud_view;
mod import_flow;
mod input;
mod item_particles;
mod item_render;
mod late_steps;
mod level_end;
mod level_preload;
mod level_records;
mod level_session;
mod load_ahead;
mod load_ahead_plans;
mod loading_model;
mod loading_screen;
mod log_level;
mod menu_view;
mod minigun_sound;
mod mod_choice;
mod model_sounds;
mod mover_render;
mod movie_screen;
mod movie_subtitles;
mod muzzle;
mod name_tags;
mod net_options;
mod on_disk;
mod options;
mod other_guns;
mod outline_shadow;
mod pad_art;
mod pad_combo;
mod particles_view;
mod ping_marks;
mod play;
mod play_input;
mod player_sound;
mod power_up_look;
mod profiles;
mod profiling;
mod projectile_render;
mod prop_particles;
mod puppet_effects;
mod puppet_glide;
mod puppet_loops;
mod puppet_render;
mod said_lines;
mod save_writer;
mod scenery_render;
mod scenery_sound;
mod scenery_sway;
mod scoreboard;
mod screenshot;
mod script_anim;
mod seat_weapons;
mod spectate_hud;
mod speech_sound;
mod state;
mod stopped;
mod strings;
mod team_notes;
#[cfg(test)]
mod test_frames;
mod text_fit;
mod touch_art;
mod touch_options;
mod touch_overlay;
#[cfg(test)]
mod touch_preset_tests;
mod tracers;
mod update;
mod viewmodel;
mod vis_things;
mod weapon_keys;
mod weapon_loops;
mod weapon_slots;
mod wizard_scene;
mod world_sound;
mod write_trouble;

use std::process::ExitCode;

pub use failure::report_crash;
pub mod report;

/// T03-152: the last thing before the process ends, whose other threads are not waited for: what was logged is written.
pub fn finish_the_log() {
    ss2_core::logging::flush(std::time::Duration::from_secs(1));
}

/// The canvas the screens and the pointer use in a window of `width` by `height` pixels (T10-017b): the
/// 1920 by 1080 reference area centred, `ScreenMetrics::screen_canvas` (what the window shows beyond it is
/// `ScreenMetrics::visible_area`). The renderer draws with the same map (`Renderer::set_ui_scale`).
pub(crate) fn window_canvas(width: u32, height: u32) -> Option<ss2_ui::Canvas> {
    window_metrics(width, height).map(|m| m.screen_canvas())
}

thread_local! {
    /// The player's UI size (T10-057), set with the renderer's by [`set_ui_scale`]. The screens, the pointer and the
    /// renderer all live on the main thread.
    static UI_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    /// What the system covers along the window's edges (T03-071), set with the renderer's by [`set_ui_insets`].
    static UI_INSETS: std::cell::Cell<ss2_ui::hud::Insets> = const {
        std::cell::Cell::new(ss2_ui::hud::Insets {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        })
    };
}

/// Lay the screens out at the UI size `scale` from now on; the renderer must be told the same.
pub(crate) fn set_ui_scale(scale: f32) {
    UI_SCALE.set(scale);
}

/// Lay the screens out clear of `insets` from now on; the renderer must be told the same.
pub(crate) fn set_ui_insets(insets: ss2_ui::hud::Insets) {
    UI_INSETS.set(insets);
}

/// The metrics the screens and the pointer use in a window of `width` by `height` pixels, at the player's UI size.
pub(crate) fn window_metrics(width: u32, height: u32) -> Option<ss2_ui::scale::ScreenMetrics> {
    ss2_ui::scale::ScreenMetrics::scaled_in(width, height, UI_SCALE.get(), UI_INSETS.get())
}

/// Run the client with the command line `args` (without the program name) and report how it ended. The desktop
/// executable passes `std::env::args().skip(1)`; the Android entry builds the arguments itself.
pub fn run(args: impl Iterator<Item = String>) -> ExitCode {
    // T08-040: `--host [PORT]` and `--name NAME` are the co-op flags; `--connect` is read by the shared options too.
    // T08-044: `--bad-network PRESET` puts the co-op transport behind a simulated bad link.
    let args = match coop_impair::extract_args(args.collect()) {
        Ok(rest) => rest,
        Err(message) => {
            eprintln!("ss2-app: {message}");
            return ExitCode::from(2);
        }
    };
    // T08-020b: `--log-level LEVEL` for the log of any run, mostly a dedicated server's.
    let args = match log_level::extract_args(args) {
        Ok(rest) => rest,
        Err(message) => {
            eprintln!("ss2-app: {message}");
            return ExitCode::from(2);
        }
    };
    let args = match coop_runtime::extract_args(args) {
        Ok((coop, rest)) => {
            if let Some(coop) = coop {
                coop_runtime::set_launch_args(coop);
            }
            rest
        }
        Err(message) => {
            eprintln!("ss2-app: {message}");
            return ExitCode::from(2);
        }
    };
    let args = app_hot_reload::take_argument(args);
    // T08-177: what the players of a server may decide.
    let args = app::take_dedicated_argument(args);
    let mode = match cli::parse_args(args) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("ss2-app: {message}");
            return ExitCode::from(2);
        }
    };
    // An interactive run writes a log file and crash reports; --help and --version touch
    // nothing; the developer modes only log to the terminal.
    let interactive = matches!(&mode, cli::Mode::Window { .. });
    failure::a_player_is_there(
        interactive,
        coop_runtime::launch_args().is_some_and(|a| a.dedicated),
    );
    let paths = match &mode {
        cli::Mode::Window { options, .. } => diagnostics::start(options),
        cli::Mode::Help | cli::Mode::Version => None,
        cli::Mode::Smoke { .. }
        | cli::Mode::GpuReport
        | cli::Mode::Screenshot { .. }
        | cli::Mode::LevelScreenshot { .. }
        | cli::Mode::PlaySound(_)
        | cli::Mode::DemoCompare { .. }
        | cli::Mode::DemoView(_) => {
            ss2_core::logging::init_logging("warn");
            None
        }
    };
    // T03-170: with the other data that can be made again. A phone has no folder of its own for it.
    ss2_vfs::set_archive_index_dir(paths.as_ref().map(|p| p.cache_dir.join("archive-index")));
    // T08-025b: recordings lie beside the log.
    coop_tape::set_folder(paths.as_ref().map(|p| p.log_dir.join("co-op")));
    // Only the modes that run frames can be profiled; the guard lives until `main` returns.
    let _profiler = match &mode {
        cli::Mode::Window { .. } | cli::Mode::Smoke { .. } => profiling::start(),
        _ => None,
    };
    let result = match mode {
        cli::Mode::Help => {
            print!("{}{}", ss2_core::cli::usage("ss2-app"), cli::APP_HELP);
            Ok(())
        }
        cli::Mode::Version => {
            println!("ss2-app {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        cli::Mode::Window {
            options,
            forget_data,
            debug_shots,
            combo_weapons,
            chapter,
        } => launch(
            &options,
            forget_data,
            debug_shots,
            combo_weapons,
            chapter,
            paths.as_ref(),
        ),
        cli::Mode::GpuReport => ss2_render::gpu::gpu_report()
            .map(|lines| {
                for line in lines {
                    println!("{line}");
                }
            })
            .map_err(|e| e.to_string()),
        cli::Mode::Smoke { frames } => {
            // The engine runs on the headless device, so the smoke run covers the mixer thread too.
            let audio = audio_out::start_headless(None);
            app::run(app::RunOptions {
                smoke_frames: Some(frames),
                dedicated: false,
                overrides: &[],
                paths: None,
                levels: play::Levels::new(None),
                start_level: None,
                start_chapter: None,
                wizard: None,
                data_store: None,
                audio,
                debug_shots: false,
                combo_weapons: false,
            })
        }
        cli::Mode::PlaySound(request) => {
            audio_out::play_sound(&request).map(|report| print!("{report}"))
        }
        cli::Mode::Screenshot { screen, out, size } => screenshot::take(screen, &out, size),
        cli::Mode::LevelScreenshot {
            level,
            out,
            size,
            data,
            mods,
            view,
        } => level_session::take_level_screenshot(
            &level,
            &out,
            size,
            data.as_deref(),
            mods.as_deref(),
            view,
        ),
        cli::Mode::DemoView(args) => demo_view::run(&args),
        cli::Mode::DemoCompare { demo, out, data } => {
            demo_compare::run(&demo, out.as_deref(), data.as_deref())
                .map(|report| print!("{report}"))
        }
    };
    match result {
        Ok(()) => {
            // T12-029: the updated game, if the player asked for a restart; everything is saved and the window closed by now.
            update::start_the_new_one();
            ExitCode::SUCCESS
        }
        Err(message) if interactive => {
            // A double click opens a console that closes when the program ends: say what happened where it can be read (T12-023).
            tracing::error!("{message}");
            failure::tell_and_wait("SS2RS could not run.", Some(&message));
            ExitCode::from(1)
        }
        Err(message) => {
            eprintln!("ss2-app: {message}");
            ExitCode::from(1)
        }
    }
}

/// Open the interactive window with the levels of the player's install: `--data`, then `SS2_DATA_DIR`, then the folder
/// remembered from the first-run wizard, each checked again ([`data_location::startup`]); when none of them is usable the
/// wizard shows first (T10-019b, `docs/FIRST_RUN.md`). `forget_data` (`--forget-data`) forgets the remembered folder first.
/// Without the configuration folder (no home folder and not portable) nothing can be remembered, and the folder is found the
/// old way (`--data`, `SS2_DATA_DIR`, the first install the search finds; without one only the test room is offered).
/// The main menu's "Choose Game Folder..." shows the wizard again when there is a configuration folder (T10-035).
/// The launch options that need features which do not exist yet are reported instead of being silently ignored.
fn launch(
    options: &ss2_core::cli::LaunchOptions,
    forget_data: bool,
    debug_shots: bool,
    combo_weapons: bool,
    chapter: Option<String>,
    paths: Option<&ss2_platform_api::PlatformPaths>,
) -> Result<(), String> {
    // T08-040: `--host` and `--connect` are the co-op flags (the app plays them); `--listen` alone is not.
    if coop_runtime::launch_args().is_none() && (options.connect.is_some() || options.listen) {
        return Err(
            "for a co-op game start with --connect HOST[:PORT], or with --level NAME --host [PORT] to host one"
                .into(),
        );
    }
    let store = paths.map(|p| data_location::store_path(&p.config_dir));
    if forget_data {
        match &store {
            Some(store) => {
                data_location::forget(store)?;
                tracing::info!(
                    "forgot the remembered game data folder ({})",
                    store.display()
                );
            }
            None => tracing::warn!("--forget-data: there is no configuration folder"),
        }
    }
    // T13-001b: the command line, then the choice saved in the configuration folder, then the install's own.
    let (own, shared) = app::mod_stores(paths);
    let mod_choice = mod_choice::ModChoiceInput::new(
        options.mods.clone(),
        mod_choice::read_path(own.as_deref(), shared.as_deref()),
    );
    let open = |dir: &std::path::Path| {
        tracing::info!("game data folder {}", dir.display());
        level_session::GameData::open_with_mods(dir, &mod_choice)
            .inspect_err(|e| tracing::warn!("no game data: {e}"))
            .ok()
    };
    let (game, wizard) = match &store {
        Some(store) => {
            let started = data_location::startup(
                &ss2_vfs::SystemEnvironment,
                options.data_dir.as_deref(),
                store,
            );
            let import_offer = |message: String| {
                wizard_scene::ImportOffer::detect(Some(message), || {
                    paths.map(import_flow::default_destination)
                })
            };
            // T03-141: the app's own copy of the game's files that was begun and not finished is no install to play from, whatever
            // else the check says of it: the player gets the import screen to go on with it.
            let unfinished = match &started {
                ss2_vfs::Startup::Ready { dir, .. } => {
                    import_offer(import_flow::UNFINISHED_MESSAGE.into())
                        .filter(|o| import_flow::is_unfinished_copy(&o.setup.dest, dir))
                }
                ss2_vfs::Startup::NeedsWizard(
                    ss2_vfs::WizardReason::FirstRun | ss2_vfs::WizardReason::ChoiceDamaged(_),
                ) => import_offer(import_flow::UNFINISHED_MESSAGE.into())
                    .filter(|o| ss2_import::fs::copy_unfinished(&o.setup.dest)),
                ss2_vfs::Startup::NeedsWizard(_) => None,
            };
            match started {
                ss2_vfs::Startup::Ready { dir, .. } if unfinished.is_some() => {
                    tracing::warn!(
                        "the copy of the game's files in {} was not finished: showing the first-run import",
                        dir.display()
                    );
                    let wizard = wizard_scene::WizardScene::for_system(
                        ss2_ui::data_wizard::DataWizard::new(Some(
                            import_flow::UNFINISHED_MESSAGE.into(),
                        )),
                        store.clone(),
                        unfinished,
                    );
                    (None, Some(wizard))
                }
                ss2_vfs::Startup::Ready { dir, source, .. } => {
                    tracing::info!(?source, "the game data folder passed the check");
                    (open(&dir), None)
                }
                ss2_vfs::Startup::NeedsWizard(reason) => {
                    tracing::info!(?reason, "showing the first-run wizard");
                    // On a phone (or with `SS2_IMPORT_FROM`) the game-data import comes first (T03-007).
                    let offer = unfinished.or_else(|| import_offer(reason.message()));
                    let wizard = wizard_scene::WizardScene::for_system(
                        data_location::wizard_for(&reason),
                        store.clone(),
                        offer,
                    );
                    (None, Some(wizard))
                }
            }
        }
        None => (
            level_session::data_dir(options.data_dir.as_deref())
                .inspect_err(|e| tracing::warn!("no game data: {e}"))
                .ok()
                .and_then(|dir| open(&dir)),
            None,
        ),
    };
    // T13-001b: a co-op host and its clients must play with the same mods; the handshake carries a hash of them.
    if let Some(game) = &game {
        coop_net::set_mods(&game.mods().active);
    }
    // T08-004: a server has neither a sound device nor somebody to show a wizard to.
    let dedicated = coop_runtime::launch_args().is_some_and(|a| a.dedicated);
    // T13-041: whoever runs a server reads in its log which mods it plays and where that choice came from.
    if dedicated
        && let Some(line) = game
            .as_ref()
            .and_then(|g| mod_choice::server_line(g.mods()))
    {
        tracing::info!("{line}");
    }
    // The sound device opens before the window and closes (fading out) after it, with the app (`crate::game_sound`).
    let audio = if dedicated {
        None
    } else {
        audio_out::start_interactive(
            game.as_ref().map(level_session::GameData::shared_vfs),
            app::chosen_output_device(paths),
        )
    };
    app::run(app::RunOptions {
        smoke_frames: None,
        dedicated,
        overrides: &options.set,
        paths,
        levels: play::Levels::new(game),
        start_level: options.level.clone(),
        start_chapter: chapter,
        wizard,
        data_store: store,
        audio,
        debug_shots,
        combo_weapons,
    })
}

#[cfg(test)]
mod ui_scale_tests {
    // T03-071: with a notch the pointer finds the screen where it is drawn.
    #[test]
    fn a_click_lands_on_what_is_drawn_beside_a_notch() {
        let notch = ss2_ui::hud::Insets {
            left: 96.0,
            ..Default::default()
        };
        crate::set_ui_insets(notch);
        let canvas = crate::window_canvas(1920, 1080).unwrap();
        crate::set_ui_insets(Default::default());
        // The renderer's map for the same window.
        let drawn = ss2_ui::scale::ScreenMetrics::scaled_in(1920, 1080, 1.0, notch)
            .unwrap()
            .screen_canvas();
        assert_eq!(canvas, drawn);
        // The canvas' left edge is drawn right of the notch, and a click there is that edge.
        let at = drawn.to_screen(ss2_ui::Vec2 { x: 0.0, y: 0.0 });
        assert_eq!(at.x, 96.0);
        assert_eq!(canvas.to_canvas(at).x, 0.0);
    }

    #[test]
    fn a_smaller_ui_is_centred_and_the_window_is_still_covered() {
        crate::set_ui_scale(0.5);
        let m = crate::window_metrics(1920, 1080).unwrap();
        let canvas = crate::window_canvas(1920, 1080).unwrap();
        crate::set_ui_scale(1.0);
        assert_eq!(canvas.scale, 0.5);
        assert_eq!((canvas.offset.x, canvas.offset.y), (480.0, 270.0));
        let (shown, cover) = (m.visible_area(), ss2_ui::geometry::COVER);
        assert_eq!((shown.x, shown.w), (-960.0, 3840.0));
        assert!(cover.x <= shown.x && cover.x + cover.w >= shown.x + shown.w);
        // The middle of the window is the middle of the screen's layout at any size.
        let middle = canvas.to_canvas(ss2_ui::Vec2 { x: 960.0, y: 540.0 });
        assert_eq!((middle.x, middle.y), (960.0, 540.0));
    }
}
