# Android

Status: **the build pipeline works (T03-006, T03-048) and the app runs on a real phone** (a POCO X6 Pro, 2026-12-19): it reads the game
from `/sdcard/SeriousSam2`, shows the touch controls and plays a level; see "Phone play notes" below for what was measured and what is still
untried. Releases and nightly builds are signed with the project's release key (T03-103); an APK you build yourself is debug-signed.

## How it is built

| Part | What it is |
|---|---|
| `crates/ss2-app` | The client is a **library** (`src/lib.rs`, `ss2_app::run(args)`) with a two-line `main.rs` for the desktop executable. Unit tests run with `cargo test -p ss2-app --lib`. |
| `crates/ss2-android` | A `cdylib` (`libss2_android.so`) with the `android_main` entry point of a stock `NativeActivity`. Empty on every other target. It is the one place that allows `unsafe` (the exported symbol name). |
| `ss2-platform` (`android.rs`, `window.rs`) | The window loop builds its `winit` event loop from the activity the entry point registered; `winit` uses its `android-native-activity` feature (Android only). |
| `ss2-platform-api` (`paths.rs`) | `UserDirs::detect` answers with the app's own storage (`getFilesDir()`), which Android has instead of a home folder. |
| `ss2-core` (`logging.rs`) | On Android every log record also goes to `logcat` under the tag `SS2RS` (`adb logcat -s SS2RS`). |
| `crates/ss2-android/java` + `build.rs` | The game-data import's picker helper (T03-007): compiled to a DEX at build time, embedded and loaded at run time (see "Game data and the import"). Needs `javac` and the SDK's `d8` in the build. |
| `scripts/android-apk.sh` | Builds the APK with [`cargo-apk`](https://crates.io/crates/cargo-apk) 0.10 (no Gradle, no Java code: `hasCode="false"`). The `[package.metadata.android]` tables of `crates/ss2-android/Cargo.toml` become the manifest. |
| ABIs | One APK holds both `arm64-v8a` (phones) and `x86_64` (the Android Studio emulator on a PC): `build_targets` of `crates/ss2-android/Cargo.toml` lists both Rust targets and `cargo apk` packs a `libss2_android.so` for each. It is about twice the size of the arm64-only APK. |
| `[profile.android]` | Optimised, no debug info, stripped. A plain debug APK is a gigabyte and far too slow to play. |

The manifest asks for API 26 (Android 8) or newer, targets 35, locks the screen to sensor landscape with the full-screen
theme, makes Vulkan optional (wgpu falls back to GLES) and requests the network (`INTERNET`, for co-op, T08-086) and the storage permissions described below.

## Building it yourself

You need the Rust targets (`rustup target add aarch64-linux-android x86_64-linux-android`), the Android SDK with a platform (35) and
build-tools, an NDK (27 or later) and a JDK:

```
export ANDROID_HOME=/path/to/Android/Sdk
export ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/<version>
scripts/android-apk.sh          # -> target/android/apk/ss2rs.apk
adb install -r target/android/apk/ss2rs.apk
```

An APK built this way, and the one the `ci.yml` workflow keeps, is signed with a **debug key** (`~/.android/debug.keystore`,
created on first use, the one Android Studio uses). No key is in the repository.

### The release key

Android installs an update only over an app that was signed with the same key. The APK of a release and of the nightly build is
therefore signed with one key that never changes (T03-103): the job `sign-android` of `release.yml` runs
`scripts/android-sign.sh` with the key from two repository secrets, which the owner has set:

| Secret | What it is |
|---|---|
| `ANDROID_KEYSTORE` | the keystore file with the one key in it, base64 |
| `ANDROID_KEYSTORE_PASSWORD` | its password |

- The job compiles nothing, and it does not run for pull requests: no code of a dependency or of a stranger runs where the key is.
- **The key cannot be replaced.** If the file or its password is lost, nobody who has the app can update it: it has to be removed
  (which deletes its saves) and installed again. The owner keeps both, with copies, outside the repository.
- The certificate's SHA-256 fingerprint is `7230cfd443259c4397578017fa6d652fec2929b2d6e4ff8814a9c2d9bfb79ff1`.
  The job refuses any other key. To check a download: `apksigner verify --print-certs ss2rs-<version>-android.apk`.
- Without the secrets (a fork) a nightly build keeps its throwaway debug signature, with a warning, and a tagged release fails.
- An APK from before 2026-12-25, or one you built or signed yourself, has another key: remove it once before you install
  a release or a nightly build.

CI builds the same APK in the `android` job of `ci.yml` and keeps it for 14 days as the workflow artifact
`ss2rs-android-<commit>`; the release workflow attaches it to releases and nightly builds as
`ss2rs-<version>-android.apk` ([RELEASING.md](RELEASING.md)), after checking that both ABIs are inside.

## Trying it in the emulator on a PC (T03-048)

The x86_64 library in the APK runs in the Android Studio emulator at close to native speed, so the app can be tried
without a phone. GitHub does it for every release and nightly build, without the game's data (next section); with the data **nobody has
done it yet**: this is the recipe, and the first run may show what is wrong with it.

1. **Make a virtual device.** Android Studio, Device Manager, *Create Virtual Device*: a phone (a Pixel 8 will do) with a recent
   **Google APIs x86_64** system image (Android 14, API 34, or 15, API 35; Android 8 is the oldest the app supports). Under
   *Show Advanced Settings* set **Internal Storage to 12 GB or more** (the game data is about 3 GB and the default is smaller) and
   **Graphics to Hardware**. The emulator needs hardware acceleration: Windows Hypervisor Platform or Hyper-V on Windows, KVM
   on Linux. On an Apple-silicon Mac pick an **arm64** image instead (the APK holds that ABI too).
2. **Start it** (from Android Studio, or `emulator -avd <name> -gpu host`) and install the APK, either by dragging the file onto
   the emulator window or with `adb`:
   ```
   adb install -r ss2rs-<version>-android.apk
   ```
3. **Give it the game data**, either way of the next section. The quick one is `adb push` into the app's own folder, which the
   app finds at start (no import screen):
   ```
   adb shell mkdir -p /sdcard/Android/data/io.github.ihorihorevych.ss2rs/files/game-data
   adb push "C:/Games/Serious Sam 2/." /sdcard/Android/data/io.github.ihorihorevych.ss2rs/files/game-data/
   ```
   The game itself is in the `.gro` files; the folder `Content` is needed for mods and for the language of an edition. To try the import screen instead, push the install to a folder of its
   own such as `/sdcard/Documents/SeriousSam2` (not `Download`: the picker refuses it), start the app and choose that folder
   (it needs space twice then: the push and the copy).
4. **Play.** The emulator passes the host keyboard through as a keyboard, so the PC controls work; the host mouse arrives as one
   finger, so in a level the on-screen controls (stick, look pad, buttons) are what it drives. A gamepad attached to the host
   works through the emulator's USB passthrough only on some setups.
5. **Look at the log**: `adb logcat -s SS2RS` (the engine's own log), or all of it with `adb logcat`. A crash on start is the
   first thing to report, with that log.

The emulator's Vulkan is a translation layer over the host GPU; if the renderer does not start, the log shows the error
`wgpu` gave (the manifest makes Vulkan optional, so the OpenGL ES path is the fallback). OpenGL is used when there is no Vulkan
device, when the one that is there cannot be opened (T03-166), and after the game died twice in front of the player with no minute
of play between (T03-167: a driver that crashes; the small file `graphics-start` in the cache folder counts, each version of the
game starts anew, and from Android 11 on only what the system records as a crash counts). Report it with the log.

## What GitHub tries before a release (T03-124)

`scripts/apk_in_an_emulator.sh` installs the finished APK in an emulator and does what a player does: opens it and looks for the
first screen, looks that Android knows which refresh rate the game wants (T03-129), changes the phone's settings under it, leaves it and comes back (T03-126), kills it, opens it again, takes the offer
to send a report, looks whether the report is there and names the phone, and opens it once more to see that nothing is asked
twice. The job `start-android` of `release.yml` runs it on Android 8 (only OpenGL ES 3.0 there), Android 14 (Vulkan) and Android
15 with memory pages of 16 KB; a tagged release is not put together when it fails. The pictures and logs of a run are kept for a
week (`seen-on-android-…`). There is no game data on GitHub, so **no level of the game is drawn** (only the
built-in test room, below) and it says nothing about speed: the emulator draws with the processor. On Android 8 and 11 its text is grey and its colours are coarse. That is the emulator's own
OpenGL: a colour that comes to the shader as one 32-bit number loses its top bit there (a full alpha of 255 arrives as 127), and a
PC's OpenGL draws the same page like Vulkan.

**The way to the game's files (T03-125).** The same script then puts a stand-in install (`scripts/made_up_install.py`: made-up
archives of 300 MB that pass the install check) into a folder inside Download, and gives it to the app in both ways a player has:
it allows the access and the game is found where it lies; and it goes through Android's folder picker, and the copy must be the same to
the byte. It closes the app in the middle of the copy and looks that it goes on where it stopped, and closes it while the picker is open.
The buttons of our own pages are pictures to Android's test tool, so the script taps them at fixed places: when a page is laid out
anew, look at `tap_at` in `scripts/import_in_an_emulator.sh`. When Android's own system process dies (the image with pages of 16 KB
loses it now and then), the script says so and starts over, three times at most.

