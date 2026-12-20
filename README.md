# SS2RS

An open-source, clean-room rewrite in **Rust** of the engine that runs *Serious Sam 2*. It loads **your own copy** of the game's data and aims to play the game the way the original does — with a new, server-authoritative **co-op** netcode.

<p align="center">
  <img src="docs/images/screenshots/jungle.jpg" alt="The first level, the jungle, rendered by SS2RS" width="48%">
  <img src="docs/images/screenshots/village-approach.jpg" alt="Approaching the village" width="48%">
</p>

> **Status: playable beta-in-progress.** The campaign runs from the first level on, and most levels have been played through by hand and work. What is left is **polish, mostly in level scripts and special moments** (see [Known rough spots](#known-rough-spots)). Co-op over the network is playable but young ([co-op guide](docs/COOP.md)).

## Screenshots

Level starts rendered by SS2RS from a Serious Sam 2 install: the 1_1 jungle and 1_2 village approach above, then 1_5, 3_1 and the 5_7 dragon arena. The levels, art and characters belong to Croteam and Devolver Digital and are shown only to illustrate what the engine does. The repository still ships no game files.

<p align="center">
  <img src="docs/images/screenshots/city-suburbs.jpg" alt="The city suburbs, level 1_5" width="32%">
  <img src="docs/images/screenshots/chifang.jpg" alt="Chifang suburbs, level 3_1" width="32%">
  <img src="docs/images/screenshots/dragon-arena.jpg" alt="The dragon's arena, level 5_7" width="32%">
</p>

## What it is — and is not

- A new engine written in Rust (`wgpu` renderer, own simulation and netcode), **PC first** (Windows, then Linux/macOS). Android and other platforms come after the PC release.
- **Not** a copy of Croteam's code. Behavior is re-created from observation and written specs under a [clean-room process](CLEANROOM.md).
- **Not** shipping any game content. You need your own legally obtained Serious Sam 2 install; the engine will read it from a folder you point it at (`SS2_DATA_DIR`).
- **Not** affiliated with, endorsed by, or sponsored by Croteam or Devolver Digital. "Serious Sam" and "Serious Engine" are trademarks of their respective owners.

## Play it

You need your own, legally obtained copy of *Serious Sam 2* and a recent [Rust](https://rustup.rs) toolchain.

```
# Windows (PowerShell):  $env:SS2_DATA_DIR = "C:\path\to\Serious Sam 2"
export SS2_DATA_DIR="/path/to/Serious Sam 2"      # or pick the folder in the first-run screen
cargo run --release -p ss2-app                    # opens the menu: start a campaign, options, load a save
```

What works today:

- The single-player campaign: levels, enemies, bosses, weapons, pickups, secrets, scoring, lives, saving and loading (autosave at chapter starts).
- Story movies, music, sound effects and voices; the HUD and Netricsa; a full options screen (video, audio, controls, gamepad).
- Soft shadow discs under characters and props, lightmapped worlds, particles and animated models.

## Known rough spots

The engine is a behaviour port: it is made to act like the original, but some places still do not.

- **Scripts and special moments.** A few scripted sequences, one-shot events and rarely used script commands are missing or not exact, so a chapter can stall, or an event can fire late. The bot runs that walk the levels find these; a few levels still cannot be finished by the bot (`1_6`, `3_3`, `5_6`).
- **Look.** The original's shaders are not translated: water, glass and some special surfaces look different. Shadows are simple discs, not full dynamic shadows.
- **Options that do nothing yet:** model detail, reduce motion, maximum decals.
- **Not done:** mods, Android. Co-op over the network works but is young: see the [co-op guide](docs/COOP.md).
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

## License

[Apache-2.0](LICENSE). See [`NOTICE`](NOTICE) for attributions (including the bundled OFL-licensed placeholder font).
