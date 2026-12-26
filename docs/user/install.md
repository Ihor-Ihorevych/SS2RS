# Install and point SS2RS at your game data

> **Status: playable, not finished.** The single-player campaign runs from the first level and co-op
> works over a network (see the [FAQ](faq.md#what-works-today)). The first release, 0.1.0, is a
> beta; there are nightly builds too, or build from source. Anything marked **planned** is a roadmap task that does
> not exist in the code today.

## What SS2RS is

SS2RS is an open-source engine, written in Rust, that is meant to play *Serious Sam 2* using the
data files of **your own copy** of the game. Its behaviour is re-created from observation and written
specifications under a [clean-room process](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/CLEANROOM.md).

It is an **unofficial** project. It is not affiliated with, endorsed by or sponsored by Croteam or
Devolver Digital. "Serious Sam" and "Serious Engine" are trademarks of their owners
([NOTICE](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/NOTICE)).

## What SS2RS is not

- **Not a copy of the game.** It ships no game content: no archives, models, textures, sounds,
  movies, levels or game executables. The README and the NOTICE file say so.
- **Not a way to get the game.** You need your own legally obtained copy of Serious Sam 2. The
  project does not provide one.
- **Not finished.** The campaign, co-op and data mods play, with known rough spots (the README lists them).

## Supported game versions

The only install the project documents is the **retail PC copy patched to 1.0**, as read by the
project's tools. The [install inventory](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/re/inventory.md)
lists 14 `.gro` archives:

- three base archives, `All_PC_01.gro`, `All_PC_02.gro` and `All_PC_03.gro`;
- two movie archives, `Movies_PC_01.gro` and `Movies_PC_02.gro`;
- nine patch archives, named `Patch_02_*.gro`, the newest being `Patch_02_100_800000.gro`.

No document says that other editions, storefront copies or other patch levels work. Those are not
verified. The [crash report template](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/.github/ISSUE_TEMPLATE/crash.md)
asks for the store, version and patch level so the project can collect that information.

A checker for the folder exists: `ss2-doctor <folder>` (T11-013) lists the archives, tells you which are missing or damaged
and reports the patch level from the newest patch file name. Whether the download archives hold it is not checked here; from a source checkout run
`cargo run -p ss2-vfs --bin ss2-doctor -- <folder>`. The first-run wizard (T10-019, shown by the window since T10-019b) finds the install by itself when it can (see [First run](../FIRST_RUN.md)).

With `--mod <Name>` (or `--all-mods`) the same command also checks the mods in `Content/<Name>/` of the install: missing
files, bad references, version mismatch and files that two mods both replace. What it checks, and what it does not,
is in [Mod validation](../MOD_VALIDATION.md).

## Platforms

- **PC first:** Windows, then Linux and macOS ([README](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/README.md)).
- **Windows version:** Windows 10 or later (64-bit). The program declares this and per-monitor high-DPI support in its
  manifest, so on a high-resolution screen with display scaling the window is sharp, not stretched.
- **Android:** started on 2026-12-19; the nightly build holds a debug-signed APK (arm64 phones and the x86_64
  emulator) that reads or imports your game data. Tried on one phone only; see [`docs/ANDROID.md`](../ANDROID.md).
  Other platforms (iOS and others) are planned for later.

## Where to get a build

Versioned releases are on [GitHub Releases](https://github.com/Ihor-Ihorevych/SS2RS/releases). The first is **0.1.0**, a
beta; what is still missing for 1.0 is in [PC_1_0_CHECKLIST.md](../PC_1_0_CHECKLIST.md). When a newer release is out,
the game says so in the main menu and, if you say yes, downloads it and restarts (on Android the browser opens the APK).

There is also the [`nightly` pre-release](https://github.com/Ihor-Ihorevych/SS2RS/releases/tag/nightly): an automatic build of `main`
with packages for Windows (zip), Linux and macOS (Apple silicon) (tar.gz), an Android APK and a
`SHA256SUMS` file. No game content is in them. Unpack, then run `ss2-app` with `SS2_DATA_DIR` pointing at
your own install (or pick the folder in the first-run screen). Nightly builds can be broken, and they are
**unsigned**, so Windows or macOS may show a warning.

Or build from source; the tools and the pinned Rust version are listed in [DEV_TOOLS.md](../DEV_TOOLS.md):

```
cargo run --release -p ss2-app
```

## What a valid install folder looks like

SS2RS reads the `.gro` archives **directly inside** the folder you give it. The folder must contain
the archives themselves, as the game installs them:

- `All_PC_01.gro`, `All_PC_02.gro`, `All_PC_03.gro` (base data);
- `Movies_PC_01.gro`, `Movies_PC_02.gro` (movies);
- `Patch_02_*.gro` (patches; keep all of them).

Things to check:

- **Point at the folder that contains the `.gro` files**, not at the `Serious Sam 2` folder above it.
  A parent folder without archives directly inside is rejected with a message that asks for the folder
  containing `All_PC_01.gro`.
- **Sub-folders are ignored.** The `Content` folder and mod folders inside the install are not read.
- **Do not add other `.gro` files** to this folder. Every `.gro` file directly inside is loaded.
- **Do not rename, re-zip or edit the archives.** Archives are loaded base first, then patches in
  numeric order, and a later archive replaces an earlier file with the same path. Renaming a patch can
  change which copy wins.

## Pointing SS2RS at the data (today)

Set the environment variable **`SS2_DATA_DIR`** to the folder with the `.gro` files. The tools and the
data-gated tests read this variable. You can also pass the folder to `gro-tool` with `--data`.

Windows (PowerShell, for the current session):

```
$env:SS2_DATA_DIR = "C:\path\to\folder-with-All_PC_01.gro"
```

Linux and macOS:

```
export SS2_DATA_DIR=/path/to/folder-with-All_PC_01.gro
```

Then, from a source checkout, check that the archives are read:

```
cargo run -p gro-tool -- stats
```

`ss2-app` reads the data too: with `SS2_DATA_DIR` set (or `--data <folder>`, or the folder remembered from the
first-run screen) its menu starts a campaign, loads a save or opens a level:

```
cargo run --release -p ss2-app                        # the menu
cargo run --release -p ss2-app -- --level 1_1_jungle  # straight into a level
```

How the first-run screen finds the install (Steam libraries, the usual GOG and disc places,
`SS2_DATA_DIR`, the current folder), checks it with the same code as `ss2-doctor`, warns about a patch level
older than 2.100 and remembers the choice in `data_location.toml` in the config folder: [First run](../FIRST_RUN.md).

## Checking that the program starts

Without game data, the program shows the first-run screen or a placeholder menu; this can still be checked:

```
cargo run -p ss2-app -- --smoke-frames 5
```

This opens the window, renders five frames and exits. If it fails, see
[troubleshooting](troubleshooting.md).

## Screenshots

Press **F12** in the interactive window to save a PNG at the current framebuffer size. Look in
the app's saves directory under `screenshots/`. In portable mode this is
`ss2-data/saves/screenshots/` next to the executable. The log records the saved path or a capture
error.

To capture a menu screen from the command line, run
`ss2-app --screenshot main menu.png --size 1280x720`. The other screen names are `options`,
`pause` and `about`.
