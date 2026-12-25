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
scripts' own things the detectors, items, pads and rides that no script asked for are tried by themselves. It judges
nothing and fails only on a panic. What it prints is game content: keep it out of the repository.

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
| `SS2_ANSWERS_ONLY` | only the things with one of these in their name, or `#` and the number of one, comma separated | everything |
| `SS2_ANSWERS_SECONDS` | the most seconds of play in one chapter | 240 |
| `SS2_ANSWERS_WATCH` | how long the scripts are watched after an answer | 3 |
| `SS2_ANSWERS_KILLS` | how often a chapter goes on by the enemies' death | 2 |
| `SS2_ANSWERS_PART` | `i/n`: every n-th level from number `i` on, counted from 0 | all of them |

## What a level has to sound

`crates/ss2-app/src/campaign_heard_tests.rs` (T06-069) loads levels as the app does, with no window and no sound device,
and follows every sound to the voice the mixer would play. The sound system runs on a device that makes nothing and
writes down each play it is asked for. For each level it tells:

- the sound files its records name, by who holds them, and what became of each: read, broken, missing, never asked for;
- the sound events of every model it uses (what stands there, items, props, characters, projectiles, the player) and of
  the ground's materials, and those that nobody asked for (`silent`);
- every sound its scripts ask for: `Play...`, music, and the lines of NETRICSA, Sam and others, with the file, its length,
  the text and how long that stays;
- the player standing where the level starts: what plays meanwhile (`stood`), the music too;
- then everything made to sound once (`made`): each static sound, break, item, projectile, cry; what the mixer is asked
  for is compared with the data (volume, range, loop, bus).

It judges nothing and fails only on a panic. Read the lines that begin with `HEARD !` first: a file that cannot be played,
a name bound to nothing, a sound that was lost, or one that does not loop as the data says. `HEARD quiet` says that a level or a chapter
stood without music to the end: see that its file means it. `HEARD late` is a sound asked for
before its file was read (it is held until then); there are many here, for the models' break and death sounds are read
with their pictures. What it prints is game content: keep it out of the repository.

```sh
SS2_HEARD_LEVEL=4_2_canyon \
  cargo test --release -p ss2-app --lib everything_a_level_has_to_sound -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_HEARD_LEVEL` | level ids, comma separated, `all` (the campaign) or `every` (the others too) | none: the test does nothing |
| `SS2_HEARD_SECONDS` | stand at the level's start | 5 |
| `SS2_HEARD_CHAPTER_SECONDS` | stand at the start of each later chapter, as after Continue; 0 leaves them out | 0 |
| `SS2_HEARD_WEAPONS` | set: tell the sounds of every weapon's animations first | not set |
| `SS2_HEARD_PART` | `i/n`: every n-th level from number `i` on, counted from 0, to run several processes at once | all of them |

All 58 levels take about two minutes in an optimised build.

## How the enemies fight

`crates/ss2-game/src/every_enemy_tests.rs` (T09-868) takes every character that the 42 campaign levels place or spawn,
each different parameter file, behaviour and start state once, with the tools, the riders and the mount it comes with,
and puts it alone on a flat, open place opposite a player. It follows each for half a minute, without a window, and tells
what it did:

- its **files**: the areas of its behaviour with their distances, moves and choices, each attack with its clip, its
  events, its blows and shots, and how far its upper body turns;
- its **fights**, on Normal, at each distance, against a player who stands still, one who walks round it, one behind a
  wall and one on a tower: when it notices him, where it comes to rest, how often each attack starts, from how far, what
  it hits and for how much, how near its shots pass, and what looks wrong (`SPOT`: it walks on the spot, `SLIDE`: it
  slides, `TURNS` and `WAYS`: it trembles, `REFUSED`: an action that could not be done, `AIM POINT OFF BODY`);
- its **ends**: the player dies or leaves; it is shot with a pistol and with rockets until it dies, set on fire, or its
  mount or its riders are killed; with its health, the body it leaves, the score, the sounds and the effects.

It judges nothing and fails only on a panic: read what an enemy did beside what its files say. What it prints is game
content: keep it out of the repository.

```sh
SS2_FIGHTS=Kleer,Tank SS2_FIGHTS_ONLY=fights \
  cargo test -p ss2-game --lib every_enemy_fights -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_FIGHTS` | parts of the characters' names, comma separated, or `all` | none: the test does nothing |
| `SS2_FIGHTS_ONLY` | `list` (who there is, and in which levels), `files`, `fights` or `ends` | all of them |
| `SS2_FIGHTS_SECONDS` | how long each fight lasts | 30 |
| `SS2_FIGHTS_METRES` | the distances it starts at, comma separated | 6,20,45 |
| `SS2_FIGHTS_TRACE` | every how many ticks it tells where each stands and what it does, with each shot on its way | 0: not |
| `SS2_FIGHTS_PART` | `i/n`: every n-th character from number `i` on, counted from 0 | all of them |

All characters take about two minutes. Two runs of one build give the same lines, so its best use is to run it before and
after a change to the AI, the attacks or the movement, and to compare the two.

## How the rides drive

Two tools (T09-872) take every ride the player can sit in (the 42 campaign levels' placed ones and what their spawners
bring: turrets, hover craft, the saucer, the ball, the dinosaurs, the helicopter, the air fighter) and drive each one,
without a window.

`crates/ss2-game/src/every_ride_tests.rs` puts each kind on a flat floor with the real files and seats the player in it:

