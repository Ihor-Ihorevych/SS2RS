# SS2RS

An open-source, clean-room rewrite in **Rust** of the engine that runs *Serious Sam 2*. It loads **your own copy** of the game's data and aims to play the game the way the original does — with a new, server-authoritative **co-op** netcode.

**Website: [serioussam2rs.duckdns.org](https://serioussam2rs.duckdns.org/)**, with the downloads and how to start.

<p align="center">
  <img src="docs/images/screenshots/jungle.jpg" alt="The jungle, level 1_1: soldiers pour out of the skull cave" width="48%">
  <img src="docs/images/screenshots/chifang-bridge.jpg" alt="Chifang suburbs, level 3_1: fighters on the bridge" width="48%">
</p>

> **Status: beta (0.1.9).** The campaign runs from the first level on, and most levels have been played through by hand and work. What is left is **polish, mostly in level scripts and special moments** (see [Known rough spots](#known-rough-spots)). Co-op over the network is playable but young ([co-op guide](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/COOP.md)).

## Screenshots

Fights rendered by SS2RS (31 December 2026) from a Serious Sam 2 install, on the ultra preset: levels 1_1 and 3_1 above, then 5_3, 1_5, 3_1 and 7_3. A script holds the gun. The levels, art and characters belong to Croteam and Devolver Digital and are shown only to illustrate what the engine does. The repository still ships no game files.

<p align="center">
  <img src="docs/images/screenshots/town.jpg" alt="The town, level 5_3" width="48%">
  <img src="docs/images/screenshots/city.jpg" alt="The city suburbs, level 1_5" width="48%">
  <img src="docs/images/screenshots/chifang-square.jpg" alt="Chifang suburbs, level 3_1" width="48%">
  <img src="docs/images/screenshots/desert-arena.jpg" alt="The desert stadium, level 7_3" width="48%">
</p>

## What it is — and is not

- A new engine written in Rust (`wgpu` renderer, own simulation and netcode), **PC first** (Windows, then Linux/macOS). An Android build exists and is experimental.
- **Not** a copy of Croteam's code. Behavior is re-created from observation and written specs under a [clean-room process](CLEANROOM.md).
- **Not** shipping any game content. You need your own legally obtained Serious Sam 2 install; the engine will read it from a folder you point it at (`SS2_DATA_DIR`).
- **Not** affiliated with, endorsed by, or sponsored by Croteam or Devolver Digital. "Serious Sam" and "Serious Engine" are trademarks of their respective owners.

## Play it

You need your own, legally obtained copy of *Serious Sam 2*.

**On a PC:**

1. Download the package for your system from [Releases](https://github.com/Ihor-Ihorevych/SS2RS/releases) and unpack it (on Windows: right-click the zip, "Extract All") anywhere you can write, for example your Documents folder.
2. Start `ss2-app` (on Windows `ss2-app.exe`, with a second window of text beside the game: it shows the log, and closing it closes the game). The first time, it lists the Serious Sam 2 folders it finds: choose yours, then "Use this folder". When it finds none, type or paste the folder's path, or drop the folder on the window.

**On an Android phone** (experimental; Android 8 or newer, about 3 GB of free space):

1. Download the `.apk` file from [Releases](https://github.com/Ihor-Ihorevych/SS2RS/releases) on the phone and open it. Android asks whether you allow installs from there.
2. Copy your whole Serious Sam 2 folder into the phone's main storage, next to `DCIM` and `Download`, and name it `SeriousSam2`. The game itself is in the `.gro` files; the `Content` folder beside them holds your mods and, in a Russian or other language copy, the language.
3. Start the game, tap "Allow access to all files" and switch it on. The game finds the folder by itself. Android 10 has no such switch: there tap "Choose game folder" and pick the folder, which the game then copies into the app (about 3 GB more).

On Linux, if a double click on `ss2-app` does nothing (some file managers start no programs), open a terminal in the unpacked folder and type `./ss2-app`. You need a system with glibc 2.35 or newer, for example Ubuntu 22.04 or Debian 12. **The Linux package of 0.1.0 is the exception: it needs glibc 2.43 (Ubuntu 26.04) and does not start on anything older;** take 0.1.1 or newer. If the game says that `libxkbcommon-x11` is missing (some of the lighter desktops do not have it), install it: on Debian, Ubuntu and Mint `sudo apt install libxkbcommon-x11-0`, on Fedora and Arch the package is called `libxkbcommon-x11`.

The packages are not signed, so Windows may say "Windows protected your PC": click "More info", then "Run anyway". macOS asks you to confirm in its security settings. Your settings, saves and logs are kept in your user folders, not in the unpacked folder.

When a newer version is out the game says so in the main menu and, if you say yes, downloads it and restarts. To switch this off: Options, Network, "Look for new versions".

If the game does not start or stops, the window of text says why and where the log is (on Windows `%LOCALAPPDATA%\SS2RS\logs`, in the file `ss2-app.log`). Update your graphics driver first; more help is in the [troubleshooting page](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/user/troubleshooting.md).

To build it yourself with a recent [Rust](https://rustup.rs) toolchain:

```
# Windows (PowerShell):  $env:SS2_DATA_DIR = "C:\path\to\Serious Sam 2"
export SS2_DATA_DIR="/path/to/Serious Sam 2"      # or pick the folder in the first-run screen
cargo run --release -p ss2-app                    # opens the menu: start a campaign, options, load a save
```

What works today:

- The single-player campaign: levels, enemies, bosses, weapons, pickups, secrets, scoring, lives, saving and loading (autosave at chapter starts).
- Story movies, music, sound effects and voices; the HUD and Netricsa; a full options screen (video, audio, controls, gamepad).
- Co-op for 2 to 8 players over a local network, or over the internet with a forwarded port. If nobody can host, you can [start a server on our machine](https://serioussam2rs.duckdns.org/server/).
- Shaped shadows of characters and props, lightmapped worlds, water, skies, particles and animated models.

**SS2RS is free forever.** Nobody has to pay to play it, alone or in co-op, or to host. On the server page above, 15 minutes of play are free and more hours can be rented: a way out for those who cannot host themselves, and nothing the engine needs.

## Known rough spots

The engine is a behaviour port: it is made to act like the original, but some places still do not.

- **Scripts and special moments.** A few scripted sequences, one-shot events and rarely used script commands are missing or not exact, so a chapter can stall, or an event can fire late. Test bots have played the ends of `1_6`, `3_3` and `5_6`, the hardest levels for them, and no fault is known there; that a person gets through is still to be confirmed.
- **Look.** The original's shaders are rewritten, not translated, and every kind of material the game's levels, models and weapons use is drawn by a program of its own (glass, water, mirrors and shiny metal, ground, normal-mapped weapons and enemies). What still differs is small: the numbers of a randomly flickering light, and the oldest graphics-card tiers, which are not ported.
- **Options that do nothing yet:** maximum decals (the original leaves no marks, so there is nothing for it to limit).
- **Mods:** data mods such as Sam 2 Renovation run (the SELECT MOD page of the main menu); a mod with program code of its own, such as InSamnity 2, is named and not started.
- **Android** is experimental: tried on one phone. Co-op over the network works but is young: see the [co-op guide](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/COOP.md).
- **Departure from the original on purpose:** your own weapons cannot destroy houses, towers and walls (one switch in `crates/ss2-game/src/entities_breakables.rs`).

Found something wrong? Open an issue and say the level, the chapter and what you did.

## Try the tools

```
cargo run -p ss2-app -- --screenshot options out.png                          # render a menu screen to a PNG
cargo run --release -p ss2-app -- --level 1_1_jungle --screenshot out.png     # render a level from its start

# look inside your Serious Sam 2 install (set SS2_DATA_DIR or pass --data):
cargo run -p gro-tool -- stats
cargo run -p gro-tool -- find "*.ep"
```

## Where to look

| | |
|---|---|
| Design | [`docs/superpowers/specs/2026-11-21-ss2rs-design.md`](docs/superpowers/specs/2026-11-21-ss2rs-design.md) |
| Architecture overview | [`docs/architecture.md`](docs/architecture.md) (docs site: `mdbook build docs`) |
| Roadmap & milestones | [`docs/roadmap/README.md`](docs/roadmap/README.md) |
| Contributing | [`CONTRIBUTING.md`](CONTRIBUTING.md) · tools: [`docs/DEV_TOOLS.md`](docs/DEV_TOOLS.md) |
| Clean-room rules | [`CLEANROOM.md`](CLEANROOM.md) |
| Instructions for AI agents | [`AGENTS.md`](AGENTS.md) |

## Community

- News: the Telegram channel [t.me/serioussam2rs](https://t.me/serioussam2rs).
- Download page: [serioussam2rs.duckdns.org](https://serioussam2rs.duckdns.org/), with [co-op servers](https://serioussam2rs.duckdns.org/server/) to start from the browser or from the Telegram bot [t.me/ss2rsbot](https://t.me/ss2rsbot).
- Questions, play reports and talk about the project: the Telegram group [t.me/fd_rep](https://t.me/fd_rep).
- Bugs: the [issue tracker](https://github.com/Ihor-Ihorevych/SS2RS/issues), so that they do not get lost in the chat.

Please never post or ask for the game's files there: you need your own copy of *Serious Sam 2*.

## License

[Apache-2.0](LICENSE). See [`NOTICE`](NOTICE) for attributions (including the bundled OFL-licensed placeholder font).
