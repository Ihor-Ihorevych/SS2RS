# Android

Status: **the build pipeline works (T03-006); nothing has been run on a device or an emulator yet.** The APK is a
stand-in for a product: it installs and starts the same client as the PC (`ss2_app::run`), without touch controls
(T03-009), so it can only be played with a gamepad or an attached keyboard and mouse.

## How it is built

| Part | What it is |
|---|---|
| `crates/ss2-app` | The client is a **library** (`src/lib.rs`, `ss2_app::run(args)`) with a two-line `main.rs` for the desktop executable. Unit tests run with `cargo test -p ss2-app --lib`. |
| `crates/ss2-android` | A `cdylib` (`libss2_android.so`) with the `android_main` entry point of a stock `NativeActivity`. Empty on every other target. It is the one place that allows `unsafe` (the exported symbol name). |
| `ss2-platform` (`android.rs`, `window.rs`) | The window loop builds its `winit` event loop from the activity the entry point registered; `winit` uses its `android-native-activity` feature (Android only). |
| `ss2-platform-api` (`paths.rs`) | `UserDirs::detect` answers with the app's own storage (`getFilesDir()`), which Android has instead of a home folder. |
| `ss2-core` (`logging.rs`) | On Android every log record also goes to `logcat` under the tag `SS2RS` (`adb logcat -s SS2RS`). |
| `scripts/android-apk.sh` | Builds the APK with [`cargo-apk`](https://crates.io/crates/cargo-apk) 0.10 (no Gradle, no Java code: `hasCode="false"`). The `[package.metadata.android]` tables of `crates/ss2-android/Cargo.toml` become the manifest. |
| `[profile.android]` | Optimised, no debug info, stripped. A plain debug APK is a gigabyte and far too slow to play. |

The manifest asks for API 26 (Android 8) or newer, targets 35, locks the screen to sensor landscape with the full-screen
theme, makes Vulkan optional (wgpu falls back to GLES) and requests **no permissions**.

## Building it yourself

You need the Rust target (`rustup target add aarch64-linux-android`), the Android SDK with a platform (35) and
build-tools, an NDK (27 or later) and a JDK:

```
export ANDROID_HOME=/path/to/Android/Sdk
export ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/<version>
scripts/android-apk.sh          # -> target/android/apk/ss2rs.apk
adb install -r target/android/apk/ss2rs.apk
```

The APK is signed with a **debug key** (`~/.android/debug.keystore`, created on first use, the one Android Studio
uses). No key is in the repository. A store release needs a real key, supplied by the owner as a CI secret (T03-048,
T03-024).

CI builds the same APK in the `android` job of `ci.yml` and keeps it for 14 days as the workflow artifact
`ss2rs-android-arm64-<commit>`; the release workflow attaches it to releases and nightly builds
([RELEASING.md](RELEASING.md)).

## Game data

**No game data is in the APK** and none is ever bundled. Until the data import (T03-007) exists, put your own install
in the app's folder on the shared storage:

```
adb push "Serious Sam 2/." /sdcard/Android/data/io.github.ihorihorevych.ss2rs/files/game-data/
```

The folder is created when the app starts. When it holds files the app starts with `--data` on it; when it is empty the
first-run wizard (`docs/FIRST_RUN.md`) shows its message instead (its folder search is a PC search and will not find
anything useful on a phone, which is the reason for T03-007).

Settings, saves and logs live in the app's private storage (`files/config`, `files/data`, `files/state`).

## Lifecycle, full screen and the Back button (T03-008)

All of this is **untried on a device**; it was written against the Android framework's documentation and checked only
by unit tests on a PC and a compile for `aarch64-linux-android`.

| What | How |
|---|---|
| The app goes to the background | `winit` reports the surface destroyed as `Suspended`. The window loop sends `SurfaceLost` and `Suspended`, then `window_lost`: the renderer **gives up its surface** (`Renderer::release_surface`) and keeps the GPU device, every image and the uploaded level. The app opens the **pause menu**, silences the sound at once (the background draws no frames) and lets go of the held keys. |
| The app comes back | A new window: `window_ready` puts a new surface on the same renderer (`attach_surface`); a device lost meanwhile is rebuilt by the existing recovery (the level is uploaded again from its generation number). The game stays paused until the player resumes. A **lost focus** alone (notification shade, a call, split screen) also opens the pause menu on a phone; on a PC it still changes nothing. |
| Back | The Back key and gesture arrive as `BrowserBack`; `ss2_platform::input::back_button_event` turns them into the **Escape key**: the pause menu in play, one step back in the menus. |
| Full screen | `ss2-android/src/system_ui.rs` hides the status and navigation bars (sticky immersive: a swipe shows them for a moment) and asks for the picture to run under the display cut-out (`layoutInDisplayCutoutMode` short edges). Both are JNI calls posted to the Java UI thread (`AndroidApp::run_on_java_main_thread`), repeated whenever the focus returns, since the system shows its bars again after a dialog. A refused call is logged (`adb logcat -s SS2RS`) and ignored. |
| Safe insets | The cut-out's safe insets are read through `WindowInsets.getDisplayCutout()` (cached for half a second) and reach the window as `PlatformWindow::safe_insets()`. The HUD is laid out inside them (`HudMetrics::with_insets`); the touch controls are too (T03-009). The menus sit on the centred 16:9 area and have no insets of their own (T03-050). On a PC, `SS2_SAFE_INSETS=left,top,right,bottom` (pixels) pretends a cut-out, for a look at the HUD. |
| Landscape | The manifest locks `sensorLandscape` (unchanged). |

## Touch (T03-004, T03-009)

Also **untried on a device**. The pure parts are in `ss2-platform` (`touch`, `touch_controls`), the glue in `ss2-app`
(`app_touch.rs`, `touch_overlay.rs`).

| What | How |
|---|---|
| Fingers | `winit` touches become `InputEvent::Touch`; `TouchTracker` follows each finger by id (slop, tap and long-press timing) and says who owns it. |
| Menus | The first finger is the mouse: landing presses the left button, moving drags (sliders), lifting releases (a tap is a click). Lists do not scroll by drag yet (T03-051). |
| In a level | The left half is a floating move stick (it appears where the finger lands, fed in as the left stick of a pad), the right half a look pad (fed in as mouse motion, so the look-sensitivity and invert options apply), plus buttons for fire, alt-fire, jump, duck, use, grenade, run, previous and next weapon, Netricsa and pause. A button sends the first binding the player has for its action; pause is Escape. The controls sit inside the display cut-out insets. |
| Switch on | Always on Android. On a PC set `SS2_TOUCH=1`: the mouse then stands in for one finger in a level and the cursor is not captured. |
| Look | `touch.toml` beside the settings file: `enabled`, `scale` (0.6 to 1.4), `opacity`, `left_handed`, `look_gain`; the environment (`SS2_TOUCH_SCALE`, `SS2_TOUCH_OPACITY`, `SS2_TOUCH_LEFT`, `SS2_TOUCH_LOOK`) wins over the file. Options-screen rows and an edit mode are T03-052. |

## What is left

Roadmap track T03: x86_64 emulator ABI, AAB and a release key (T03-048); the data import with a folder picker
(T03-007); a run of the lifecycle work above on a device (T03-050); touch follow-ups (T03-051, T03-052); input glue and `GameActivity` for the soft keyboard (T03-021); signing and policy notes (T03-024);
thermal and memory behaviour (T03-022, T03-023). The renderer's Vulkan path, the audio device (`cpal`, AAudio) and the
frame time on a phone have not been seen on a device.