**A level in play (T03-135).** With the stand-in install in place there is a menu, and in it the test room that is built into the app.
`scripts/level_in_an_emulator.sh` goes in by the menu, turns the view with one finger and walks with another, and leaves the level: by the
back button, the home screen, a dark screen, the notifications, a turn of the phone. Each time the game has to wait in its pause
menu, and "Resume" has to show the picture from before (nothing moves in that room) without loading it anew. Then it closes the app from
the home screen: "Continue" has to bring the player back to the same place. On Android 11 and newer it also waits on pause for more than
two minutes: the window then has to stop asking for the screen, and to ask again when the level goes on (T03-168).

**A graphics driver that crashes (T03-167).** On Android 11 and newer the script crashes the app twice from outside, as a driver would;
the start after that has to come up with OpenGL.

**A gamepad (T03-128).** On Android 12 and newer the script makes an Xbox pad with Android's own `uinput` tool, as one that is connected by
Bluetooth describes itself, and goes through our first page with it: the cross, a tap of it that is shorter than a frame, the stick, and
A, which opens Android's page for the permission. Then the pad goes, and the app has to stay.

Three faults came to light in its first runs, all of them in every version up to 0.1.2:

- **Pages of 16 KB**: the library was laid out for 4 KB, and Android's loader crashed on it before any code of ours ran. The linker is
  now told (`crates/ss2-android/build.rs`), and `scripts/android-apk.sh` refuses a library that is laid out otherwise.
- **No Vulkan**: `wgpu` makes a surface for every backend it is given, and Android's Vulkan takes the window for itself even where
  there is no Vulkan device, so OpenGL could not have it. On Android only one of the two is enabled now (`window_backends` in
  `ss2-render/src/gpu.rs`).
- **OpenGL ES 3.0**: the renderer asked for compute shaders and storage buffers, which it never uses (`LimitTier::Least`).

## Store release (a plan, nothing built)

`cargo apk` makes only an APK. A Play Store upload needs an `.aab` signed with an
upload key (the release key above, or one of its own). The likely route is a second job that packs the same libraries with
`bundletool` once the app has a `GameActivity` and Java parts (T03-021).

## Playing from a folder in the main storage (T03-080)

Android hides `Android/data/<package>` from file managers and the folder picker refuses `Download` and the top of the
storage, so the plainest way for a player is a folder **in the root of the phone's storage, next to `DCIM` and `Download`**,
read **in place** (no 3 GB copy):

1. Copy your Serious Sam 2 folder (the one that holds `All_PC_01.gro`; besides the `.gro` files the mods and the language files in its `Content` are read) to the phone, best as
   **`SeriousSam2`**. Looked for, in this order, in `/storage/emulated/0` and `/sdcard`: `SeriousSam2`, `Serious Sam 2`,
   `SS2RS`, `Games/Serious Sam 2`, `Games/SeriousSam2`; then the app's own `Android/data/<package>/files/game-data`; then
   (T03-121, after 0.1.2) **any folder that holds `All_PC_01.gro`**, up to three folders deep, in the main storage and on the
   memory cards (`/storage/<number>`, named by the listing of `/storage` or by the mounts). Not looked into: `Android`,
   `DCIM`, hidden folders, and more than 800 folders of one storage. Of several finds the one with the most archives is used.
2. **At the very first start the app asks for "all files access" first**, before it reads anything or shows any other
   screen: a screen with a big *Allow access to all files* button (it opens the system's page for the app,
   `ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION`, through the Java helper; switch it on and come back). The app checks the
   permission twice a second while that screen shows (`Environment.isExternalStorageManager()`), and the moment it is
   granted it looks for the folder, checks it like the PC does (`check_install`), remembers it and goes on. A permission
   taken away later brings the same screen back: the player never sees a raw "permission denied".
