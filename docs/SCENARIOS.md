# The scenario harness

`ss2_sim::scenario` (T09-029) runs the simulation **headless, tick by tick, in a test**: set up a world and its systems, script what happens when, record numbers while it runs, and ask questions of the result. It has no window and no clock. It knows nothing about weapons or enemies; the gameplay systems that T09 will build are added as ordinary systems and tested through it.

```rust
let mut s = Scenario::new(TickConfig::default(), world)?;      // the clock is paused: one step is exactly one tick
s.system(Phase::Damage, "burn", 0, |w, ctx| { /* ... */ })?;   // any system, in the usual phases
s.probe("health", move |w| health_of(w, enemy))?;              // record a number after every tick
s.at(30, |w| { /* spawn the second wave */ })?;                // script a change before tick 30's systems
let outcome = s.run_until(10 * 30, move |w| health_of(w, enemy) <= 0.0);
let ticks = outcome.reached().expect("the enemy dies within 10 seconds");
assert!(s.seconds_of(ticks) < 4.0);                            // time-to-kill
assert!(s.series("health").unwrap().total_drop() > 90.0);      // damage dealt
```

## What it gives

- **Exact stepping.** The scenario pauses the simulation's clock and asks for one tick per `step`, so a tick is always `1 / tick_hz` seconds (tested at 1, 7, 30, 60 and 1000 Hz). `ticks()`, `seconds()` and `seconds_of(n)` convert.
- **Probes** (`probe(name, |world| number)`): recorded once when added (index 0, the state before any tick) and after every tick. `series(name)` returns a `Series` with `first`, `last`, `peak`, `trough` (NaN skipped), **`total_drop`** (the sum of the drops, rises not cancelling them: damage taken from a health series), `total_rise` (healing, score), and **`first_tick_where`** (time-to-kill is `first_tick_where(|h| h <= 0.0)`).
- **`run_until(max_ticks, condition)`**: the condition is tested before the first tick (already true: `Reached(0)`, nothing runs) and after each; `Reached(n)` or `TimedOut(max)`. Reaching it exactly at the limit counts as reached. This is the shape of a **time-to-kill** or **path reached** check.
- **Scripted actions** (`at(tick, action)`): run once, before that tick's systems, in the order added; for a tick that has already run it is refused (`InThePast`). A player can be moved or a wave spawned at a chosen moment.
- **A lifecycle log** (for a `World`: `with_lifecycle_log()`): every spawn and despawn with the number of ticks run when it was collected (setup is tick 0), and `net_spawned()`.
- **`assert_deterministic(make, ticks, hash)`**: builds the scenario twice from scratch, runs both, and panics if the hashes of the final worlds differ (tested with a scenario that deliberately depends on something outside itself).

The world stays whatever type you like (`SimpleWorld`, a counter in a test).

## How it was tested

Seventeen unit tests and a doctest: exact stepping at five rates, phase order and tick numbers seen by systems, duplicate system names, a world changed between steps and a system switched off through the simulation, probes from the start and added late, the series statistics (drops and rises not cancelling, NaN, empty, a single sample), time-to-kill and damage on a burning `SimpleWorld` mob, `run_until` on the three outcomes and at the limit, scripted actions in order and once, in the past and for the current tick, a scripted spawn, the lifecycle log at the right ticks, and determinism both ways. **Twenty-one deliberate breakages: nineteen failed a test** (two of them, the NaN filters in `peak` and `trough`, only after I added a test for a series of nothing but NaN; one more did not apply the first time because rustfmt had reflowed the lines and failed a test when redone); **two are equivalent**: a count that only guarded a branch the next line repeated (I removed it), and `==` against `<=` in the script partition, which cannot differ because an action for a past tick is refused.

## Not covered (follow-up T09-029b)

- **The real scenarios are few** (`crates/ss2-game/tests/weapon_scenarios.rs`, T09-029b): what a shot of each hitscan and projectile weapon takes off a dummy and how long it takes to kill it, and an enemy walking up to a player. There are none with melee, ammunition, reload, flight time or level geometry.
- **Input is not scripted by name**: recorded inputs are replayed by their own test (`crates/ss2-physics/tests/movement_replay.rs`, T07-019), not by the harness; a scenario drives the world by systems and actions.
- **Probes are `f64` numbers only**: a position is three probes. No assertion library beyond `Series` and `Outcome` (plain `assert!` does the rest), no failure report showing the series, and no multi-client scenario (a server and two clients over the simulated network, T08-029).

## The campaign sweep

`crates/ss2-app/src/campaign_sweep_tests.rs` loads levels as the app does, with no window, and plays them with a
seeded stream of keys and mouse (all weapons given, the player kept alive). It reports panics, numbers that are not
finite, things far outside the level, ticks over 50 ms, counts that only grow, and a quick save that does not play on
the same. Only panics, non-finite numbers and a save that does not load fail it; read the `SWEEP` lines for the rest.
Needs `SS2_DATA_DIR`; without it the test passes and does nothing.

