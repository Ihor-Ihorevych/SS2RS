# Install and point SS2RS at your game data

> **Status: a beta.** The single-player campaign runs from the first level and co-op works over a network
> (see the [FAQ](faq.md#what-works-today)). Anything marked **planned** is a roadmap task that does not exist in the
> code today.

## In short

You need your own copy of *Serious Sam 2* for the PC.

**On a PC**

1. Download the package for your system from [Releases](https://github.com/Ihor-Ihorevych/SS2RS/releases) and unpack it
   anywhere you can write.
2. Start `ss2-app`. The first time, it lists the Serious Sam 2 folders it finds: choose yours, then "Use this folder". When it
   finds none, type or paste the path, or drop the folder on the window. On Linux, if a double click does nothing (some file managers start no programs), open a
   terminal in the unpacked folder and type `./ss2-app`. On a Mac, see [Troubleshooting](troubleshooting.md) when it is not
   opened because Apple cannot check it.

**Getting the files on Linux or a Mac.** On Linux, install Serious Sam 2 in Steam as usual: SS2RS finds it. Steam for the Mac
does not offer the game. Copy the folder with the `.gro` files from a Windows PC to `Games/Serious Sam 2` in your home folder,
where SS2RS looks, or let Valve's [SteamCMD](https://developer.valvesoftware.com/wiki/SteamCMD) download your own copy there (put in
your Steam name; nobody has told us yet whether this works for this game):

```
steamcmd +@sSteamCmdForcePlatformType windows +force_install_dir "$HOME/Games/Serious Sam 2" +login YOUR_STEAM_NAME +app_update 204340 validate +quit
```

A copy inside a CrossOver bottle is found too.

**On an Android phone** (Android 8 or newer, experimental)

1. Download the `.apk` file from [Releases](https://github.com/Ihor-Ihorevych/SS2RS/releases) on the phone and open it.
   Android asks whether you allow installs from there.
2. Copy your whole Serious Sam 2 folder, about 3 GB, into the phone's main storage, next to `DCIM` and `Download`, and name it
   `SeriousSam2`. With a USB cable, choose "File transfer" on the phone. The game itself is in the `.gro` files; the `Content`
   folder beside them holds your mods and, in a Russian or other language copy, the language. Without it the game is in English.
3. Start the game, tap **Allow access to all files** and switch it on. The game finds the folder by itself.

Android 10 has no such switch. There, tap **Choose game folder** in the game and pick the folder (or one that holds the ZIP
described below): the game copies the files into the app, which needs about 3 GB more.

Instead of steps 2 and 3 you can pack your Serious Sam 2 folder into one ZIP file (without a password) and copy that to the
phone, for example into `Download`. After step 3's **Allow access to all files** the game finds the ZIP and unpacks it into the app.
Without that access, put the ZIP into a folder of its own, tap **Choose game folder** and pick that folder. While it unpacks, both
need room, about 6 GB; afterwards you can delete the ZIP. This needs a version newer than 0.1.6.

If something goes wrong: [Troubleshooting](troubleshooting.md).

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

The game checks the folder when you choose it and says what is missing. A checker for the command line, `ss2-doctor` (T11-013),
lists the archives, tells you which are missing or damaged and reports the patch level from the newest patch file name. It is
not in the packages; from a source checkout run `cargo run -p ss2-vfs --bin ss2-doctor -- <folder>`.

With `--mod <Name>` (or `--all-mods`) the same command also checks the mods in `Content/<Name>/` of the install: missing
files, bad references, version mismatch and files that two mods both replace. What it checks, and what it does not,
is in [Mod validation](../MOD_VALIDATION.md).

## Platforms

- **PC first:** Windows, then Linux and macOS ([README](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/README.md)).
- **Windows version:** Windows 10 or later (64-bit). The program declares this and per-monitor high-DPI support in its
  manifest, so on a high-resolution screen with display scaling the window is sharp, not stretched.
- **Linux:** glibc 2.35 or newer, for example Ubuntu 22.04 or Debian 12. The package of 0.1.0 alone needs glibc 2.43 (Ubuntu
  26.04).
- **Android:** experimental, Android 8 or newer. One APK for arm64 phones and x86_64 devices; it reads your `.gro` files from
  a folder on the phone, or copies them into its own. Tried on one phone only; the details are in
  [`docs/ANDROID.md`](../ANDROID.md).
- Other platforms (iOS and others) are planned for later.

## Where to get a build

Versioned releases are on [GitHub Releases](https://github.com/Ihor-Ihorevych/SS2RS/releases). The newest one listed there is
the one to take. All of them so far are a beta; what is still missing for 1.0 is in [PC_1_0_CHECKLIST.md](../PC_1_0_CHECKLIST.md). When a newer release is out,
the game says so in the main menu and, if you say yes, downloads it and restarts (on Android the browser opens the APK).

There is also the [`nightly` pre-release](https://github.com/Ihor-Ihorevych/SS2RS/releases/tag/nightly): an automatic build of `main`
with the same packages. It has the newest changes and can be broken: take the release unless you want to try something that is
not in it yet.

The packages are Windows (zip), Linux and macOS on Apple silicon (tar.gz), an Android APK and a `SHA256SUMS` file. No game
content is in them. They are **unsigned** until 1.0, so Windows or macOS may show a warning.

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

- **Choose the folder that contains the `.gro` files.** On the first-run screen a folder just above it, a folder inside it or
  a file in it will do as well: the game finds the right one. `SS2_DATA_DIR` and `--data` must name the folder itself.
- **Mods stay where the original keeps them**, in `Content/<Name>/` inside the install. Nothing else in the sub-folders is read.
- **Do not add other `.gro` files** to this folder. Every `.gro` file directly inside is loaded.
- **Do not rename, re-zip or edit the archives.** Archives are loaded base first, then patches in
  numeric order, and a later archive replaces an earlier file with the same path. Renaming a patch can
  change which copy wins.

## Pointing SS2RS at the data without the first-run screen

The first-run screen remembers the folder you choose, so most players need nothing from here on. For tools, tests and scripts,
set the environment variable **`SS2_DATA_DIR`** to the folder with the `.gro` files, or pass `--data <folder>` to `ss2-app` and
`gro-tool`.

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