3. Declined, or no such folder: the other ways stay (*Choose game folder* copies through the system picker, `adb push` into
   the app's folder). *Look for the folder again* looks again (after copying the folder while the app waits).

The manifest declares `MANAGE_EXTERNAL_STORAGE` (a sideloaded app may; Google Play restricts it, which matters for a store
release, T03-070) and, for Android 9 and older, `READ_EXTERNAL_STORAGE` (asked as a normal runtime permission). **Android 10
has neither** (T03-165): an app that targets it or newer sees only pictures, music and films there, whatever it is allowed, unless
its manifest asks for the old storage (`requestLegacyExternalStorage`), which `cargo apk` cannot write. The screen offers the
folder picker alone on it, and the game's files are copied. Testing
without the settings page: `adb shell appops set io.github.ihorihorevych.ss2rs MANAGE_EXTERNAL_STORAGE allow`.

Code: `ss2_vfs` (`Os::Android`, `CandidateSource::SharedStorage`/`AppStorage`, `ANDROID_FOLDER_NAMES`; unit tests with the fake
environment), `ss2_app::data_location::startup` (on a phone a start that would show the wizard uses the first phone folder
that passes the check and remembers it), `ss2_import::Backend::{all_files_access, request_all_files_access}`,
`ss2_ui::import_screen` (`AccessState`), `ImportFlow` (the permission poll, the rescan, the in-place check), and
`Importer.java` (`hasAllFilesAccess`, `requestAllFilesAccess`).

## Game data and the import (T03-007)

**No game data is in the APK** and none is ever bundled. The app needs the player's own PC install (the folder that holds
`All_PC_01.gro`). Two ways to give it:

1. **The import screen** (the first run, and *Choose Game Folder...* on the main menu). It explains what is needed, and a
   big button opens the system's folder picker; the engine then **copies** what it reads into the app's own
   `game-data` folder (`Android/data/<package>/files/game-data`), with a progress screen (files, bytes, the file in
   progress, **Cancel**), and checks the copy with the PC's install check (`ss2_vfs::check_install`) before it is
   accepted and remembered. The picker half is Android's Storage Access Framework (see "The picker" below).
2. **`adb push`**, as before: `adb push "Serious Sam 2/." /sdcard/Android/data/io.github.ihorihorevych.ss2rs/files/game-data/`.
   When that folder holds files the app starts with `--data` on it and the import never shows.

**What is copied.** The `.gro` archives that lie directly in the install folder: the base archives, the patches and the
two movie archives (the story movies need them). That is most of what the engine mounts (`ss2_vfs::mount_install`), about 3 GB for
the full game, so **the phone needs that much free**; the import checks the free space first and says so. **And, since T10-197,
the loose language files of a language edition** (a Russian one, say), under their own paths below the app's `game-data` folder:
the files of `Content/SeriousSam2/` that `ss2_vfs::is_language_path` allows, which is the engine's own list and the only place
that decides it: everything below `Locales/` and `Fonts/`, the texts `.tbl .dsc .srt .crt` (and `.nfo` outside `Levels/` and
`Demos/`), and the sounds and films `.wav .ogg .ogv`. They are read over the archives (see "The language files of an edition"
below). An install of the English game has none, and its copy is what it was. **And, since T03-061, the data-only mods**
(see "Mods" below). **Left behind** (and named on the progress
screen): `Bin` (the original's Windows programs), `Content` (the editor files, loose levels and profiles; only the language files and
the mods named here are taken out of it), `Help`,
`Temp`, the logs, and the install folder's own loose files (`ReadMe_*.html`, `DMMapList.txt`, the player's `Sam2.ini`: the copy
chooses its language from the phone's, or the player's choice on the options page). If the picked folder is one or two levels
above the install (a `Games` folder holding `Serious Sam 2`), the install is found inside it.

The names of a document tree are not trusted. Every part of a loose file's path must be a plain name (no `..`, no `/` or `\`,
no drive, no control character: `ss2_import::plan::safe_path`, checked again by the plan and by the destination), the walk
below `Content/SeriousSam2` is bounded (12 folders deep, 2,000 folders listed, 20,000 files), a folder that cannot be listed or
a name that is not safe is left out and the archives are copied all the same, and two names that differ in case only are one file.

**Resuming.** A file is written as `name.gro.part` and renamed when whole, so a stop at any moment (cancel, an error, a
killed app, a full storage) leaves only whole files and at most one unfinished piece. The next import skips every finished
file whose size equals the source's and **goes on with the piece** where it ends (T03-060): the piece's first 1 MB and its
last 40 MB are compared with the source first, which is more than a phone that lost its power can have failed to store (the
copy has every 32 MB stored). A piece that differs, or a source that cannot be read from the middle, means that this one file starts
over. When writing failed (a full storage) the piece is thrown away. A file that fails is tried twice, the second time from
where the first stopped, before the import stops with the reason and a *Try again* button. The phone's own
storage lets the copy begin in the middle of a file (tried in the emulator); a provider that does not is read up to there instead.
After a start that finds such a piece, the first page says so and its button is *Continue copying*.
A copy also carries a small mark, `.ss2rs-copy-unfinished` in the game-data folder (T03-141): written before the copy's first file,
removed when the copy and the install check have both succeeded. A start that finds the mark (or a piece) in the app's own folder
does not play from it: it shows the import page with "The copy of the game's files was not finished. Continue?". A folder with
neither (a copy of 0.1.0 or 0.1.1, or `adb push`) counts as whole, and the mark is never written into a folder used in place.
An import into a folder that holds a whole copy already (for a language, a mod or a patch) writes `.ss2rs-update-unfinished`
instead (T03-164): each file is replaced only when its new one is whole, so the game starts as before if that import is stopped,
and the welcome page still offers *Continue copying*. A damaged archive taken away turns it into the first mark.
When the install check names damaged archives of the copy, those files (only those, only in the app's own folder) are removed and
*Try again* copies them anew. A loose language file is written as `name.part` in its own folder and renamed when whole, like an
archive; a cut-off one is gone on with (its first 1 MB and last 40 MB are compared) or, when the pieces differ, written again, and a
finished one of another size is written again. The mark above covers them: it is written before the first file of any kind and
removed when the copy and the check have succeeded. `remove_damaged` still touches only `.gro` files lying directly in the folder.

**The language files of an edition (T10-197).** *Playing in place* (the shared folder, no copy) needs nothing more than the engine:
the app starts with `--data` on that folder and `mount_install` mounts the loose files beside the archives, so a Russian edition
read from the card is Russian there. *A copy made before this change* has the archives and no language files; **choosing the
folder again** (*Choose Game Folder...* on the main menu, or *Import again* on the welcome page) copies **only what is missing**:
the plan lists the archives and the language files, a finished file of the same size is skipped without being read (so the gigabytes
are not copied again, only listed and compared by size), the free-space check counts only the missing bytes, and the page then
accepts the folder as before. A phone that never had the folder offered again keeps the archives only until the player does that.
`Sam2.ini` is not copied; with a language folder in the copy, the language is chosen as on any phone: the options page's row, else
the system's language (`ru` picks `Locales/rus`).

**Mods (T03-061).** Most players are on phones, and a mod can only be used there if the copy has it, so the import also takes the
**data-only mods** of `Content/`. What it takes is `ss2_vfs::is_mod_path` and `ss2_vfs::mod_thumbnail_path`, which sit next to the
mod finder and decide it for the engine and the import alike: `Content/<id>.mod` and `Content/<id>.nfo`; the `.gro` archives and
`ReplaceHistory.txt` lying **directly** in `Content/<id>/` (the finder looks no deeper); and the picture the `.nfo` names as its
`THUMBNAIL` when it lies loose in that folder. **Never**: programs (`.dll .exe .so ...`, `Bin`), levels or models lying loose, the
updater's files, profiles and saves, and `CurrentMod.txt` or `DefaultMod.txt`, so a copy starts the plain game (`start_mods` starts what
`CurrentMod.txt` names; the player chooses on the MODS page, which writes the choice to our own `mods.toml`, never into the install).
The base game's own id (`SeriousSam2`) is no mod here. The folder is created as `Content`, spelled so whatever the source's case, since
the finder looks for exactly that; the walk lists `Content` and one folder per mod (up to 64 mods of 256 files each), every path goes
through `safe_path`, and two names differing in case are one file.