- its **files**: speeds, turn rates, accelerations, the flight rules, each gun's period, blast and barrel decline;
- its **drive**: full ahead, let go, back, the sides, the view turned, jump and crouch, then **against a wall**
  (`wall`): speed and turn rate measured against the file, height, tilt;
- its **guns** (`guns`): fired at a wall at 10, 50 and 150 m: where the shots land against the crosshair (the middle of
  the view the game aims from and draws, the camera behind the ride, not the rider's eye), the rate, the scatter;
- its **ends** (`ends`): hurt to half and to twice its health, what becomes of the rider;
- **`dies`**: the world hurts him for more than he has while he sits in it (the ride takes the hit and is destroyed; where
  the seat says so he dies with it or is hurt himself): the view, the body, the seat, the respawn with the weapon in
  hand, getting in again;
- **`saves`**: `save_state` and `load_state` while he sits in it, then driving on and getting out;
- **`guest`**: a second player of a host (a replica on his own machine) gets in, steers, turns the view, shoots at a
  wall, gets out, with the seat already taken for the host's own player;
- **`scene`**: a camera scene begins while he sits in it and ends again.

`crates/ss2-app/src/campaign_rides_tests.rs` does the same in the real level, in its own place (the app, no window): the
use text and reach from twelve places round it, boarding, where the seat and the camera stand (a wall between them, the
camera inside the ride's own hit shapes), the weapons put away, the drive, getting out. When the ride, or the rider with
it, is moved by a scene, a respawn or a script, it says so and stops measuring (a jump of more than 20 m in a frame).

```sh
SS2_RIDES=HoverFighter,Dino SS2_RIDES_ONLY=drive \
  cargo test -p ss2-game --lib every_ride_on_a_flat_floor -- --nocapture
SS2_RIDES_LEVEL=5_2_seasidetownapproaching SS2_RIDES_PHASES=offer,drive \
  cargo test -p ss2-app --lib every_ride_driven -- --nocapture
```

| Variable | Tool | Meaning | Default |
|---|---|---|---|
| `SS2_RIDES` | game | parts of the ride files' names, comma separated, or `all` | none: does nothing |
| `SS2_RIDES_ONLY` | game | `list`, `drive`, `wall`, `guns`, `ends`, `dies`, `saves`, `guest` or `scene` | all of them |
| `SS2_RIDES_METRES` | game | the distances of the wall the guns fire at | 10,50,150 |
| `SS2_RIDES_SECONDS` | game, app | how long a gun fires (game), how long the last drive step, full ahead on, lasts (app) | 3 (game), 8 (app) |
| `SS2_RIDES_TRACE` | game, app | every n-th frame, with `wall` only (game), or any value for every 6th frame (app): where the ride is and how it moves | 0: not |
| `SS2_RIDES_LEVEL` | app | level names, comma separated, or `all` | none: does nothing |
| `SS2_RIDES_PHASES` | app | `list`, `offer`, `drive`, `ends` | all of them |
| `SS2_RIDES_ONLY` | app | parts of ride file names | all |
| `SS2_RIDES_NUMBER` | app | only rides with these numbers of the level's list | all |
| `SS2_RIDES_ALL` | app | drive every ride of a kind, not the first of each in a level | the first |
| `SS2_RIDES_PART` | app | `i/n`: every n-th level from number `i` | all |

The census of the 42 levels takes about 14 minutes; one ride in its level 30 seconds to a few minutes. It judges
nothing and fails only on a panic. What it prints is game content: keep it out of the repository.

## The scenes

`crates/ss2-app/src/campaign_scenes_tests.rs` (T09-869) finds every camera a level's scripts play, reads from the scripts
what has to happen first, makes that happen (the player is put into the area or onto the item, the enemies are killed,
and what cannot be done that way is given as the event it is), and follows the scene frame by frame as the app shows it,
with no window. It tells who starts the scene, where the camera and the player are, which characters are in the picture
and where, the events, and what the player has afterwards. With a folder to put them in it writes a sheet of small
pictures of each scene, HUD and all, with the second under each. It judges nothing and fails only on a panic: look at the
sheets. What it writes is game content: keep it out of the repository. The sheets need a graphics card.

```sh
SS2_SCENES_LEVEL=1_3_village SS2_SCENES_OUT=/some/folder SS2_SCENES_SKIP=0.5,50%,-0.5 \
  cargo test --release -p ss2-app --lib every_camera_scene -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_SCENES_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_SCENES_CAMERA` | parts of the cameras' names, comma separated | every scene |
| `SS2_SCENES_LIST` | `1`: only tell which scenes there are, what starts them, and which cameras no script plays | off |
| `SS2_SCENES_OUT` | an existing folder for the sheets, its whole path | none: no pictures |
| `SS2_SCENES_EVERY` | seconds between two pictures | 1 |
| `SS2_SCENES_STILLS` | seconds of a scene that are also kept as pictures of 960 by 540, comma separated | none |
| `SS2_SCENES_SKIP` | play each scene again and skip it then: seconds into it, seconds before its end (`-0.5`) or a share of it (`50%`), comma separated | none |
| `SS2_SCENES_AFTER` | seconds the level is followed after a scene | 4 |
| `SS2_SCENES_PART` | `i/n`: every n-th level from number `i` on, counted from 0 | all of them |

`NOT SEEN` means that the tool did not bring the scene about, not that the game would not. An area can reach over a chasm,
and the player it puts there falls (`6_2`). `SCENES HOLES` would name the frames of a scene that had no shot. All 59 scenes,
each also skipped at three moments, took an hour beside other work.