```sh
SS2_SWEEP_LEVEL=1_2_ApproachingVillage SS2_SWEEP_SECONDS=60 \
  cargo test --release -p ss2-app --lib the_campaign_sweep -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_SWEEP_LEVEL` | level ids, comma separated, or `all` (the campaign) | `1_1_jungle` |
| `SS2_SWEEP_SECONDS` | play from the level's start | 10 |
| `SS2_SWEEP_CHAPTER_SECONDS` | play from each later chapter; 0 leaves them out | 0 |
| `SS2_SWEEP_PART` | `i/n`: every n-th level from number `i` on, counted from 0, to run several processes at once | all of them |
| `SS2_SWEEP_SEED` | another stream of inputs | 1 |

## What a level starts with

`crates/ss2-app/src/campaign_starts_tests.rs` (T09-864) loads levels as the app does, with no window, leaves the player
standing where the level starts, and tells every change with its second: what is hidden, broken, removed or shown, the
doors, force fields, movers and portals, who appears, the events the scripts were given, and at the end the chapter and
what the scripts asked for that the engine does not know. It judges nothing and fails only on a panic: read the `STARTS`
lines beside the level's scripts and look for what cannot be meant (a chapter that starts while the one before should
still run, a gate that goes with nobody near it). What it prints is game content: keep it out of the repository.

```sh
SS2_LOG=ss2_game::macros=debug SS2_STARTS_LEVEL=2_2_deserted_base \
  cargo test --release -p ss2-app --lib what_a_level_starts_with -- --nocapture
```

With that `SS2_LOG` every thread a script starts and every action it gives stands between the `STARTS` lines, with its
arguments, whom it was for and what came of it; it works in the game as well, for whoever writes a level.
Two runs of one build give the same lines at the same seconds, so its best use is to run it before and after a change to
the scripts or to what they act on, and to compare the two.

| Variable | Meaning | Default |
|---|---|---|
| `SS2_STARTS_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_STARTS_SECONDS` | stand at the level's start | 60 |
| `SS2_STARTS_CHAPTER_SECONDS` | stand at the start of each later chapter; 0 leaves them out | 0 |
| `SS2_STARTS_PART` | `i/n`: every n-th level from number `i` on, counted from 0, to run several processes at once | all of them |

## What a player does is answered

`crates/ss2-app/src/campaign_answers_tests.rs` (T09-867) loads levels as the app does, with no window, asks the scripts
what they wait for that a player brings about, and does it, one thing at a time from the same saved state: he walks into
a detector from where he can stand, carries or pushes a registered prop into it, looks at a switch and presses Use, takes
a prop, walks over an item, shoots a target, gets on a mounted gun or a vehicle, skips a camera. What the scripts wait
for after that is tried next, then what they wait for once the enemies are dead, chapter by chapter. A guest of a team
does the same from the same place. Where something waits for more than one thing, or a secret is not found yet, the
chapter is gone through once more with everything done one after another and the enemies killed as they come. After the
scripts' own things the detectors, items, pads and rides that no script asked for are tried by themselves. It judges nothing and fails only on a panic. What it prints is game content: keep it
out of the repository.

```sh
SS2_ANSWERS_LEVEL=2_2_deserted_base \
  cargo test --release -p ss2-app --lib what_a_player_does_is_answered -- --nocapture
```

Read the `ANSWERS` lines beside the level's scripts:

| Line | Meaning |
|---|---|
| `ok` | the event came; after it what the scripts sent and changed. Words in capitals (`PUT IN`, `IN THE AIR`, `JUMPED`, `DIED`, `ENDS`) say that the tool had to help or what else came of it |
| `ok ... after N things` | it came only in the pass that does everything one after another |
| `SILENT` | it did not come, what was tried, and what stood in the way |
| `guest` | the same by a guest, and whom the detector names as its activator |
| `left` | silent in every chapter it was waited for |
| `came without him` | silent when he did it, but it came another time (an aircraft in the air, an enemy) |
| `secret not found` | a secret that no try fulfilled |
| `thing` | a detector, item, pad or ride that no script waits for |

It is no player: it does not climb, jump over gaps or solve a puzzle of several steps, and a silent line is a question
to the scripts and the level, not yet a fault.

| Variable | Meaning | Default |
|---|---|---|
| `SS2_ANSWERS_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_ANSWERS_ONLY` | only the things with this in their name, or `#` and the number of one | everything |
| `SS2_ANSWERS_SECONDS` | the most seconds of play in one chapter | 240 |
| `SS2_ANSWERS_WATCH` | how long the scripts are watched after an answer | 3 |
| `SS2_ANSWERS_KILLS` | how often a chapter goes on by the enemies' death | 2 |
| `SS2_ANSWERS_PART` | `i/n`: every n-th level from number `i` on, counted from 0 | all of them |