A mod is a unit: its files are copied after the game and its descriptors **last**, and if one of its files cannot be copied (after two
tries) or the storage fills up, the files of that mod are taken away again (`DestTree::remove`), because the engine mounts a mod
whole or not at all. **A mod can never fail the import of the game.** What is not copied is named: a mod whose loose `.mod` names a
game module other than `Sam2Game` (the engine refuses it at start: InSamnity! 2 is one; its hundreds of MB are not copied for
nothing), a mod with no archive, one whose `.mod` cannot be used, one with an unsafe name, and one with too many files are named on the
progress page ("Not copied, because the engine does not read them: ..."); one that does not fit the storage after the game, and one that
fails while copying, are in the log (`a mod was not copied: ...`), and choosing the folder again tries them again. When the descriptor
lies only inside the mod's archive (which a document tree cannot give cheaply), a `Bin/<id>Game.*` file is the hint for program code;
a mod with neither is copied, and the engine says at start why it does not run. The sizes shown (`needed` space of a refusal, the
progress bar, the files counted) include the mods that are copied; a mod that does not fit after the game is left out and the game is
copied. **Choosing the folder again** copies only what is missing, as for the language files. *Playing in place* needs no copy: the app
starts on the shared folder and `start_mods` and the MODS page read `Content/` of that folder (with the all-files permission the folder
is an ordinary path), so the mods lying in it work there as on a PC; the folder must spell `Content` as a retail install does.
The MODS page of a phone with no mod says what to do (put the mod into the game's folder, on the phone or on the PC before copying it,
then choose the game folder again); on a PC it says where the mod's files go. **Not done** (T03-150): removing archives the new source
no longer has, the patch level before accepting a copy. Not tried on a phone.

**Speed and time left (T03-064).** The page says `45 MB a second, about 2 minutes left` once it has watched the copy for four
seconds (`ss2_import::progress::Pace`: the last 20 seconds count, and only what is copied now, not what was there before). The
screen stays on while the app is in front. A copy goes on in the background only as long as the system lets the app live;
there is no foreground service yet, and what was copied until then is kept.

**The pure logic** is the crate `ss2-import` (no platform code, unit-tested on in-memory fake trees and temporary folders):
the plan, the resume decision, the chunked copy with progress, cancel and the free-space check, the worker job, and the
`Backend` trait that the platform implements to show a picker. The screens are `ss2_ui::import_screen` (buttons 110 to 140
canvas units tall, about a centimetre on a phone; a tap is a click) and `ss2-app`'s `import_flow.rs` joins them.

