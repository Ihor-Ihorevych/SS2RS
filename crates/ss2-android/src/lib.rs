//! `ss2-android` — the Android entry point of the SS2RS client (T03-006).
//!
//! The Android system loads `libss2_android.so` into a `NativeActivity` and calls `android_main`; this crate
//! hands the activity to the window loop (`ss2_platform::android`), names the app's own storage for settings, saves and
//! logs, points the client at the game data folder and runs it (`ss2_app::run`), the same program as on a PC.
//!
//! Everything is `cfg(target_os = "android")`: on other targets this crate is empty. See `docs/ANDROID.md`.
#![cfg(target_os = "android")]
// The one `unsafe` item: `android_main` must be exported under that exact symbol name.
#![allow(unsafe_code)]

use android_activity::AndroidApp;

mod system_ui;

/// The folder (inside the app's folder on the shared storage, `Android/data/<package>/files`) where the player puts the
/// game install. It is created when missing, so a file manager or `adb push` finds it. Importing the data from anywhere
/// else, with a picker, is T03-007.
const GAME_DATA_FOLDER: &str = "game-data";

/// The arguments the client starts with: `--data <folder>` when the game data folder exists and is not empty, otherwise
/// none, so that the client shows its first-run message about where the game is.
fn client_args(app: &AndroidApp) -> Vec<String> {
    // No logging yet (the client sets it up in `run`); the client logs the folder it ends up using.
    let Some(external) = app.external_data_path() else {
        return Vec::new();
    };
    let folder = external.join(GAME_DATA_FOLDER);
    let _ = std::fs::create_dir_all(&folder);
    let has_files = std::fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_some());
    if has_files {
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
    let args = client_args(&app);
    ss2_platform::system_ui::set_system_ui(Box::new(system_ui::AndroidSystemUi::new(app.clone())));
    ss2_platform::android::set_app(app);
    let _ = ss2_app::run(args.into_iter());
}
