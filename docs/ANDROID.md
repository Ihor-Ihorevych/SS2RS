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

## What is left

Roadmap track T03: x86_64 emulator ABI, AAB and a release key (T03-048); the data import with a folder picker
(T03-007); immersive mode, insets, back button and a check of surface loss (T03-008); touch controls (T03-009) with the touch
layer (T03-004); input glue and `GameActivity` for the soft keyboard (T03-021); signing and policy notes (T03-024);
thermal and memory behaviour (T03-022, T03-023). The renderer's Vulkan path, the audio device (`cpal`, AAudio) and the
frame time on a phone have not been seen on a device.