**The picker (tried in an emulator, T03-125, not on a phone).** `NativeActivity` cannot receive the result of `ACTION_OPEN_DOCUMENT_TREE`, and the app
has no Java code of its own, so `crates/ss2-android/java/.../Importer.java` is a small helper class that `build.rs` compiles
with `javac` (against the SDK's `android.jar`) and `d8` into a DEX; the DEX is embedded in `libss2_android.so` and loaded at run
time with `InMemoryDexClassLoader` (Android 8, our minimum), so the APK stays free of Java build steps. The class shows the
picker through an invisible `Fragment` (which does receive the result), keeps the grant with `takePersistableUriPermission` (the
welcome screen then offers *Import again* with that folder), lists folders and reads files through `ContentResolver` and
`DocumentsContract`, and catches every exception: it answers with plain text that `ss2-android/src/import.rs` reads through
JNI (`ss2_import::saf` parses it; the format is documented and tested there). A failure is a message on the import screen and a
line in `adb logcat -s SS2RS`, never a crash. `build.rs` needs a JDK (11 or newer) and the SDK (`ANDROID_HOME`, a platform
and build-tools), as `scripts/android-apk.sh` does; it checks with `javap` that the compiled class has every method the Rust side
calls. `SS2_NO_JAVA=1` builds without the picker (a compile check on a machine with no SDK). No permission is needed: the
picker grants access to the one folder. On Android 8 and 9 the picker is told to show the phone's storage and to begin there;
by itself it shows an empty page *Recent* and hides the storage in a menu.
Before the picker opens, our window gives up lying sideways and takes it up again afterwards. Otherwise the screen turns while the picker
loads; Android 15's then begins anew (in 6 of 12 tries, now in none), and when that meets the wrong moment it stays empty for good.
Known limits: Android 11 and newer refuse the top of the storage and `Download` in the picker (the screen says to put the install in a
folder of its own); when the system closes the app while the picker is open, the answer is lost: the app comes back on its first
page and the folder is picked again (the fragment is kept out of what Android saves of the activity, because it would look for
the fragment's class in the APK, where there is no Java, and crash the app); a copy runs on a worker thread and continues while the app is in the background but is not protected from the system
killing the process (T03-064).

**Trying it on a PC.** `SS2_IMPORT_FROM=<a folder holding an install>` makes the first-run screen (and *Choose Game Folder...*)
show the import instead of the path wizard, and the "picker" answers with that folder at once; `SS2_IMPORT_TO=<folder>` names the
destination (default: `game-data` beside the configuration folder). The whole screen, copy, check and remembering run exactly as
on a phone, apart from the picker.

## Lifecycle, full screen and the Back button (T03-008)

Written against the Android framework's documentation. Leaving and coming back, in the menus and in a level, is tried on
emulators with every build (T03-125 and after); on a real phone see "Phone play notes" below.

| What | How |
|---|---|
| The app goes to the background | `winit` reports the surface destroyed as `Suspended`. The window loop sends `SurfaceLost` and `Suspended`, then `window_lost`: the renderer **gives up its surface** (`Renderer::release_surface`) and keeps the GPU device, every image and the uploaded level. The app opens the **pause menu**, silences the sound at once (the background draws no frames), lets go of the held keys, and **saves the game** (`left_off.ss2save`, T03-127; not a co-op guest's, and not with the player dead): the system may close it there at any moment, and *Continue* then goes on from it. |
| The app is swiped away, or the system destroys its activity | `winit` does not report it. While there is no window the loop asks the activity (`SystemUi::is_gone`), ends when it is destroyed, and the entry point ends the process (T03-097), so the next start is a fresh one. Going to the background alone keeps the game. |
| The app comes back | A new window: `window_ready` puts a new surface on the same renderer (`attach_surface`); a device lost meanwhile is rebuilt by the existing recovery (the level is uploaded again from its generation number). The game stays paused until the player resumes. A **lost focus** alone (notification shade, a call, split screen) also opens the pause menu on a phone; on a PC it still changes nothing. |
| The phone's settings change | Android closes an activity and makes it anew when the size of the letters, the language or the system's colours change (Android 12 and newer: with the wallpaper, and with the dark theme in the evening), unless the manifest says that the app takes care of it. Ours would be gone (the row above), so the manifest names every such change (T03-126). It does so with a number in `crates/ss2-android/res/values/integers.xml`: the SDK we build with (35) has no name for two of them. Android 11 and older make every open app anew all the same when the player changes the look of the system itself (its accent colour, say). |
| Back | The Back key and gesture arrive as `BrowserBack`; `ss2_platform::input::back_button_event` turns them into the **Escape key**: the pause menu in play, one step back in the menus. |
| Full screen | `ss2-android/src/system_ui.rs` hides the status and navigation bars (sticky immersive: a swipe shows them for a moment) and asks for the picture to run under the display cut-out (`layoutInDisplayCutoutMode` short edges). Both are JNI calls posted to the Java UI thread (`AndroidApp::run_on_java_main_thread`), repeated whenever the focus returns, since the system shows its bars again after a dialog. A refused call is logged (`adb logcat -s SS2RS`) and ignored. |
| Safe insets | The cut-out's safe insets are read through `WindowInsets.getDisplayCutout()` (cached for half a second) and reach the window as `PlatformWindow::safe_insets()`. The HUD is laid out inside them (`HudMetrics::with_insets`); the touch controls are too (T03-009). The menus' 16:9 canvas keeps clear of them too (T03-071): it stays centred in the window where that is clear, moves aside only as far as a covered edge asks, and shrinks only when the safe area cannot hold it (`ScreenMetrics::scaled_in`, the one map of the renderer and the pointer); backgrounds still fill the window. On a PC, `SS2_SAFE_INSETS=left,top,right,bottom` (pixels) pretends a cut-out, for a look at the HUD and the menus. |
| Language and clock (T10-175) | `SystemUi::language` asks Java's default locale for its tag (`ru-RU`), once at the start, for the automatic choice of the game's language; `SystemUi::utc_offset_seconds` asks the default time zone for the dates of the save list. Without an answer: English, and dates in UTC. |
| Landscape | The manifest locks `sensorLandscape` (unchanged). |

## When the game fails (T03-122)

A phone shows no text window, and the log lies in the app's private storage. So the entry point (`ss2-android/src/lib.rs`):

- **looks back before the game starts.** On Android 11 and newer the system keeps how an app's last process ended
  (`ActivityManager.getHistoricalProcessExitReasons`); a crash (ours, or inside the graphics driver, which leaves no other trace),
  "isn't responding", or a process taken for its memory while it was in front is a fault. On every version a crash report of
  ours (`logs/crashes/crash-*.txt`) newer than the last one told is one too. Each fault is told once (`logs/report-told` has the
  time). Closing the game kills its process (T03-097), which the system records as a signal: signals are not counted.
- **says what happened after a run that failed** (the renderer could not start, the picture was lost, a panic), and waits for
  the answer. A panic used to leave the process behind, in which the game could not be opened again; it ends now as any other run.

A black, wrong or slow picture is no failure the app can see, so *Telegram Group* in the main menu asks with the same dialog
whether to open the group or to send a report of this run and the one before it (T03-123).

All of them show the phone's own dialog, not ours, so they work without our graphics. **Send report** writes the report to
`Download/SS2RS/ss2rs-report-<time>.txt` through the media store (Android 10 and newer, no permission needed) and opens the system's
list of apps to share it; on Android 8 and 9 a shortened text goes out as a message. **Nothing is sent by itself.** The report has the
version, the phone's model, the crash report, the text in the system's record of the crash, and the start and the end of the last
log. IP addresses and `tcp://` addresses are blanked; the names co-op players chose for themselves are not.

The words and the report are `ss2_app::report` (tested on a PC), the dialog and the sharing `Reports.java`, `src/report.rs` joins
them. **Untried on a device**: the dialog over the starting game, the record's contents on real phones, the share list.

## Touch (T03-004, T03-009)

Played on one phone so far (see "Phone play notes" below). The pure parts are in `ss2-platform` (`touch`, `touch_controls`), the glue in `ss2-app`
(`app_touch.rs`, `touch_overlay.rs`).

| What | How |
|---|---|
| Fingers | `winit` touches become `InputEvent::Touch`; `TouchTracker` follows each finger by id (slop, tap and long-press timing) and says who owns it. |
| Menus | The first finger is the mouse: landing presses the left button, moving drags (sliders), lifting releases (a tap is a click). On a screen with a list (levels, profiles, saves) a finger that drags up or down scrolls it instead, and a quick flick coasts on (`ss2_platform::touch_menu`, T03-051); a finger on the level list's scroll bar still drags the bar. Netricsa's page in a level scrolls by a finger anywhere off its button. The words name no keys (T03-112): what can be pressed at the bottom stands on a plate, a tap while the Controls tab waits for a key ends the wait and changes nothing. A cutscene is skipped by two taps anywhere (the first one says so). A tap that just misses a row of the level, profile or save list counts for it (within a third of a row or 4 mm), never at the cost of "back"; with the touch controls on the menus are laid out for a thumb (T03-106): nothing pressed is under 7 mm (the density is the system's scale factor, or `SS2_PPI` says what it is), lists show fewer rows and scroll by a drag (the title shows five lines with `^` and `v`; a page of options four rows; the set-up its boxes above two buttons), the pause and game-over menus use two columns, and the drag along an options page waits for the lift so it moves no slider. The touch keyboard's keys are 6.1 mm. `SS2_TOUCH=1 SS2_PPI=395 ss2-app --screenshot ...` renders the phone's menus on a PC. |
| In a level | The left half is a floating move stick (it appears where the finger lands, fed in as the left stick of a pad), the right half a look pad (fed in as mouse motion, so the look-sensitivity and invert options apply), plus buttons for fire, alt-fire, jump, duck, use, grenade, run, previous and next weapon, Netricsa and pause. A button sends the first binding the player has for its action; pause is Escape. The controls sit inside the display cut-out insets. |
| Second fire (T03-105) | It does something only with the sniper rifle (its scope), with a combo weapon in each hand (the left one), in a vehicle with a second gun, and for a dead co-op player (the next teammate's view). Only then is there a button, with a scope on it for the rifle; otherwise there is none. RUN has the place under the thumb beside FIRE. |
| Switches (T03-105) | Three buttons stay on after a tap and are lit while they are: **RUN** (until the next tap, also through a stop or a pause; whatever "Sprint" says on the Accessibility page, which is for keys), **the combo weapons' button** between the weapon arrows (a weapon in each hand, or back to one) and, while that is on, **the left hand's button**: the weapon arrows then choose the left hand's weapon, until it is tapped again or a shot is fired. Taking the second weapon turns it on by itself. RUN is there only when the game allows sprinting ("Enable sprinting"), the combo button only with "Combo weapons" on: both are off unless the player turns them on, as in the original. |
| Places and sizes (T03-105, T03-151) | Options, Game options, Controls, **MOVE AND RESIZE BUTTONS**: every button and the stick can be dragged anywhere (`ss2_platform::touch_edit`, `app_touch_edit.rs`), over the HUD of the paused game when there is one. DONE keeps the places and sizes, RESET puts all back to the usual ones, CANCEL or Back changes nothing. The half of the screen the stick rests in is the one it steers from. The control a finger touched last is the selected one (it is drawn lit); the **-** and **+** buttons under DONE/RESET/CANCEL step its size by a tenth (they are faint while nothing is selected or the end of the range is reached), and a second finger on the control the first one holds pinches it. A size is a factor from 0.5 to 2 on top of the overall size row, and the control keeps its centre (held whole inside the usable screen); its hit area and, for the stick, the radius the push is measured in follow. The places are the table `[layout]` of `touch.toml` (`fire = [0.9, 0.7]`: the centre in shares of the usable screen, of the right-handed layout), the sizes the table `[sizes]` (`fire = 1.3`; 1 is not written; a wrong entry is passed over, a number out of range is brought into it). A file of 0.1.3 has no such table and reads as before; 0.1.3 reading the new file ignores the table. To see the screen without a phone: `SS2_SHOT_TOUCH=edit`. |
| Ready-made layouts (T03-073) | A third row of the same screen has **COMPACT** and **LARGE**, and **UNDO**. Each fills the places and sizes of every control (`ss2_platform::touch_preset`) with the usual layout drawn nearer its corners and a little smaller (0.85), or farther and bigger (1.25), made for the screen it is chosen on and for the overall size row: when the screen has no room for the wanted size (a 4:3 tablet fits 1.2), it is the largest step that fits, so no control is off the screen or on another. It is no setting of its own: what is kept is the same `[layout]` and `[sizes]` tables, so every control can be moved or resized from it and 0.1.4 reads the file. When the player changes the size row or the hand afterwards, every control that still stands where the ready-made layout put it is put where that layout has it at the new size and hand (`TouchControls::layout_for`, T03-153); what the player moved stays. The screen's own buttons look for a place clear of the controls and get smaller where there is none (on a 4:3 screen LARGE leaves room for DONE, RESET and CANCEL only). The left-handed layout (a row of its own) mirrors it with the rest; the arrows and the combo button along the top keep their sides, as in the usual layout. The usual layout is RESET. Choosing one, or RESET, keeps what it replaced for **UNDO** (faint while there is nothing to put back), and CANCEL leaves all as it was, so a stray tap loses nothing. Stills: `SS2_SHOT_TOUCH=edit:compact`, `edit:large`, `edit:undo`. |
| Tick under a button (T03-073) | A short tick when a finger lands on a button (not the stick, not the look pad, not again while it is held; one for the frame however many went down): `SystemUi::haptic_tick`, which `ss2-android` answers with `View.performHapticFeedback(VIRTUAL_KEY)` on the decor view, posted to the Java UI thread (the frame does not wait for it). No permission and no Java: the call follows the player's own touch vibration setting, so nothing is felt when that is off. If the system refuses (an exception), one line is logged and none is asked for again. Row **Touch button vibration** (on unless set), `haptics` in `touch.toml`, `SS2_TOUCH_HAPTICS` in the environment. |
| Edges and taps (T03-144) | The stick pushes from where the finger **landed**, not from the middle of its base: near an edge or the notch the base is held inside the safe area, and the old push from the finger to that base made the player run at once. While a level is in play with the touch controls, the app asks Android (`View.setSystemGestureExclusionRects`, Android 10 up, `SystemUi::keep_edge_swipes`) to keep its Back swipe off the lower 200 dp (the most the system allows) of the left and right edges, 48 dp wide, and gives that back in the menus. A tap on Netricsa's page switches its left box (a mouse's click there); CHAT, MARK and SCORE (the players' scores, T03-161) are pressed by a tap that lands and lifts on them, and a drag from them is the stick or the look pad. The finger that brings the controls back after a gamepad is a landing like any other; the touch stick and a pad's left stick are added, not one variable. **The rounded corners** (API 31 `getRoundedCorner`) are not read: the safe insets are four rectangles, so a corner would have to shrink every control along its whole edge. |
| Pictures (T03-094) | Each button and both parts of the stick are their own drawing, `crates/ss2-app/assets/touch/*.svg`, with an idle and a pressed look in the same file (the groups of class `idle` and `pressed`; the view box is 256 wide and the finger's circle has radius 96 in it). `ss2-app/src/touch_art.rs` turns them into textures of exactly the pixels they cover and does it again only when a control's size changes. Shapes only: no text elements, the rasteriser is built without fonts. A picture that cannot be made leaves the plain disc with its word. To see them all without a phone: `SS2_SHOT_TOUCH=1 ss2-app --screenshot main out.png --size 2400x1080` (`SS2_SHOT_TOUCH=held` for the pressed look; the `SS2_TOUCH_*` settings apply). In the left-handed layout the two weapon buttons at the top keep their sides, because their arrows point left and right. |
| Switch on | Always on Android. On a PC set `SS2_TOUCH=1`: the mouse then stands in for one finger in a level and the cursor is not captured. |
| Look | `touch.toml` beside the settings file: `enabled`, `scale` (0.6 to 1.4), `opacity` (0.1 to 1, 0.75 unless set), `left_handed`, `look_gain`, `haptics`; the environment (`SS2_TOUCH_SCALE`, `SS2_TOUCH_OPACITY`, `SS2_TOUCH_LEFT`, `SS2_TOUCH_LOOK`, `SS2_TOUCH_HAPTICS`) wins over the file. The same values are rows (size, opacity, left-handed layout, look speed, button vibration) on the **Controls** page of the options screen, shown only while the touch controls are on; a change applies at once and is written to `touch.toml`. The ready-made layouts and the tick are the two rows above; whether they suit a thumb is for a person with a phone (T03-073). |

### A gamepad (T03-111)

An attached gamepad (Bluetooth or cable) works the menus and the game with the buttons of `docs/PLAYING.md`; how it is read is in
[GAMEPADS.md](GAMEPADS.md). While it is used the touch controls are not shown; a finger brings them back. The screen no longer goes dark
while the game is in front (`FLAG_KEEP_SCREEN_ON`), pad or not, except over a menu, a paused level or its statistics that nobody has
touched for two minutes (T03-168, `screen_rest.rs`): then the phone's own time for the screen counts. An import, a level that loads,
a film and a co-op game keep it on.

### Typing (T10-153)

With the touch controls on, every text field brings up a keyboard of our own over the lower part of the screen
(`ss2_ui::touch_keyboard`, `app_keyboard.rs`): the address of a co-op game, the names of players, profiles and saves, the data
folder and the chat, which has a CHAT button in a co-op game. ENTER takes the text, "cancel" drops it, a held "delete"
repeats. It types Latin and, since T03-146, Russian (a page of ЙЦУКЕН letters; Ё and Ъ have no key of their own because the game's fonts lack them, but a held Е or Ь offers them, as every letter offers its other forms (T10-200),
and a game in Russian starts on that page); the page key cycles the pages, a "paste" key pastes the clipboard (up to 400 characters,
the same read as the co-op address paste), and "cancel" stands in the top-right corner, far from the page key. The address and port
of a co-op game take Latin only. Other scripts still need the system keyboard (T03-021). With a finger (the touch controls on) the
keys are at least 7 mm high, and the keyboard keeps about 3 mm off the bottom and the sides, so that the Back swipe (whose exclusion
strips cover the lower 200 dp of both edges, kept on while the keyboard is up) does not take a key; the popup that asks for a name
stands above it. Names are limited by characters (not bytes) in the interface, a long Russian name is clipped at a character
boundary by `ClientConfig::new` and the discovery packet, and the letters the font lacks are drawn as stand-in letters (T10-169),
so the wire and the saves are unchanged. The password field shows what is typed, as before. For a finger the loading screen's
tap starts the level on the lift (a drag scrolls the description), Back does nothing while the campaign's next level loads or
while a co-op guest's statistics wait for the host (the button leaves), and the slop of a tap is 8 dp. Not tried on a phone.
To see it on a PC: `SS2_SHOT_KEYBOARD=1 SS2_SHOT_COOP=address ss2-app --screenshot main out.png --size 2400x1080`
(`SS2_SHOT_KEYBOARD=ru` or `sym` for the other pages, `hold` for the forms of a held letter (T10-200); `SS2_TOUCH=1 SS2_PPI=446` makes it the phone's).

## GPU notes (Mali)

First run on a POCO X6 Pro (Mali-G615 MC6, Vulkan through wgpu): surface formats `Rgba8UnormSrgb`, `Rgba8Unorm`, `Rgba16Float`,
`Rgb10a2Unorm`; the only feature the device gets is `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`; `max_texture_dimension_2d` 8192,
`max_sampled_textures_per_shader_stage` 16, `max_uniform_buffer_binding_size` 65536, `max_storage_buffer_binding_size` 128 MiB; MSAA 4x
and 8x only. The first picture was far too bright with junk on screen.

**Block compression (T04-130, the cause).** The game's textures are BC1/BC2/BC3 (DXT). A Mali (like most phone GPUs) has no BC support,
so `TEXTURE_COMPRESSION_BC` is absent. The app's upload paths used to replace every texture the GPU could not take by a white 1x1 one, so
the whole level was white times the lightmaps (2x modulate): "super bright". The renderer now decodes BC1/2/3 to RGBA8 on upload (every
mip level, cube maps too) when the device lacks the feature, and `SS2_NO_BC=1` forces that path on any machine (a PC run then looks like
the phone's). The cost is memory and upload time: on the desktop, `1_1_jungle` is 566 textures, 54.5 MiB native and 289.9 MiB decoded
(upload 68 ms against 958 ms in a release build); `1_2_ApproachingVillage` 43.2 MiB against 268.6 MiB. The log line `world textures: ...`
after each level upload says what it came to. `SS2_TEXTURE_MAX_SIDE=512` (a power of two, 64 or more; default 2048) drops the top mip levels of
decoded textures (147.9 MiB in the jungle), and past a budget of decoded textures (`SS2_TEXTURE_BUDGET_MIB`, default 384) the cap falls to 512 and then 256 for the rest, so a big level degrades instead of exhausting memory. The first phone log showed `textures_replaced: 342` for `1_2_ApproachingVillage` (the replaced ones were white); that count is 0 now. 
**Passes (T04-177).** A phone's chip draws in tiles: between two passes over one picture all of it goes to the phone's memory and back. So the
depth is thrown away wherever nobody reads it, and the world at its smaller size is stretched over the screen in the pass of the interface, not in one
of its own (21 MB less in a frame at 2400 by 1080; the gain is not measured on a phone).

**Opaque textures as ASTC (T04-176).** Three quarters of the game's compressed bytes are BC1, and unpacked they make nearly nine tenths, for
BC1 grows eightfold. No BC1 texture of the install has a transparent texel, and such a block is two colours and the steps between
them, which an ASTC block of 4 x 4 texels can say as well. So where the device reads ASTC (nearly every phone does) the renderer rewrites those blocks
(`ss2-render/src/astc.rs`): no search, no texel more than 2 of 255 off (checked on an Intel UHD 770, which reads ASTC), a quarter of the
unpacked size. BC2 and BC3 have more steps of alpha than such a block has room for beside its colours, so they are still unpacked, and so is a mod's
BC1 texture with a transparent texel. Measured over the 58 levels at their start, `SS2_GPU_LIMITS=mali` on that chip, with against
without: 86 MiB of textures against 190 on average, 135 against 294 at most; 0.25 s to send them against 0.64 s. The pictures were compared
pixel by pixel (no anti-aliasing): on average 99.7 % of a picture's pixels are within 1 of 255, 98 % in the worst level, and hardly any (under
0.01 %) is off by more than 3. Two levels have more: in `dm_cliff` the unpacked textures ran over the budget, so the player's hands were
blurred, and the new picture is the one that matches a PC's; in `6_5_bossarena` a bump map (a texture of directions) shifts a reflection in a wall by
less than a pixel, some 30 pixels in all.
**The speed on a phone is not measured.** On the Intel chip the pass that draws the world takes 7 to 14 % longer with ASTC than with
unpacked textures (9.97 ms against 9.29 in the jungle). For the Mali, Arm's *GPU Best Practices* (revision 3.4, 8.4 "Texture sampling
performance") does not have ASTC among the formats that take extra cycles and names it first for textures that do not change; it also says that
filtering at a lower precision (`VK_EXT_astc_decode_mode`, which wgpu does not offer) would be faster still. `SS2_NO_ASTC=1` unpacks everything as before, to compare.

**Colour space (T04-131, not a cause).** The surface rule takes the first non-sRGB format, which is `Rgba8Unorm` on the phone and `Bgra8Unorm`
on a PC; on an sRGB target every pass draws into the stored (non-sRGB) view and the shaders convert themselves. `SS2_SURFACE_FORMAT=rgba8unorm|rgba8unormsrgb|bgra8unorm|bgra8unormsrgb`
forces a format (a window only when its surface offers it; an offscreen capture always) and the start logs `colour target format`. All four
give the same level screenshot on the desktop byte for byte, so the brightness was the white textures above and not the format.

**Limits (T04-132).** The device is asked for wgpu's default limits first (the Mali gives them), the downlevel set second. The start logs every
limit the renderer uses and a `GPU limits:` warning for anything below what it needs: nine sampled textures in one pass (the layered
ground; the Mali has 16), 16 KiB of uniform binding (the 256 skin matrices; the Mali has 64 KiB, even the downlevel 16 KiB is enough),
a 2048 texture side, and 2x multisampling (the Mali offers 4x and 8x only: a 2x option falls back to no multisampling, never an error).
To hold a PC to a phone's numbers set `SS2_GPU_LIMITS=mali` (the phone's limits, no block compression but ASTC where the PC has it, 4x and 8x only), `downlevel` (OpenGL ES 3.1) or `least` (OpenGL ES 3.0);
`SS2_NO_BC=1` and `SS2_SURFACE_FORMAT` combine with it. A whole run of `1_1_jungle` and `1_2_ApproachingVillage` under both profiles gives no
validation error and the same picture.

## Phone play notes (T03-090 to T03-092, 2026-12-19)

**2027-01-02: the owner, who plays on a phone, finds Android "totally fine".** The roadmap lines that waited for that (T03-050, T03-072, T03-073, T03-092,
T03-093, T09-327) are closed; the notes below are from the first session and were not measured again.

First measurements on a POCO X6 Pro (Dimensity 8300 class CPU with 4 big and 4 little cores, Mali-G615 MC6, Android 16, a 2712 by 1220
screen at up to 120 Hz), the APK of the `android` profile, `1_2_ApproachingVillage` / M'Keke Village from the campaign start. Taken from
`adb logcat -s SS2RS`; nothing was taken from the owner's play beyond reading the log.

**Audio (T03-090).** The sound device is opened through `cpal` on AAudio: `Default Device at 48000 Hz, 2 channels`, the driver's own buffer,
the engine mixing at 44.1 kHz and converting. The mixer thread (`ss2-audio-mixer`) renders ahead into a ring and the device callback only
copies from it, so the callback itself was never the problem. What happened: the mixer thread ran at the default priority while the app
loaded the game data and the first level on the other threads, and was kept away for longer than the mix-ahead lasted.
Before: the device ran dry three times in the first ten seconds after opening (the log's `audio underrun: mix-ahead is now 50, 60, 70 ms`),
every run, while the menu was still loading. After: the mixer thread asks for `nice -16` (Android's own audio priority) and the decoder
thread for `-8` (`ss2-audio/src/priority.rs`; the log says `Mixer thread priority set to nice -16`, the phone accepted it), and a phone starts with
120 ms of mix-ahead (growing to 400 ms) instead of 40 ms (growing to 200 ms). Result in the first 85 seconds of a run that included the level load and
fighting: one dry callback out of 408 in the first ten seconds, none after, and no growth of the mix-ahead. The engine also logs
`audio: the device ran dry in N of M callbacks in the last 10 s` whenever that happens, on every platform. Not measured: a full minute with the
phone in the owner's hands for other apps, other Android versions, a Bluetooth output (a different latency).

**Frame time (T03-091).** Every ten seconds of play the log gets one line, on every platform:
`frame time: 719 frames in 10.0 s of play, 71.8 fps; ms avg 13.92, p95 16.30, max 25.30; render scale 0.65, 4x MSAA`.
The numbers here are the state *before* the phone defaults below (Medium tier picked from the adapter, render scale ceiling 0.85 with
dynamic resolution, 4x MSAA from the PC options): about 70 fps (avg 13.9 to 14.5 ms, p95 16.3 to 17.3 ms, worst 25 to 26 ms in steady
state), dynamic resolution settled at a render scale of 0.60 to 0.65. Level entry costs one slow frame (237 ms, 214 of it uploading the
textures that block compression decoding made 168 MiB); a second 78 ms frame follows a few seconds later. The 4x MSAA at 2712 by 1220 is the
obvious cost, so a phone now starts with **no MSAA** (`ANDROID_DEFAULT_LEVEL`, the install's PC value is not followed; the player's choice on
the options screen is) and a **render scale ceiling of 0.75** (`phone_default_quality`; dynamic resolution may go lower). **These two defaults were
written and unit tested but not run on the phone**: there are no after numbers yet (T03-091).

**Even frames (T03-129).** About 70 frames a second on a screen that shows 120 pictures means that some frames stay for one of them and some for
two, which looks uneven however high the number is, and warms the phone. So a phone starts with a **limit of 60 frames a second** (it had none; a
"no limit" in an options file of an older version was never chosen and becomes 60, one that is chosen from now on stays), and the window asks
Android for the lowest refresh rate that shows each of the limit's frames for equally long (`refresh_for`: 60 for 60 and for 30, 90 for 90, the
system's own choice without a limit). Where the screen then shows no more than the limit, its own sync paces the game and the game does not
wait beside it (`frame_limit::ScreenRate`); where Android does not follow (its battery saver, the player's own setting), the game's own limit
holds as on a PC. The render scale does not take a frame that is on time for a slow one (`gpu_scale::ScaleInput`). **Not seen on a phone:** the
emulator's screen has 60 only.

**Touch (T03-092, partly).** Seen on the screen: the controls are drawn inside the cut-out insets (stick, RUN, JUMP, DUCK, FIRE, ALT, NADE, USE,
weapon arrows, NET, pause), a swipe on the right half turned the camera, a tap on FIRE fired (`weapon fired` in the log). `adb input` is
single-touch only, so move plus look at once was left to the unit tests. Found: the pause button covered the lives icon and USE covered the
grenade count; the pause button now sits left of NET at the top right and USE moved up beside the arc of buttons (the existing layout test, no two
buttons overlap at any size, still passes). **Not done**: pause menu, new game from the main menu by touch, menu row hit areas (T03-071,
T03-072) and killing an enemy in `1_1_jungle` by touch; a screenshot suggested the floating stick knob stayed drawn after the finger had gone,
which was not looked into.

## What is left

Roadmap track T03: a run on the emulator and a device, the AAB and a release key (T03-070); the data import on a device (T03-063) and its
follow-ups (T03-060 to T03-062, T03-064); a run of the lifecycle work above on a device (T03-050); touch follow-ups (T03-071 to T03-073); input glue and `GameActivity` for the soft keyboard (T03-021); signing and policy notes (T03-024);
thermal and memory behaviour (T03-022, T03-023). The renderer's Vulkan path, the audio device (`cpal`, AAudio) and the
frame time on a phone are now seen ("Phone play notes" above).

## The icon

`crates/ss2-app/assets/app_icon.svg` is the drawing. The launcher's pictures in `crates/ss2-android/res` are made from it; after a change run
`cargo test -p ss2-app --lib write_the_android_pictures -- --ignored` and commit them.

## "Isn't responding"

Android shows that window when a touch or a key has waited five seconds. What the app was doing then is on record, with the phone on USB:
`adb shell dumpsys activity exit-info io.github.ihorihorevych.ss2rs`, `adb shell dumpsys dropbox --print data_app_anr` (every thread's stack; look
for `android_main`). The release library has no names: build the same commit with `CARGO_PROFILE_ANDROID_STRIP=none` and
`CARGO_PROFILE_ANDROID_DEBUG=line-tables-only` and give the addresses to the NDK's `llvm-symbolizer`. Work on the game's thread that takes
longer than a moment belongs on another thread or in steps over several frames (`ss2-app/src/app_entry.rs`).
