# Changelog

All notable changes to SS2RS are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html); how both work in this project is
described in [`docs/RELEASING.md`](docs/RELEASING.md).

Add your entry under **Unreleased** in the same pull request, one line, written for a player or
mod author.

## [Unreleased]

### Fixed

- Characters whose animation a level script plays can be heard (the neanderthals banging at the village wall in the second level), and a swing a script orders now hurts what it reaches when the character has someone to fight (T09-198).
- The beam gun works: a continuous beam that burns through up to four things, spends plasma, sparks where it hits and can be heard (the beam itself is not drawn yet) (T09-015h).
- The circular saw works: it spins up, cuts what is in front of you while you hold the trigger (up close it cuts three times as hard), shakes the view, and its engine and cutting can be heard (T09-015g).
- Enemies are drawn at their real size (a bull soldier twice a man's, a Kleer three quarters of it, the
  giant spiders and tanks many times over), and what you shoot, what sees you and where their blows and
  shots come from agree with what is on the screen: shots now hit the whole body, head and turret barrel
  included, not a ball at the feet.

### Added

- Fighting looks like fighting: rockets, grenades and enemy shots leave trails and explode, your bullets throw up
  chips, grass or blood where they land, enemies burst when they die and burn visibly under the flamer.
- Your weapons flash and smoke at the muzzle when you fire.
- Pre-alpha foundations: Cargo workspace, CI (build, test, lint, license and dependency policy,
  proprietary-content guard, DCO), clean-room process and contribution workflow (T00-001..013).
- Contracts between the major systems, each with a mock so work can proceed in parallel: virtual
  file system and asset loading (RFC 0001), renderer front-end (RFC 0002), platform events, input
  actions and lifecycle (RFC 0003), audio (RFC 0004).
- Benchmark harness and proposed performance budgets (T00-019), documentation site and
  architecture overview (T00-020), release engineering policy and tooling (T00-021).
- Placeholder main menu (no game data used): `cargo run -p ss2-app`.
- Sound output (T06-001): the game opens your sound card at start-up (a headless device when there is none or `SS2_AUDIO=null`), and `ss2-app --play-sound <path in the install>` plays one of the game's sounds; nothing in the game plays sounds yet.
- Main menu: **Choose Game Folder...** picks another Serious Sam 2 folder without restarting, and Ctrl+V pastes a path into the first-run wizard (Windows) (T10-035).
- Effect file loaders (`ss2-format-fx`, T02-024): `.pfx` particle effects, `.lfx` lens flares, `.tfx` text effects and `.vfx` vibration effects as typed data.
- Particle effects are drawn: the levels' fires, torches, smoke, waterfalls and other effect entities now burn and flow, started and stopped by the level scripts as in the original (T04-013).
- Enemies that teleport or rise into the level now arrive with their spawn effect (materialisation flash, ground burst, thunder and the rest) (T04-013).
- Animation sets (`.ans`) load, with pose sampling (interpolation, looping), animation events and root-motion deltas (T02-016).
- Levels now spawn their own enemies, item pickups, respawn points and world info as real gameplay entities; enemies have health and armour and can be shot dead (T09-001).
- Enemies now draw with their own real model and idle animation instead of a placeholder box, and stop drawing once killed (T09-040).
- Enemies no longer all appear awake at level load: a placed enemy or pickup that belongs to a spawner is a dormant template (as in the original), and spawners nobody scripts stay idle. Enemies lose track of you behind walls and cannot hit you from the spot where they last saw you or from another floor, and an enemy's model now follows it as it walks instead of staying where it spawned.
