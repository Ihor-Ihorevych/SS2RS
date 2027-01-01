//! `ss2-android` — the Android entry point of the SS2RS client (T03-006).
//!
//! The Android system loads `libss2_android.so` into a `NativeActivity` and calls `android_main`; this crate
//! hands the activity to the window loop (`ss2_platform::android`), names the app's own storage for settings, saves and
//! logs, points the client at the game data folder (or registers the picker that imports it) and runs it (`ss2_app::run`), the same program as on a PC.
//!
//! Everything is `cfg(target_os = "android")`: on other targets this crate is empty. See `docs/ANDROID.md`.
#![cfg(target_os = "android")]
// The one `unsafe` item: `android_main` must be exported under that exact symbol name.
#![allow(unsafe_code)]

use android_activity::AndroidApp;

mod import;
mod report;
mod system_ui;

/// The folder (inside the app's folder on the shared storage, `Android/data/<package>/files`) that holds the game install.
/// The player can put it there with `adb push` or a file manager, and the import (T03-007) copies the picked install into it.
const GAME_DATA_FOLDER: &str = "game-data";

/// The game data folder: on the shared storage when the app has a folder there (so a file manager finds it), else in the
/// app's private storage.
fn game_data_folder(app: &AndroidApp) -> Option<std::path::PathBuf> {
    app.external_data_path()
        .or_else(|| app.internal_data_path())
        .map(|base| base.join(GAME_DATA_FOLDER))
}

/// The arguments the client starts with: `--data <folder>` when the game data folder exists, is not empty and holds no copy that
/// was begun and not finished (T03-141: the marker of a copy under way, or a piece it left), otherwise none, so that the client
/// looks for the game itself and shows the import screen. A folder from `adb push` or from an older version has neither.
fn client_args(folder: Option<&std::path::Path>) -> Vec<String> {
    // No logging yet (the client sets it up in `run`); the client logs the folder it ends up using.
    let Some(folder) = folder else {
        return Vec::new();
    };
    let _ = std::fs::create_dir_all(folder);
    let has_files = std::fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_some());
    if has_files && !ss2_import::fs::copy_unfinished(folder) {
        vec!["--data".into(), folder.to_string_lossy().into_owned()]
    } else {
        Vec::new()
    }
}

/// The entry point `android-activity` calls on its own thread once the activity has started.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Some(files) = app.internal_data_path() {
        ss2_platform_api::set_android_dirs(ss2_platform_api::UserDirs::under_app_files(files));
    }
    let reporter = report::Reporter::new(&app).map(std::sync::Arc::new);
    // The import (T03-007) copies the player's install into the game data folder; the picker is Android's.
    let folder = game_data_folder(&app);
    let args = client_args(folder.as_deref());
    if let Some(folder) = folder {
        ss2_import::backend::set_destination(folder);
    }
    ss2_import::backend::set_backend(std::sync::Arc::new(import::AndroidBackend::new(
        app.clone(),
    )));
    ss2_platform::system_ui::set_system_ui(Box::new(system_ui::AndroidSystemUi::new(
        app.clone(),
        reporter.clone(),
    )));
    ss2_platform::android::set_app(app.clone());
    // T03-122: before the run begins a new log, look whether the last one ended in a fault. After the system is there to ask: it
    // knows the player's language (T10-214).
    if let Some(reporter) = &reporter {
        reporter.offer_last();
    }
    // A panic has written its crash report; it must not leave this process behind either, in which the game could not be
    // opened again (see `end_process`).
    let ran = std::panic::catch_unwind(|| ss2_app::run(args.into_iter()));
    if !matches!(ran, Ok(code) if code == std::process::ExitCode::SUCCESS)
        && let Some(reporter) = &reporter
    {
        reporter.tell_and_wait();
    }
    system_ui::end_process(&app);
}
