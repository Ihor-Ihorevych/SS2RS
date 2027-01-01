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

## What the weapons do

`crates/ss2-game/src/what_weapons_do_tests.rs` (T09-874) puts every weapon of the player against every character the
campaign has and against every kind of breakable prop, without a window, and tells what happened. Two tests:

- `what_weapons_do_to_characters`: each weapon (each of its uses: a tap and a charged shot, the sniper rifle zoomed, the
  hand grenade, the Serious Bomb) is fired by a player who aims at the character, from 3, 15 and 60 metres, once at a
  character who does not see the player (`still`) and once at one who fights back (`live`). A line tells the volleys
  fired and the pellets that hit, when the first shot left and the first hit landed, when it died, what it lost against
  what the files give a volley, how often it was hurt, knocked out or had an attack cut off, how far it was shoved, the
  pain clips it played, the body it left (the clip, how high and how far it lies, when it is gone), whether it burst and
  against what the files need for that, the score and the effects that played. Before them the tool prints the files'
  numbers for each weapon, and for each character its health, armour, mass, hulls and the point a shot steers at.
- `what_weapons_do_to_props`: each weapon against one placed prop of each model, at 5 and 30 metres: how many volleys and
  how long each phase of the model's destruction takes, and when nothing of it is left. The statics the level places that
  have destruction data are tried as props too (`SS2_KILL_STATICS`), though the player's own fire spares architecture
  (T09-611).

It judges nothing and fails only on a panic: read the lines beside what the files say. What it prints is game content:
keep it out of the repository. The player is not moved and does not die; the aim is at the character's hull, the shot
leaves the eye (no muzzle offset), and the bosses are not registered by their scripts (the Serious Bomb kills them).

```sh
SS2_KILL=BullSoldier,Kleer SS2_KILL_WEAPONS=uzi,shotgun SS2_KILL_METRES=3,15 \
  cargo test --release -p ss2-game --lib what_weapons_do_to_characters -- --nocapture
SS2_KILL_PROPS=top:20 cargo test --release -p ss2-game --lib what_weapons_do_to_props -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_KILL` | parts of the characters' names, comma separated, `top:N` (the N most placed) or `all` | none: the test does nothing |
| `SS2_KILL_PROPS` | the same for props, by parts of the model path | none: the test does nothing |
| `SS2_KILL_WEAPONS` | parts of the weapons' names, `grenade` for the hand grenade, or `all` | all |
| `SS2_KILL_METRES` | the distances, comma separated | 3,15,60 (props 5,30) |
| `SS2_KILL_SECONDS` | how long each fight is followed | 30 (props 20) |
| `SS2_KILL_DIFFICULTY` | `tourist`, `easy`, `normal`, `hard` or `serious` | normal |
| `SS2_KILL_MODE` | `still`, `live` or `both` | both |
| `SS2_KILL_PAIRS` | also two characters in a row and side by side, to see what one shot does to both | not |
| `SS2_KILL_PIECES` | also throw the pieces of a character that burst, with the blast the death gives, and tell how far they go and when they are gone | not |
| `SS2_KILL_STATICS` | also try the destructible statics as props | not |
| `SS2_KILL_TRACE` | every hurt, one by one | 0: not |

A release build is needed (a debug one takes hours): the top fourteen characters take half a minute, all of them a
quarter of an hour (the bosses are slow), the props two minutes.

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

## Whether the enemies get to the player

`crates/ss2-app/src/campaign_arrive_tests.rs` (T09-870) loads levels as the app does, with no window, and leads their
scripts from one thing they wait for to the next: a player who cannot die and does not shoot is put into the area a
script waits for, and stands there while the enemies come. Every enemy of every spawner, and every one the level placed,
is followed for up to 40 seconds and then taken away, so that the script goes on. One line tells when it saw the player,
how near it came, when it first attacked, how long it stood still and where, how long a shot from the player's eye could
have met it, and whether it was gone by itself. The word after `ARRIVE` sums it up:

| Word | Meaning |
|---|---|
| `ok`, `ok-died` | it came near him or attacked him, and he could have shot it |
| `COMES` | on its way when its time was over |
| `HANGS` | it has a foe, did nothing to him, and got nowhere for 12 seconds |
| `BLIND` | it never noticed him, although he went to look for it |
| `UNSEEN` | it came or attacked, but he could hardly have shot it |
| `FEUD` | its foe is another enemy |
| `ASLEEP`, `TIED` | the level's record has it wait for a script or a blow, or binds it to its spot |
| `GONE`, `BRIEF` | dead or taken away before that; who hurt it last is told |

`AWAITED` marks a wave whose end a script waits for: look at those first. For each one that did not arrive the lines below
tell what it was doing, what refused its last step, and from how many places that the player can walk to a shot meets it:
`SHOT FROM 0 places` beside `HANGS` or `BLIND` is an enemy that nobody can get rid of. It judges nothing else and fails only
on a panic. What it prints is game content: keep it out of the repository.

```sh
SS2_ARRIVE_LEVEL=3_2_chifang_city \
  cargo test --release -p ss2-app --lib every_enemy_arrives -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_ARRIVE_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_ARRIVE_CHAPTER` | start at this chapter only | the level's start, then each chapter not reached |
| `SS2_ARRIVE_SECONDS` | how long an enemy has | 40 |
| `SS2_ARRIVE_FURTHER` | metres the player goes on along his way once a wave has begun | 0 |
| `SS2_ARRIVE_MOST` | seconds of play from one start | 900 |
| `SS2_ARRIVE_STAND` | `x,y,z`: where the player stays while enemies are about, whatever else the tool would do | none |
| `SS2_ARRIVE_TRACE` | tell the way of the enemies whose file or spawner has this in its name, twice a second | none |
| `SS2_ARRIVE_PART` | `i/n`: every n-th level from number `i` on, counted from 0, to run several processes at once | all of them |

A level takes from a few seconds to four minutes in an optimised build. What it cannot judge: the player is put from place
to place, so an enemy that had seen him goes to where he was last; he goes to where the scripts want him, not where a
player would stand (in the thing he is to break, or where a wall of the level moves over him); doors, switches and items
that need a key or a throw are told to the scripts as done.

## Whether anything a script waits for can be left behind

`crates/ss2-app/src/campaign_behind_tests.rs` (T09-876) asks the opposite question: a player who walks on and leaves every
enemy alive, can he still finish the level? He cannot die, never shoots, and does the next thing a script waits for wherever
he can get to on foot, past the doors, the barrier fields and the movers as they stand at that moment. When the level lets
him no farther, each living enemy that a script waits for is asked for: from every part of the level he may be in by then (a
pit he can drop into and not climb out of is a part of its own), is there still a place he can shoot it from? If not, he is
walked into that part, and the enemy has 140 seconds to come or to die by itself, and the chapter 700 to end by a script of
its own. The word after `BEHIND` tells how it went:

| Word | Meaning |
|---|---|
| `part of` | the part he was walked into, with what is shut around it |
| `came`, `died by itself` | it did not hold him |
| `HELD` | it did neither. `then` tells what its death sets off: only if that is more than its spawner's own events does it hold the level |
| `THE LEVEL ENDS IT`, `HE GOES ON` | the level went on without its death |
| `LATE` | somebody a script sends to a marker did not get there in two minutes |
| `FRIEND FALLS` | a friend came down more than 2.5 m at once, with what a script waits for from him |
| `NO WAY TO` | an area, an item, a switch or a thing to break that a script waits for and he cannot get to or hit on foot; he is put there, and it goes on |

Read each line beside the level's script. It knows no lifts, jump pads or vehicles, and he may leap where a player would
not (which places he cannot get to at all is the next tool's question). It fails only on a panic. What it prints is game
content: keep it out of the repository.

```sh
SS2_BEHIND_LEVEL=3_3_chaolin_chambers \
  cargo test --release -p ss2-app --lib nothing_awaited -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_BEHIND_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_BEHIND_CHAPTER` | start at this chapter only | the level's start, then each chapter not reached |
| `SS2_BEHIND_THROW` | throw every enemy once, up to about this many metres, as a blast or a launcher would | 0: nobody is thrown |
| `SS2_BEHIND_SECONDS` | how long an enemy out of reach has to come | 140 |
| `SS2_BEHIND_MOST` | seconds of play from one start | 1800 |
| `SS2_BEHIND_ALL` | tell also the goals that went well | off |
| `SS2_BEHIND_EVENTS` | tell every event that a script could wait for | off |
| `SS2_BEHIND_PART` | `i/n`: every n-th level from number `i` on, counted from 0 | all of them |

A level takes from half a minute to five minutes in an optimised build.

## Whether a second player meets what the host meets

`crates/ss2-app/src/campaign_guest_tests.rs` (T08-116) plays a level with a real host (the whole app, a hosted game on a
manual clock) and one or more guests (replicas that take its snapshots and events through the real client path) in one
process, with no window, over an in-memory link: first a clean one, then `SS2_GUEST_LINK=bad` (100 ms and 20 ms jitter each
way, 2 % loss). The host is led chapter by chapter as in the arrive tool above. Every half second it lists, thing by thing
and by identity, what a player can meet or see on the host and on each guest (players and their vitals, enemies, items, props,
breakables, doors and movers with their collision, portals, effects, switches, barriers, force fields, script clips, music,
mission lines, camera scene, boss bar, counters, secrets, end of level) and keeps a difference open until it is gone.
A guest "Late" joins `SS2_GUEST_LATE` seconds into each chapter and is taken away after 14 s; one called "Ann" is there from
the start. `SS2_GUEST_DOES=guest` makes the guest's seat the one that goes to the scripts' places, and `SS2_GUEST_DIES` kills
him at that second of a chapter (he is revived as a seat is). One line per guest and chapter tells how long he took to be in
the game, which differences lasted 3 s or more, how many were brief, the largest jump of a thing near him that the host had
not moved, the bytes a second he was sent at most, how many milliseconds behind he saw things, and how many enemies the host
had alive at most (the waves of `7_4`, `7_7`, `2_4`). `GUEST DIFF` lines name each lasting difference, `GUEST BRIEF`
counts the brief ones, `GUEST KIND` sums them by kind. It judges nothing and fails only on a panic. What it prints is game
content: keep it out of the repository.

```sh
SS2_GUEST_LEVEL=1_1_jungle SS2_GUEST_LINK=bad \
  cargo test --release -p ss2-app --lib the_guest_meets_what_the_host_meets -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_GUEST_LEVEL` | level ids, comma separated, or `all` | none: the test does nothing |
| `SS2_GUEST_PART` | `i/n`: every n-th level from number `i` on | all of them |
| `SS2_GUEST_LINK` | `clean`, `bad`, or `phone` (T08-122: 150 ms, 60 ms jitter each way, 5 % of the packets lost in bursts of five on average) | `clean` |
| `SS2_GUEST_DOES` | `host`, or `guest` (whose seat is led) | `host` |
| `SS2_GUEST_MOST` | seconds of play from one start | 600 |
| `SS2_GUEST_LATE` | second of a chapter at which "Late" joins | 12 |
| `SS2_GUEST_DIES` | second of a chapter at which the guest is killed | 0: never |
| `SS2_GUEST_CHAPTER` | start at this chapter only | the level's start, then each chapter not reached |
| `SS2_GUEST_LIVES` | seconds an enemy lives before the tool takes it away (raise it to let a wave stand) | 6 |
| `SS2_GUEST_ALL` | tell every difference, not one of each kind | off |

Every guest holds the level as well as the host does: run one level at a time in one process. What it cannot judge: the
host's player is put from place to place, so a guest who is not led is left where he stands at each chapter (as he is when
he does not touch the portal); a difference that lasts less than a second can be the half second between two looks.

## What each player of a team sees (T08-120)

`SS2_SHOT_TEAM=<players>:<names>:<what,...>` draws what the players of a team get on the screen, with the functions the game itself draws
it with (`coop_shot.rs`) and made-up players, headless (no game, no window): over a level screenshot with the game's own HUD
(`--level 1_1_jungle --screenshot out.png --size 1920x1080 --hud --boss 0.5`), on the host's PLAYERS page
(`SS2_SHOT_SLOTS=players ... --screenshot main out.png`) and on the level-end statistics (`SS2_SHOT_STATISTICS=1`). Players are 1 to 8;
names are `short` (3 letters), `mid` (16), `long` (24), `cyr` (Cyrillic, 16 and 24) or `mixed`; what is `board` (the score table,
five-digit kills and deaths, pings of 155 to 935 ms), `guest` (it is seat 1's screen, not the host's), `names` (the names over the
heads, `bunch` puts them close together), `chat` (six lines with joined and left), `team` (the death lines), `mission` (a script line),
`dead` (the prompt to come back), `watch` and `out` (watching somebody, with and without lives), `wait` and `loading` (the host
does not answer, and the host's first snapshot), `tape` (the line of a recording that is watched). The pictures are game content: they stay in the scratch folder.

```sh
SS2_SHOT_TEAM=4:long:board,names,chat,team,mission ss2-app --level 1_1_jungle --screenshot out.png --size 1920x1080 --hud --boss 0.5
```

Looked at (1920x1080, 1280x720, 1024x768; 2, 4 and 8 players; names of 3, 16 and 24 letters, Latin and Cyrillic): the score table,
the names over heads (spread and in a bunch), six lines of chat with a boss bar and a script line, waiting for the host, dead and
waiting to come back, watching with and without lives, the PLAYERS page with seven names, the level-end statistics with eight
players. What was wrong and is fixed is in the roadmap line of T08-120. The multiplayer screens of the game have no list of the
players of a game that is being made (a lobby room with ready marks was removed, T10-018b); the host sees them on the
PLAYERS page of the pause menu.

## Four players in the three vehicle bosses, and a guest who comes late (T08-121)

`boss_duo_tests.rs` plays a team of any size now: with `SS2_GUEST_PACK=3` every guest takes the role of the boss on his own seat (the
Pyramid's fighter, the Dragon's turret and arrows, the Transformer's helicopter), and every stage acts on all guests (`gdie`, `bdie`,
`wipe` kill the whole team; `join` brings the last guest of the pack at the change, the others are there from the start).
`SS2_DUO_AT=<seconds>` acts at that time into the fight instead of at a change of the boss (the Dragon and the Transformer have
their one change at the start). The lines `DUO WHO` now carry the place of each craft that carries a player and `nearest pair` (the two
players that stand nearest to each other); after a `join` the `AFTER` lines carry `KIT` (the weapons each player owns, the one in his
hands, every ammunition that is not empty) and the boss snapshot. `SS2_WAVE_LATE=<s>` (with `a_big_wave_for_two_players`) lets the
last guest of the pack come that many seconds after the wave is up and prints `WAVE LATE` (his place, health, the nearest enemy, the kit)
at +1, +5 and +15 s.

Also, to follow who has a craft and why: `SS2_DUO_TRACE=<from>-<to>` prints a `TRACE` line whenever it changes in that window of
seconds (each seat alive or dead and in which craft, every fighter and where it stands, whether the level's script waits for a player
to be born, the births still owed, and the host's own state); `SS2_HOST_WAIT` and `SS2_GUEST_WAIT` are the seconds a dead host and a
dead guest look at the screen before they press fire (1.5 and 2.0; the game wants 1.0 s of the view of the body at least, so 1.05 is
the quickest a person can come back); `SS2_DUO_DEDICATED=1` makes the host a dedicated server (seat 0 empty, as `--dedicated` does);
in the single player's tool (`SS2_BOSSES=pyramid SS2_BOSSES_STAGE=death`) `SS2_BOSSES_NTH=<n>` does it at that change only and
`SS2_BOSSES_WAIT=1` makes a death wait for the fire key as in the game. `every_ride_driven` with `SS2_RIDES_PHASES=list` now ends
each level with a `RIDES vehicles` line: how many vehicles (not guns) a player can take there and the two that stand nearest.

```sh
SS2_DUO=dragon SS2_DUO_STAGE=join SS2_DUO_AT=40 SS2_GUEST_PACK=3 \
  cargo test --release -p ss2-app --lib two_players_in_every_boss_fight -- --ignored --nocapture
SS2_WAVE=7_4_arenas_junglestadium SS2_GUEST_PACK=3 SS2_WAVE_LATE=15 SS2_WAVE_SECONDS=40 \
  cargo test --release -p ss2-app --lib a_big_wave_for_two_players -- --ignored --nocapture
```

What it showed, host and three guests (bots; the seat of a guest is his number; the bots' guests were out of lives after two deaths):

| Fight | Four from the start | A fourth who comes in | The whole team dies at once |
|---|---|---|---|
| Pyramid `7_7` | four fighters at x 76, 71, 66, 61 (5 m apart), boss dead at 69 to 91 s | at 7 s: his fighter came to x 61, the spot of the third (0.1 m); **fixed**, now x 56 | in place (`bdie`): every one comes back after pressing fire (1.05 s at the quickest) and gets a fighter, in any order (see below). Out of lives (`wipe`): all four start the chapter again, in four fighters, the boss at 1,000,000 |
| Dragon `5_7` | one turret (one seat): one rides, the others hold arrows and wait; each takes it in turn; the boss dies at 134 to 557 s and the level ends for everybody | at 40 s: at the start place with the same weapons (250 bullets, 50 shells, no arrows), no seat; the others go on | all come back in place and take the turret in turn; out of lives: all at the start, the boss at 50,000 |
| Transformer `6_5` | helicopters appear at about 70 s, one for each player there (four for four, three for three) | at 100 s: on foot at the start, no helicopter (the three are taken); since T08-126 the script counts him in and makes one for him (a stand-in: the original leaves him on foot) | the host gets a helicopter again, the guests out of lives stay down; out of lives: all at the start together, the boss at 100,000 |

A wave (`7_4`, 139 enemies up): the guest who came 15 s in stood at the level's start (21 m from the nearest enemy) with 200 health and
200 armour and the same weapons, alive 15 s later; the host sent 340 kB/s to each of the guests.

Stand-ins: the bots teleport to a place with a clear line, take the arrows by teleporting to them and get their ammunition refilled; two
players at the Dragon's arrows stand on the same spot (a stand-in, not a game fault).

**Can a player end up without a fighter in the Pyramid fight?** The level's script (one thread, `Boss_Fight`) waits for `PlayerBorn`,
and for each birth makes a `HoverFighter_PyramidFight`, seats the born player in it (`macMountRide`) and puts it at
`61 + 5 * (his place in the list of players)` m. So a player has a fighter exactly when he was born while the thread waited, and the thread
is back at its wait in the same tick, so births one to a tick (the game tells them so) are all served. Followed with the tool (four
players, two players, a dedicated server of three and of one): the whole team dying in the same frame; host first (he waits 1.2 s, the
guests 3 s), guests first (3 s and 1.2 s), all after 1.05 s, and after the tool's own 1.5 s and 2.0 s; the host dying alone and a guest
dying alone: every one of them came back, one birth to a tick in the order they pressed fire, each in a new fighter with no other
fighter within 5 m, the boss going on. A single player who dies (`SS2_BOSSES_STAGE=death`, 1.2 s) starts the chapter again and is born
in a fighter. A fighter that is destroyed takes its rider along (the seat's flag; the tool's kill showed it: the craft goes and the rider
with it), so he too comes back through a birth. Two things were found and are not that: (1) **a fault of the tool**, which the first version of this
section took for a fault of the game: the bot's top-up of health gave a dead host full health again every frame, so he lay dead in the
game's eyes (waiting for the fire key) with full health in the bot's, never pressed fire, and stayed on foot for good; the top-up is for
the living now. (2) **a dedicated server's empty seat 0** was born to the scripts at the start of every chapter: the Pyramid's script
made a fighter for it that nobody rode (x 56, beside the first player's); an empty seat owes no birth now. The script does not count
seat 0 on a server (the list of players has none), and every real player there gets a fighter (3 of 3 at x 71, 66, 61; 1 of 1 at 61).
**Not checked:** a person; the way into the fight from the chapter before it (the tool starts the level at the fight's chapter; the
chapter before it has a script, `BossSequenceMacro`, that makes one `PlayerVehicleSpawner` craft for each player at the spawner's
place and starts the fight; what the game does with those and whether a person's birth into the fight follows as in the tool was not
followed).

**Craft that overlap.** The nudge of T08-121 is narrow now. It happens only where a script puts a player into a craft
(`EnterRide`, `macMountRide`: the Pyramid is the only level script that mounts a player, checked in the dump of the scripts of all 58
levels: no other one has a player mount) and only when another vehicle stands within 1.5 m of it (level). It takes the first of 8 places
(5 m to its left, 5 m right, 10 m left, ...) with no other vehicle within 4.5 m, no wall or body on the way or in the craft's place (a
ball of 0.8 m is moved there), and ground under it at the height of the ground under the old place (ground vehicles); with none it
stays. The use key never moves a craft. Levels with more than one vehicle a player can take (placed, or made by a spawner), from
`RIDES vehicles` with the nearest two (m): `1_1` 2 (45), `1_4` 5 (23), `1_7` 3 (12), `3_4` 5 (5.7), `5_1` 4 (13), `5_2` 7 (4.5), `6_2` 3 (5.9),
`6_5` 4 (49), `7_1` 3 (3.9), `7_4` 5 (4.2), `7_6` 2 (48), `7_7` 4 (4.6); none comes within 1.5 m, and none of them has a script that mounts
a player but `7_7`, so nothing moves there. (A spawner that makes several craft at one place is counted once.)

## A game of four (T08-119)

The guest tool above plays a game of four (a host and three guests) and more: `SS2_GUEST_PACK=n` makes `n` guests join at the start
(called Ann, Bob, Cy, Dee, Eve, Fay, Gus, seats 1 to 7), each one a replica of his own over his own in-memory link; with
`SS2_GUEST_MAXP=8` a host takes up to eight (the default is four, a fifth is refused with "the server is full"). "Late" comes
after them (`SS2_GUEST_LATE`), so `SS2_GUEST_PACK=2 SS2_GUEST_LATE=12` is a game of four in which the fourth arrives 12 s in.
Every guest is compared with the host and gets his own lines (`GUEST ... Ann run`, `Bob run`, ...), and a difference that lasts
for one guest only is printed as `guest-specific`. `SS2_GUEST_LINK=bad` with `SS2_GUEST_BAD_LAST=1` puts only the last guest on the
bad link; `SS2_GUEST_DIES_ALL=1` makes `SS2_GUEST_DIES` kill all guests, not the first one.

| Line | Meaning |
|---|---|
| `GUEST SPREAD` | at the start of a chapter and at the end: how far each seat is from the place the chapter puts it at (the original's start offsets), whether a seat has no floor under it, and the two seats that are nearest to each other |
| `GUEST RATE` | per guest: the kilobytes a second sent to him, mean, 99th percentile and largest, sampled every half second |
| `GUEST SENT` | the same for everything the host's link sends (all guests together) |
| `GUEST COST` | per number of guests: wall time of one frame of the host, of the game step of one tick, and of the snapshots for all guests of one snapshot tick (mean, 99th percentile, largest); the host's frame in this tool includes a replica per guest, so only the other two lines are the host's own |
| `GUEST KILL` | with `SS2_GUEST_KILLS=1`: a thing that the guest took away because the host's snapshots no longer named it, and when it was made |

`snapshot_cost_for_three_guests` (`coop_replication_tests.rs`, `#[ignore]`) times the snapshots for three guests made together and
one by one in the same process, with a crowd of 20, 60 and 140 enemies, and checks that the bytes are the same.
`boss_duo_tests.rs` has the same pack: `SS2_GUEST_PACK=3 SS2_DUO=...` lets the other guests shoot with the minigun beside the first
one (the Dragon's, Pyramid's and Transformer's own roles are every guest's own since T08-121), and `a_big_wave_for_two_players` puts every
guest of the pack in the thick of the wave and prints `WAVE COST`.

```sh
SS2_GUEST_LEVEL=5_6_skyislands SS2_GUEST_PACK=3 SS2_GUEST_LATE=0 \
  cargo test --release -p ss2-app --lib the_guest_meets_what_the_host_meets -- --nocapture
```

The rig tests that do not need the game (`coop_four_tests.rs`, `play_four_tests.rs`, one in `entities_rides_tests.rs`): a fifth
who joins reads "the server is full"; a guest on a bad link does not change what the other two are sent; one leaves and one joins
in the same second; all four die and each comes back by his own press; four starts are apart; a team of four is over when all
four are out of lives; the host dies while two guests lie dead; enemies are tougher for four as the original's rule has it; four
players and two seats on a ride: two ride and two wait.

## Two players in a boss fight, and in a big wave (T08-117)

`crates/ss2-app/src/boss_duo_tests.rs` (a part of the guest tool above, `#[ignore]`, does nothing unless `SS2_DUO` or `SS2_WAVE`
is set) plays the seven end bosses with a real host (the whole app) and a guest (the real client path: the input of a client,
its view and weapon keys, `view_tick`, `fire_seq`, the use key) over the in-memory link, without a window. The host has the
single-player fight bot of the section above; the guest has a bot of his own that teleports to a place with a clear line,
arms the minigun, aims from his own predicted view and fires (the Dragon: arrows picked up, the use key pressed beside the
turret; the Pyramid: his own fighter, and back; the Transformer: a helicopter, one rocket press a shot). At each change of
the boss (the same ones the single-player tool counts) it prints, a moment later, how the host and the guest each see the
boss (health, state, animation, bar and its name, music), every ten seconds who is where (vitals, deaths, ride, riders), and
the guest's own differences, bytes a second and age as above.

```sh
SS2_DUO=pyramid SS2_DUO_STAGE=join SS2_DUO_NTH=1 SS2_GUEST_LINK=bad \
  cargo test --release -p ss2-app --lib two_players_in_every_boss_fight -- --ignored --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_DUO` | parts of the boss names as above, or `all` | none: the test does nothing |
| `SS2_DUO_STAGE` | `fight` (both there from the start), `join` (the guest comes at the change), `gdie`, `hdie`, `bdie` (the guest, the host, both are killed by a hit that goes through spawn protection), `gleave` (the guest's link ends); T08-118: `gout`, `hout` (the guest, the host has every life but the last spent, then dies: he stays dead while the other plays on), `wipe` (both, as `gout` and `hout` together; at game over the tool presses Continue), `hit` (one hit of 10 on the boss, and what it did) | `fight` |
| `SS2_DUO_NTH` | the changes of the boss to do the stage at, comma separated | 0 |
| `SS2_DUO_SHOOTERS` | `both`, `host` (the guest idles) or `guest` (the host idles) | `both` |
| `SS2_DUO_WHO` | seconds between the lines that say who is where | 10 |
| `SS2_DUO_DIAG` | T08-118: with it, each of those lines is followed by `DUO DIAG`: whether the host fires, weapons and bullets of both, the line to the boss from each, the boss's health and hands | off |
| `SS2_DUO_STILL` | T08-118: the host bot keeps its place while the boss's health falls (the single player's tool does; beside a second shooter it then hits nothing) | off: a new place every 4 s |
| `SS2_GUEST_LINK`, `SS2_BOSSES_*` | as above | clean |

Stand-ins the tool has: both players are put at a place with a clear line to the boss (a teleport) and their ammunition is
refilled (the guest's minigun is given again after a respawn); the Transformer is fought on foot with the valve item teleported
(`SS2_BOSSES_ONFOOT=1 SS2_BOSSES_VALVE=1`, as the single player's tool does); the Dragon guest teleports beside the turret and
then sits in it by the real use key; a ride below half health is mended (counted in the last line). A fight that does not
end within `SS2_BOSSES_MAX` seconds is printed as ended without a boss death; after the host (or both) died, the host bot did not bring
some fights (Kleerofski, Chan) to an end: T08-118 found why (the bot held the fire key through its respawn, and the press that
brings a dead player back is spent on the respawn, so its gun never fired again) and fixed the bot.

The host comes back from a death by its fire key (`set_respawn_on_fire(true)`, as in the game), and the bots let go of fire for a frame after a respawn: the press that brings a dead player back is spent on the respawn, so a held key never fires again (T08-118: this was why the host bot of Kleerofski and Chan never finished after a death).

`a_big_wave_for_two_players` (`SS2_WAVE=7_4_arenas_junglestadium,2_4_woodstock`, `SS2_WAVE_N` enemies alive at once, 100,
`SS2_WAVE_SECONDS` they stand, 60) makes the wave with the level's own spawners (a stand-in for the scripts that raise one), puts
the host and the guest in the thick of it every five seconds, keeps both alive and prints every five seconds how many are
alive, the bytes a second to the guest, the interpolation delay and what the host's last snapshot left out; at the end the
guest's line, lasting differences and arrivals as above. The enemies are not taken away (`SS2_GUEST_LIVES` is huge). T08-118: the arrival lines also say how near a player came to each late thing (`GUEST ARRIVE NEAR`: the late things within 60 and within 150 m, the worst, how many later than 3 s), and `SS2_WAVE_WATCH=<host id>` prints, every change, `TRACE` lines for one thing of the host for the first guest: what the host's filter made of it (class, new or changed, wanted, chosen, the bytes that had to go against the pool), the snapshot it was last sent in, the host's confirmations, and the guest's map (`guest says`: why the guest could or could not make it). A late thing is followed with it from the host's tick to the guest's world.

T08-118 in numbers. Boss fights, clean link, two changes of each fight: ZumZum ends at 52 to 390 s (host dead at the first heal, change 3: 388 s,
open), Chan 231 to 433 s, Kleerofski 47 to 253 s, Dragon 78 to 175 s, Kwongo 341 to 716 s, Pyramid 82 to 162 s, Transformer 480 s when the host is
killed or out (the guest's rockets), never within 900 s otherwise (the host bot is on foot). The late things of a wave (`7_7`, bad link: 35 s) were the
byte cap spent on what must go (5 to 10 kB against a pool of 3 to 4 kB): an attacker is always sent only within 80 m of a player (a boss and a dead
one anywhere), and what may wait gets the larger of what the pool has left and `Budget::may_floor` (1500 B). Old to new, `7_7` bad / clean, `7_4` bad /
clean: lasting differences 96 / 111 / 33 / 57 to 1 / 0 / 0 / 0, worst late thing 35.3 s / 0 / 5.8 s / 0 to 3.5 s / 0 / 2.2 s / 0, late things within
60 m of a player and later than 3 s 10 to 0 (worst 1.8 s). Cost: brief differences `7_7` clean 168 to 218, bad 213 to 240; most bytes a second `7_7` clean 416 to
434 kB, the others within 1 %; in a normal fight (`5_6_skyislands`, 14 runs each) bytes and differences are as before. Not done: standalone parts
of a snapshot (the late things were not a lost snapshot).

T08-122 tools. `SS2_GUEST_LINK=phone` is a phone's link: 150 ms and 60 ms jitter each way, and 5 % of the packets lost in bursts of five on
average (`Bursty` in `campaign_guest_tests.rs`: a good and a bad state with a chance at every packet to change, both directions, seeded). The
boss tool (`SS2_DUO`) ends with a `HITS` line: how much of the boss's health the hits of each seat took and what he took back (the seat is the
one whose turn it was at the hit, which is right for a bullet and not for a rocket in the air: those count for the host); the `DUO WHO` lines
tell the same so far, the host's fire key, its camera, its health and whether the boss is open, and with a ride they name its rockets
(`PlayerHelicopter#950`, seat, ammunition of the first two guns); `SS2_DUO_DIAG` also says what keeps the host's gun from firing (the cutscene
lock, being alive, the weapons put down, the hands busy). `SS2_BOSSES_MUTE=1` makes the Transformer's helicopter pilot of the host fly and not
shoot (so that what the guest's helicopter does can be seen alone), `SS2_BOSSES_QUIET=<seconds>` keeps the key up that long after a respawn,
`SS2_BOSSES_TAP=1` makes a dead bot tap the fire key instead of holding it. The bot lets go of the fire key for a frame whenever the game says
its hands are busy (`PlaySession::hands_busy`): the press that was held through a respawn or a restored chapter was spent on it, and the weapon
waits for the next one, as it does for a person.

### What the guest meets over a bad connection, leading (T08-122)

`SS2_GUEST_DOES=guest`, `SS2_GUEST_LEVEL=all`, the bad link, 42 levels, 397 starts: join 0.5 to 1.1 s (median 0.6 s); 14,417 things came to him
after being missed, 95 % within a second, the worst 0.9 s; 152 were still on the way at the end of a start and 22 went before they came; at most 163 ms
behind and 549 kB/s; 70 lasting differences in 49 starts. Their causes, worst first: items and props that fall out of the level on the host (`5_2`
item 973, `5_5` items 1208 and 1209, `2_3` prop 1537, `3_5` health item 374) and are never removed, so the two sides stand at different depths of
the same endless fall (30 to 93 m; single player has the same leak; not seen); the guest who walks off the end of `2_4` falls 21 km (the tool's
walker, not the link); script barriers of moving platforms 0.6 to 1.4 m off for 4 to 15 s (`2_3`, `2_4`, `5_1`, `6_3`: T08-116's known case);
`Door001` collision 0.75 m low for 4 s at the start of `1_1` and `3_5`; the `Portal_01` collision of `5_1`; `5_2` the guest's shake counter of a
switch (4 against 250); `7_7_mental` corpses beyond 150 m (host 1, guest 0, by design). Jumps: 6,317, of which 5,417 are the host's own; the other
900 are fast enemies (Rhino 1.3 to 2.1 m, Simba, Neanderthal, Scorp, Lizard, Witch) after a lost snapshot; a guest-led clean link
(`7_6`, `3_4`, `1_3`) has none. 14 levels did not end by their exit (`1_3`, `1_4`, `1_6`, `3_3`, `3_5`, `4_4`, `5_7`, `6_3`, `6_4`, `6_5`, `7_1`,
`7_4`, `2_6`, and `7_7` which has no exit); the eight of them run with the host leading on a clean link end just the same, so it is the tool's
walker (T07-099). The phone's link on `1_1`, `2_3`, `2_4`, `3_4`, `5_1`, `5_2`, `5_5`, `6_4`, `7_2`, `7_6`: join 0.97 s at most, late things 1.1 s at worst
(one over a second), 236 ms behind, 439 kB/s, 31 lasting differences in 14 starts (same kinds), 781 enemy steps over 1 m not made by the host.

Two helicopters, `6_5_bossarena`, `SS2_BOSSES_ONFOOT` and `SS2_BOSSES_VALVE` not set, so host and guest both fly and shoot: the boss dies at 210.7 s
and the level is left at 216.7 s on the clean and the bad link alike; the host's shooters alone take 179.6 s; the guest's alone (host silent, on
foot) never in 900 s: the six rockets of his first boarding take about 165 health each, and the bot never boards again. The guest's craft: no jump the
host's had not made, 5 prediction corrections on the bad link (15 clean), 109 ms behind at most. Stand-ins: the mended helicopter, the refilled
ammunition, the teleports of the tool.

ZumZum (`2_6_bossarena`, `SS2_DUO_STAGE=hdie` at change 2, 3 or 4): 388 s because the host's gun does not fire after the script's respawn. The
respawn press (the held fire key) is spent, the weapon waits for the next press (`hands_busy`), and the bot keeps the key down. With the key let
go for a frame the fight ends in 51.7 s (host dies at change 2, 3 or 4), as the plain fight does. A lone shooter without any death takes 389 s (host) or 418 s
(guest): with two players present each does 72 to 77 health a second (two thirds of the damage), he heals about 64 a second by the
`(5999, 5000, 100)` cycle rule, and the heal is not scaled, in ours and in the original. Whether the original also spends a held key on a script's
respawn is not known.

### Jumps of what is drawn (T08-123)

The guest tool does not draw: its puppets stand where the newest snapshot put them, which a player never sees (the app draws every
remote puppet between two snapshots, at the render time, `set_render_time_us`). The `GUEST` lines for jumps (`jumps N (M the host's
own)`) count those held places; the figures of T08-122 (900 on the bad link, 781 on the phone's) were of them, and the picture of a
player had far fewer. Since T08-123 the tool also asks the session where each puppet is drawn (`remote_puppet_probe`) and counts the steps of
over 1 m in one frame within 30 m of the guest that the host's puppet did not make: `GUEST DRAWN` (the counts of 1 to 1.5 m, 1.5 to
2, 2 to 3, over 3), `GUEST JUMPCAUSE` (by how the track was read in the frame before and in this one, whether a snapshot came, whether
the render clock stepped, how long the puppet had been silent, whether the host's puppet had moved meanwhile) and `GUEST SLEW`
(how far the render clock was from the time found afresh). `SS2_GUEST_EASE=off` counts without the slide of `Ease`.

Five levels (`1_3`, `3_4`, `5_2`, `2_3`, `7_6`), the guest leading, 300 s each: steps over 1 m in one frame of what is drawn,
before and after.

| link | at the start | the clock even (`RenderSlew`) and the guess held | and the slide (`Ease`) |
|---|---|---|---|
| clean | 0 | 0 | 0 |
| bad (100 ms, 20 ms jitter, 2 %) | 3 | 7 | 0 (40 starts) |
| phone (150 ms, 60 ms jitter, 5 % in bursts) | 33 (28 of 1 to 1.5 m, 4 of 1.5 to 2, 1 of 2 to 3) | 7 | 0 (27 starts); 0 more on `1_1`, `2_4`, `5_1`, `5_5`, `6_4` (41 starts) |

Causes of the 33 on the phone's link: 25 the render clock stepped (it was found afresh each frame from the newest snapshot's arrival, so a
late snapshot or a rising delay moved it by the jitter, and a running Rhino 1.0 to 1.4 m in one frame), 4 the guess forward ended
(150 ms after the newest snapshot a runner was put back at the newest snapshot, the whole guess at once), 4 the end of a silence of 200 to 300 ms
(the last record of an enemy that had stopped was lost: nothing tells the guest it stopped, the guess ran on, and the host, which learns of a loss when
the confirmation fails to come, tells it again after 7 snapshots). The same enemies jump on the bad and the phone's link (`Clown` at
293 s of `3_4`, `Neanderthal` at 14 s of `1_3`): the loss is the same in both. Not one of them was left out by the host's choice: the puppets
were within 30 m, where everything that changed is sent. The host's player, drawn on the guest's screen, made no step of a metre that he did not make.

Unchanged by it, to the digit: joining (0.07 s clean, 1.07 s at most on the bad link, 0.88 s on the phone's), the bytes a second (the most 138.7, 269.7
and 279.1 kB/s), the lines of the ledger (every `GUEST` line of the clean link is identical before and after), and the interpolation delay
(66, 145 and 215 ms behind at most). The render clock itself: on the clean link it is the time found, frame for frame; on the bad link it was at most
26 ms behind the time found afresh and 79 ms ahead of it (2 ms off on average), on the phone's 63 ms behind and 150 ms ahead (8 ms off on
average; ahead while a rise of the delay is spread out), over 153,000 to 169,000 frames each.

## Where the player can get to, and whether he can leave

`crates/ss2-app/src/campaign_stuck_tests.rs` (T07-097) loads a level as the app does (from its start and from each chapter's
place, with that chapter's doors and barrier fields as they stand then) and floods it with the player's own walker
(`ss2_physics::controller::Walker`, the level's gravity, its water): from every new cell of a coarse grid it tries 16
headings walking, crouched, jumping from where he stands and jumping out of a run (and with the serious speed and the serious
jump when the level has both power-ups). Where a try comes down is a new cell, a death (a killer or the level's heights), a
place under the floor he started over, or a place inside a wall. A blast (40 m/s, down, up and slanting) is thrown from every
fifth cell as a probe of the floors only. It tells, per start:

| Line | Meaning |
|---|---|
| `STUCK ==== level from chapter at place: N cells` | the flood; `(CAP)` means it stopped at the cap, so the level is only partly flooded |
| `STUCK CLOSED n cells ... FINE m cells = TRAP` | a group of cells that nothing leads out of, and a finer walk (0.4 m cells) from it also finds no way out and no death: a pit, a notch, a roof; `not a trap` when the fine walk escapes |
| `STUCK GOAL`, `STUCK BIG` | a closed group where a chapter begins, or one too big to be a notch: where the flood ends |
| `STUCK THROUGH a floor`, `STUCK INSIDE a wall` | a try whose feet's track went from over a floor to under it and stayed there, or that ended with the body in a wall |
| `STUCK START chapter: floor x m under his feet` | whether he starts on a floor and not in a wall |
| `STUCK PAD name ...` | where each launch pad throws him, with the keys let go and with forward held |
| `STUCK POOL name ...` | a pool (a water box) he cannot leave from the bottom, from five places |
| `STUCK UNREACHED`, `STUCK NOT COVERED` | an item, a key, a weapon, a secret or a detector area that no cell and no fine walk near it touches, and one that the flood did not come near (cap or budget) |
| `STUCK REACH level kind: a of b` | the sum |
| `STUCK NEXT ok / NOT REACHED / NOT COVERED level A to B` | T07-098: from chapter A's place, a search that always takes the cell nearest chapter B's place (walking, crouching, jumping, running and jumping, up to `SS2_STUCK_NEXT_CAP` cells): found; the flood ended with no way (`NOT REACHED`, with how near it came); or it was stopped by the cap (`NOT COVERED`); a `NOT REACHED` also tells whether it is reached with every barrier field off (a script switches them), the nearest cell, and the named doors, movers, lifts, teleporters and barrier fields between it and the place, with what the level's scripts do to each (`[script: Open]`, or `none`) |
| `STUCK PADWAY pad from chapter` | T07-098: for a pad whose throw kills, whether he can walk to it from that chapter's place (same search) |
| `STUCK CLOSED ... FORCE FIELD name` | a closed group with a force field (an updraught) over it: the flood pushes him with the fields as the game does, so one that is still closed with a field over it needs a look |
| `STUCK LOOK ...` | with `SS2_STUCK_LOOK`: what stands round a place |

```sh
SS2_STUCK_LEVEL=1_2_ApproachingVillage SS2_STUCK_STARTS=1 \
  cargo test --release -p ss2-app --lib nowhere_to_be_stuck -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_STUCK_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_STUCK_CHAPTER` | start at this chapter only | the level's start, then each chapter not reached |
| `SS2_STUCK_STARTS` | the most starts per level | all |
| `SS2_STUCK_CAP` | the most cells of the first start (a later start gets a third) | 15000 |
| `SS2_STUCK_CELL_CM` | the cell across, centimetres (a cell is half a metre high) | 200 |
| `SS2_STUCK_DIRS` | headings (8 to 64) | 16 |
| `SS2_STUCK_REFINE` | the most things per start looked for with a fine walk near them | 60 |
| `SS2_STUCK_POWER`, `SS2_STUCK_BLAST` | `0` leaves the power-up tries or the blast probes out | on |
| `SS2_STUCK_TRACE` | `x,y,z,heading,how` (`walk`, `crouch`, `jump`, `run`): tell every step of that one try and the surfaces round it, and stop | none |
| `SS2_STUCK_PART` | `i/n`: every n-th level from number `i` on | all of them |
| `SS2_STUCK_NEXT_CAP` | the most cells of the search from a chapter's place to the next chapter's place (T07-098) | 6000 |
| `SS2_STUCK_HOWS` | `walk`: only walking and crouching (what a player does without jumping) | all |
| `SS2_STUCK_SETTLE` | the frames the game runs before a start is flooded (a chapter's script opens what it opens on a timer: 900 is 15 s) | 40 |
| `SS2_STUCK_SCRIPT` | an entity's name: tell the lines of every script program round that name (what the scripts do to it), and stop | none |
| `SS2_STUCK_FIELDS` | `0`: the level's force fields do not push him | on |
| `SS2_STUCK_LOOK` | `x,y,z[,radius]`: tell the named things, force fields, collision models (with or without their own collision mesh), killers and barrier fields round a place, what the body touches there and the height of the surfaces round it, and stop | none |
| `SS2_STUCK_DUMP_FILE` | with `SS2_STUCK_LOOK`: write the level's static triangles round the place to this file, and the barrier faces to the same name plus `.barriers` | none |

A flood of 6000 cells takes four to eight minutes in an optimised build, so most levels are only partly flooded: read the
`(CAP)` and `NOT COVERED` lines as "not looked at", not as "unreachable". What it cannot judge: a door or a barrier that a
script opens later is as it stands at that chapter's start; a try starts at rest at the cell's first place; the characters'
bodies are not in the way; a thing that a script gives or that stands behind something that breaks is `UNREACHED` here.
Half of the first oddities were the tool's own (a place only a crouch gets to must be started crouched, a walk down a steep
slope is not a fall through it): look at one with `SS2_STUCK_TRACE` before believing it. What it prints is game content: keep
it out of the repository.

### Doors, and the way on through them (T07-099)

Two data-gated tools (`campaign_doors_tests.rs`, `campaign_ways_tests.rs`, both children of `campaign_stuck_tests.rs`) and a switch of the
arrivals tool answer whether a player can go on when doors, lifts and scripts stand in the way. The tools give a level's doors their real
detection boxes first (`Driver::solid_doors`, as the app does with `door_render::make_solid`; the earlier flood saw a 1.6 m ball).

| Tool | Gives |
|---|---|
| `every_door_opens` (`SS2_DOORS_LEVEL`) | one `DOOR` line per door: its model and place, locked or not, who may open it, the detection box (size and place along its axis) or `has no detection box`, whether it shut again, which scripts act on it, and a verdict from a real `PlaySession`: the player put 3 m before it on each side walks at it for `SS2_DOORS_SECONDS` (3): `opens`, `opens from one side (+ or - only)`, `opens once a script has run: [..]`, `never`, `never (scripts only lock or name it)` |
| `every_chapter_goes_on` (`SS2_WAYS_LEVEL`) | for each chapter and the next one's place, a search in rounds: flood (walk, crouch, jump, run and jump), stop as soon as a try touches a door's box or an area a script waits for, act as the game would (an unlocked door opens, an area is entered, a thing he is near is picked, used or destroyed, every enemy dies), play `SS2_WAYS_ADVANCE` (4) seconds, and flood again from where the change is, carrying what stands on a moving part along with it. A door that waits for a script the search cannot bring about is named with what its script waits for. Lines: `WAYS ok`, `WAYS ok-IF-DOOR-OPENS` (the way exists once a named door has opened), `WAYS NOT REACHED` (the flood ended), `WAYS NOT COVERED` (the cap or the time stopped it), `WAYS LEVEL ENDED` (an event taken as done ended the level) |
| `SS2_ARRIVE_DOORS=1` with `every_enemy_arrives` | `ARRIVE DOOR level from chapter: name #index at place: unlocked <t or never>, open <t or never>`: when the chapters' scripts first unlocked and opened each door |

Variables of the ways tool: `SS2_WAYS_CHAPTER` (one chapter), `SS2_WAYS_PART` (`i/n`), `SS2_WAYS_CAP` (2500 cells, times the round), `SS2_WAYS_ROUNDS`
(12), `SS2_WAYS_SECONDS` (900: after this a pair is `NOT COVERED`), `SS2_WAYS_SETTLE` (300 frames before the first flood).
The doors tool also has `SS2_DOORS_ONLY` (a name) and `SS2_DOORS_CHAPTER`. `SS2_STUCK_SCRIPT` now prints the entities each name is bound to
(`name=#index`) and takes `#index` as a name; `SS2_STUCK_SCRIPT_LINES` is how many lines it prints round each match. What it cannot do: a
lift or mover moves only when a script plays it, so a ride is followed only when a script has run in the search; a thing a script waits for
that is not in the list of what a player brings about is taken as done only after everything else was tried, one at a time and the nearest to the
place first (`taken as done (not walked to)`): a pair that is `ok` only through those says so in its line.

### Every lift and every ride (T07-100)

`every_lift_carries_him` (`campaign_lifts_tests.rs`, a child of `campaign_stuck_tests.rs`) lists the movers of a level a player can stand on whose
clip moves them half a metre or more, and rides them in a real `PlaySession`: the player is put on it (or beside it), the events its script waits
for are raised one after another until the clip runs, and he is followed to the end. `two_on_a_lift` (`campaign_lift_duo_tests.rs`, a child of
`campaign_guest_tests.rs`) rides one of them with a host and a guest. Neither opens a window; both do nothing unless asked.

| Line | Meaning |
|---|---|
| `LIFT RIDE`, `LIFT DECORATION`, `LIFT HARDLY MOVES` | the list: name and index, clip, the chapter it belongs to, which script starts it after what, the way (end against start, seconds, top speed, the biggest jolt between two frames, the turn), how many places there are to stand on it, its models. `DECORATION`: nobody can stand on it |
| `LIFT HULL ...` | a static model whose own clip moves one of its hulls: these push, but do not carry sideways |
| `LIFT still / walk / jump / edge ...` | one ride: `carried`, `carried, but slid`, `OFF IT`, `PUSHED THROUGH or left under it`, `could not stand on it`, `never started`, `DIED`; how it was started (`BY HAND`: nothing that the tool could raise started it), where he ended and where his place on it ended, when he was off it, and how far he walks from there towards the next chapter's place |
| `LIFT late ...` | he stands beside it and it leaves: whether it comes back |
| `LIFT save ...` | a save in the middle of the way, loaded into a second game that goes on beside the first |
| `LIFT die ...` | he dies in the middle: where he and the lift are after the restart |
| `LIFT DUO ...` | how far the guest's picture of himself is from his place on the lift, its biggest step in one frame, how far it is from the host's, where both ended; for the one left behind: where each portal that is on takes him, and what becomes of him when he jumps after the lift |

```sh
SS2_LIFTS_LEVEL=5_6_skyislands SS2_LIFTS_HOW=still,jump SS2_LIFTS_SECONDS=230 \
  cargo test --release -p ss2-app --lib every_lift_carries_him -- --nocapture
SS2_LIFTS_DUO=both,host SS2_LIFTS_LEVEL=5_6_skyislands SS2_LIFTS_ONLY=AnimatedMover003#3 SS2_LIFTS_CLIP=Fly \
  SS2_LIFTS_CHAPTER=Chapter003 SS2_GUEST_LINK=phone \
  cargo test --release -p ss2-app --lib two_on_a_lift -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_LIFTS_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_LIFTS_HOW` | `list`, `still`, `walk`, `jump`, `edge`, `save`, `die`, `late`, or `all` | `still` |
| `SS2_LIFTS_ONLY`, `SS2_LIFTS_CLIP`, `SS2_LIFTS_CHAPTER` | one mover (the start of `name#index`), one clip, the chapter to start from | every one, the first chapter whose start its script waits for |
| `SS2_LIFTS_PART` | `i/n`: every n-th level from number `i` on | all of them |
| `SS2_LIFTS_SECONDS` | the most seconds of one ride | 120 |
| `SS2_LIFTS_FLOOD` | the most cells of the walk from his end | 200 |
| `SS2_LIFTS_TRACE` | `n`: tell where he and his place are at every n-th tick | none |
| `SS2_LIFTS_DUO` | who is on the lift when it goes: `both`, `host`, `guest`, `dies` (both, and the guest dies half way), `hops` (both, and the guest jumps once a second). The link is `SS2_GUEST_LINK`. Give the ride's own chapter with it: from the level's first one, what lies on the way (barriers) may still be shut | none: the test does nothing |

The enemies are taken away and he is kept healthy, so only the ride is judged. A lift whose clip begins elsewhere is first brought there by
playing the clip that ends there (`brought to its start by hand`). A jumper jumps once a second. What it prints is game content: keep it out of the
repository.

### The ends of `1_6` and `3_3` (T09-710)

The generic bot (`auto_*`) is lost in both levels, so their last chapters are played step by step in a real session, up to the exit
(`campaign_endings_tests.rs`, two data-gated tests by hand, no window, under a minute each in an optimised build):

```
cargo test --release -p ss2-app --lib -- --ignored --nocapture --test-threads=1 the_end_of_
```

`NOT WALKED: ...` says where the player was put instead of walking there. In `3_3` he gets to the last symbol by himself: one column of the
row stops 1.1 m over the floor, the others 3.6 m. Its jump pad throws him on to the next one, if he flies on from the pad's far side: at a
run a throw carries him 16 m, and the columns are 20 m apart.

## The weapon in view after a shot (`SS2_SHOT_FIRED`, T09-890)

`SS2_SHOT_FIRED=<seconds>` draws a level screenshot's weapon (`--weapon <number>`) as it is that long after a shot, its `Fire` clip
at its own speed: the launchers' screens counting down, the Serious Bomb's lighter and fuse. Without it the weapon is at rest.

```sh
SS2_SHOT_FIRED=0.8 ss2-app --level 1_1_jungle --screenshot out.png --size 1600x900 --weapon 11
```

## Flicker and popping (`SS2_SHOT_FLICKER`, T04-158)

Single stills cannot show a thing that flickers or pops, so this tool looks at a level the way a player does: a camera that
stands still, walks, turns and lets time pass, with the grey picture of every frame compared with its neighbours. It draws
with the real renderer (the level's own fog, blooms, particles and shadows) and needs a window-less GPU, no sound and no game
in play.

```text
SS2_SHOT_FLICKER=<folder> ss2-app --level 1_5_city_suburbs --screenshot x.png --size 800x450 --data "<install>"
```

The camera visits the level's start and up to `SS2_FLICKER_PLACES` (default 4) of its chapter places, each in three
headings. At every view it makes four runs and judges each by blocks of the grey picture (4 px for the still run, 8 px for
the moving ones):

| Run | What the camera does | A find is |
| --- | --- | --- |
| `still` | six frames, the camera moved by 0.4 mm or 0.01 degrees | `unstable`: a patch that changes when nothing moved by more than a hair (depth fighting, a draw order that flips) |
| `walk` | 3 cm steps forward, up to 200 frames, at most 6 m, stopped by a wall | `pop`: a patch that jumps in one frame and stays changed, while its neighbouring frames move little |
| `turn` | 0.15 degrees a frame over 30 degrees | `pop`, as above (a thing that appears or vanishes at the view's edge) |
| `time` | 120 frames of 1/60 s, the camera still | `blink`: a patch that is different for a frame or two and then back (a draw order that flips, a shadow that jumps) |

Each find prints one line, `FLICK spot <view> <run> <kind> frames a..b rect ... peak P total T means [...]`, with what the
camera looks at (the solid's distance and the placements whose boxes the ray crosses, with their switch distances) and, for a
`pop`, `split r`: the picture half way between the two frames is drawn too, and `r` is how far along the jump it already
is; a jump that falls entirely in one half (`r` under 0.25 or over 0.75) is a real pop, one near 0.5 is a thing that moves
over the picture, and a near texture that moves a few pixels a frame is the commonest false find. The worst
`SS2_FLICKER_KEEP` (default 3) finds of a run get a strip of three frames and their enlarged difference, written to the
folder: it is game content and stays out of the repository. `SS2_FLICKER_ONLY` (`still,walk,turn,time`),
`SS2_FLICKER_VIEW` (a part of a view's name), `SS2_FLICKER_VIEWS` and `SS2_FLICKER_PLACES` narrow the run; `--no-particles`
leaves the particles out, to tell a blink of the fires from one of the models; `SS2_FLICKER_LODBIAS=<n>` draws every model at the level of detail of a distance 2^n times as far (a pop that goes away with it is a level swap) and `SS2_FLICKER_MATERIALS=1` prints the material and the shape of every part of every level of detail of the models a find looks at. The thresholds and the grouping of cells into
finds are unit-tested in `flicker_scan.rs`; what a find is has still to be decided by looking at its strip.

## Nobody jerks: poses, not pictures (T09-881)

A picture scan sees a pop only where it is big on the screen; this one writes down what a body does, bone by bone, frame by
frame, and finds the frame where a bone steps far more than the steps round it, goes somewhere else for a frame and comes back,
or where the whole body stands still in the middle of a movement and then catches up. No window and no sound; the offscreen
renderer is only the app's own posing (`puppet_render::pose`) run as the app runs it: the simulation stepped by the frame, the
draws rebuilt when the roster changes, then posed every frame. The scanner (`pose_scan_tests.rs`: `scan`, with unit tests on
made-up bones) knows nothing of the game.

```text
SS2_POSES=1 SS2_DATA_DIR=<install> cargo test --release -p ss2-app --lib the_pose_scan -- --nocapture
SS2_POSES_WEAPONS=1 ... the_weapon_scan      # every weapon in the hand: up, rest, fire, rest, fire, reload, down
SS2_POSES_GUEST=1   ... the_guest_scan       # a co-op guest's (and the host's) bodies, clean and bad link, 25 s of the village
```

`the_pose_scan` puts every character file of `Databases/Puppets` (animals, enemies, bosses, NPCs, turrets, vehicles, the player
body: 119 kinds) six at a time on `1_1_jungle` in a fan in front of the player, with their brains, at 60 and at 144 frames a
second, lets them come, run, turn and shoot, and then shoots them one at a time with the shotgun (hit reactions, knock-downs,
deaths, bodies). Every frame gives each bone's place and turn in the model's own frame (the palette as the renderer is given
it), and the draw's place in the world. `SS2_POSES_ONLY=<words>` narrows the kinds (a word of the path), `SS2_POSES_RATES=60,144`
the rates, `SS2_POSES_LEVEL` the level, `SS2_POSES_OUT=<file>` keeps the summary, `SS2_POSES_DUMP=<folder>` writes one csv a
kind and rate (a line a frame: time, what it does, the draw's place, how far all bones and how far the root moved, the clip's
time, the bone that moved most). `SS2_POSES_SEAMS=1` prints for each clip of each kind (`SEAM <kind> <clip> length, last key,
seam, still-start, still-end, biggest step`) how long it is, when its last key is, and how far its end is from its start. A line
is `POSE find <kind> <rate> t=<time> <Jerk|There|Hold|RootHold> step <m> turn <deg> [bones] now <what, clip> before <...>`.

A find is: `Jerk`, a bone's step (at least 5 cm or 20 degrees) over four times the median of the steps four frames each side
of it; `There`, a bone that is somewhere else for one frame; `Hold`, three frames in which no bone moves, between frames that
move, followed by a step over two and a half times the usual; `RootHold`, the draw's place standing for two frames between frames
that move (a walk that runs at the rate of the ticks). A find is a place to look at the csv, not a verdict: the original cuts too
where its data does (a hit reaction, a death, the kick of a shot).

What it found, and what the fixes did (numbers of the 119 kinds, finds of `Jerk` and `There`, at 60 and at 144 frames a second):

- **Every loop held its last pose and then jumped** (4,467 of the 4,725 clips of the character files are one frame, 1/30 s, longer
  than their last key; the original goes from the last key to the first like between any two keys). Every walk, run and idle of
  every character stood for a frame or two at the end of each stride and then stepped a stride's frame in one frame (up to 66
  degrees on a bone: the Cerberus, the Kleer and Fido walking; the Rhino's legs). Found 524 / 412 finds, now 514 / 83 (RFC 0013
  amendment 69, `SkeletalAnimation::local_pose`).
- **A body that stood and turned a little, or ran against a crowd, showed two clips in turns, frame by frame, at 144 frames a
  second** (the simulation chooses the clip by the step it just made, and a step is as short as a frame): a clip is drawn for at
  least 50 ms, one step of the original (`puppet_glide::Dwell`, in the drawing only: a first version in the simulation moved
  three bodies of the 211 recorded by 1 to 3 mm, hulls follow the clips, and was dropped).
- **A co-op host's bodies moved in ticks of 60 a second whatever its frame rate**: at 144 frames a second every enemy stood for
  two frames and moved for the third (1,433 finds and 653 held frames in 25 s of the village; none for a guest, whose bodies are
  placed between snapshots; nor for a single player, whose world steps with the frame): `puppet_glide::Glide` draws a body
  gliding from one tick's pose to the next (a stand-in: one tick behind, picture only), 0 and 0.

The weapon scan found no pop but the first frame of a fire clip (a gun's kick, which the original also does without a blend).
What is not measured: bones of a guest's bodies (its place only), doors, lifts, rides, thrown things and projectiles of a host at
144 frames (they are stepped by tick as the bodies were), the same pieces on a guest that are flung far (a body thrown at 100 m/s
is shown at the rate of its snapshots, 7 a second).

## Nobody jerks at 60 frames a second (T09-882)

`the_pose_scan` (above) knew only the steps round a frame; at 60 frames a second a quick stroke of the animation file (a leg that
swings 70 degrees between two keys of 1/30 s, a tail that speeds up for a key) was a find, and at 144 it was not, because there
the steps round it were as quick. Now every sample also carries what the *clip itself* does to each bone over that very step
(`Sample::own`: the clips of the state of the frame, their clocks and mixes, put one frame back and compared with now, with none
of the bends and tilts laid over): a step of which the clip makes half or more is a `Swing`, the animation's own, counted apart
and not as a jerk. A step the clip does not make is ours or the original's (a clip that starts over, a mix that is lost).

```text
SS2_POSES=1 SS2_POSES_RATES=60 SS2_POSES_JITTER=1 ...   # frames of 15, 17 and 18 ms in turns (no display is exact)
SS2_POSES_KEYS=Run:R_UpperLeg ...                        # the keys of one bone in one clip of every kind of the batch
SS2_POSES_TRACE=Tail05,Tail06 SS2_POSES_DUMP=<folder>    # the place of those bones in every frame, and the clip's own step
SS2_POSES_HOST=1 SS2_POSES_LEVEL=<levels> ... the_host_scan   # a co-op host's view, mover parts and doors at 60 and 144
```

The csv has two more columns: how far the clips themselves move all bones over the step, and (with `TRACE`) the bone's own.
A `RootHold` now counts only when the body catches up with a step half as long again as the ones before it (a body that stops
and starts slowly has stopped).

What the 60 frames showed (122 kinds, as above; finds of `Jerk`/`There`, `Swing`):

- **The file's own: 304 `Swing`s.** The Rhino's legs (`R_UpperLeg`: 67 and 64 degrees between two keys of 1/30 s in `Run`, the shorter
  arc, the sign of the keys the same, nothing left out: 2,000 degrees a second, 70 degrees in one frame at 60 and 23 at 144), the
  Dragon's tail (`Fly1`: the root of the tail turns 2 degrees over one key, which is 0.6 m at its tip), the
  Tank General's crusher (a part that turns more than half a turn a frame, so that it looks to step) and the albinos' arms. They
  are the animation as the file has it; the scan stopped counting them.
- **Left, 211 `Jerk`s, 166 of them two turrets** (`shooter_mask` 91, `turret_plasma` 75): the eyes step 6 cm at each shot (every
  0.433 s) in the frame the `Fire` action starts over; the clip's own end and start are the same (seam 0.001 m), so it is not the
  file's seam. Not traced further.
- The rest are one to twelve a kind and start on the frame of an action or a death: an arm of the albinos and the Albino-with-Chick
  (`Walk`+`Fire` over a run), the T-Mech's leg when `Fire` goes over `Idle`, the bride, the first frame of a death (a hit and
  a death cut in the original as well), the Rhino's legs (12, not explained), and the spine of the Centaur and Hellchick (140
  degrees for one frame: the look's bend is the clamp of an angle wrapped to a half turn, which flips from one limit to the other
  when the target passes straight behind the body; the original's formula was not read for this, so it is left).
- **Frames of 15, 17 and 18 ms** (`SS2_POSES_JITTER`): 270 `Jerk`s against 211 and 67 `RootHold`s against 35. The Transformer standing
  flips its `Idle` and `Walk` clips every four frames when its speed hovers at the limit (the 50 ms keeping of a clip, `Dwell`, is
  the original's step and does not stop a flip every 70 ms), and the bodies that stand and start are the other part. Not changed.

On a co-op host at 144 frames (`the_host_scan`; the host steps the world in ticks of 60 a second and draws the state of the last
one; the player's own body is drawn on by `set_view_ahead`):

- **The parts a mover carries** (a lift, a platform) moved with every second or third frame: 1,141 jerks and 12 held frames in the
  jungle with every mover played, against 6 at 60. `puppet_glide::Ahead` draws each on from the last tick by the part of a tick
  the frame is past it (the way of the last tick gone on with): 6 and 12, the same as at 60 (the end of the scripted loop).
- **A walker a platform carries** was drawn on by his own steps only, so that his view stood where the tick left it while the
  platform went on; and **the view in a ride** (`drive`) was not drawn on at all. Both are drawn on now by the way the ground, or
  the ride, went in the last step (`PlaySession::ridden`, 0 in a game stepped with the frame). The view of the walker on a walk is
  smooth: 2 jerks at 60 and at 144 on the plain ground of the village. In the village run 40 steps of 0.15 to 0.28 m of the view at
  144 frames remain with the camera exactly on the feet (a fast slide, not a ride or a platform: not traced).
- **Doors** are drawn on by `DoorRuntime::openness_after`; no door was moving in the levels run, so they are not measured.
- **Not extended:** projectiles, thrown things (the pieces of a burst are stepped with the frame by the app's own debris, by its code; not measured) and the third person's
  body. A projectile of a host is where its tick put it; the scan found none in the runs (the host's player had no projectile
  weapon in them), so none is drawn on.

## The save audit

`crates/ss2-app/src/save_audit_tests.rs` (T09-875) asks of every level whether a save is the same game at any moment. A seeded stream of keys plays
the level with no window and looks, at every frame, for something a save might have left a part of out: a fight, a spawner at work, a
camera scene, a door or a mover moving, a prop in the hands, a ride, the air, the water, enemies on fire, a power-up, a weapon being
switched or half way through its cycle, a combo pair, shots under way, a corpse, a boss (hurt to under half when it is first seen), a script's
timer, a line being said. At each one (and at the start, and at the end, which is also a death and a "Restart Level") it makes a
quick save, loads it into **a fresh app** (the way "Continue" loads it) and into **an app that is playing** (the way F9 does), and plays
the three games on with the same keys for 5 s. After the load and after 1, 2.5 and 5 s it compares the whole state, then member by member (the path of
the first member that parts), the weapons and the numbers a player would notice, and what the app keeps beside the simulation: the
HUD's conversation line, the objectives, the camera, the crosshair, the scope, the looping sounds, what the player carries to the next
level. It prints how large each save was and how long it took on the frame, on the thread and to load. `SS2_AUDIT_BREAK=1` makes one
of the loaded games one point healthier, to show that the compare sees a difference.
It fails only on a panic or a save that cannot be loaded: read the `AUDIT` lines. Needs the game data and does nothing without `SS2_AUDIT_LEVEL`.

```sh
SS2_AUDIT_LEVEL=1_2_ApproachingVillage SS2_AUDIT_SECONDS=90 \
  cargo test --release -p ss2-app --lib the_save_audit -- --nocapture --test-threads=1
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_AUDIT_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_AUDIT_SECONDS` | seconds a level is played looking for moments | 60 |
| `SS2_AUDIT_MOMENTS` | the most moments per level | 6 |
| `SS2_AUDIT_CHAPTERS` | `1`: also start each later chapter and take its start and 20 s | off |
| `SS2_AUDIT_PICTURES` | an existing folder: also draw what the three games show (no HUD) after the load and 5 s later, and keep the pictures that differ there; needs a graphics card | none |
| `SS2_AUDIT_PART` | `i/n`: every n-th level from number `i` on | all of them |
| `SS2_AUDIT_LINES` | how many differing members are told for a moment | 14 |
| `SS2_AUDIT_SEED`, `SS2_AUDIT_INFO`, `SS2_AUDIT_BREAK` | another stream of keys; also print the numbers that only say how it goes (particles alive, the clock of animated models); the proof above | |

A difference in the first frame after a load that is only the app's own line ("Game loaded") or the crosshair that the first frame makes is not told. What is
printed is game content: keep it out of the repository.

## The texts of an install (`ss2-vfs` `tests/languages.rs`, T10-169)

A tool, not a test: it reads every text file of the install (`.dsc .crt .srt .nfo .ini .txt .tbl .mod .lst .preload`) and prints, per folder
and kind, how the files are stored (UTF-8 with or without a mark, UTF-16, 8 bit) and which letters beyond ASCII they use. It needs a few
seconds and no window.

```
SS2_LANG_SCAN=1 SS2_DATA_DIR="C:/path/Serious Sam 2" cargo test -p ss2-vfs --test languages -- --nocapture
```

`SS2_LANG_SHOW=<part of a path>` also prints those files as the game reads them. Without `SS2_LANG_SCAN` it passes and does nothing.

## The same game at every frame rate

`crates/ss2-app/src/pace_tests.rs` (T03-107) plays one scripted stretch of `1_1_jungle` through the app with no window,
once for each frame rate, with the real time of each frame (`App::frame` with a `FrameInfo` of that delta): a turn with
the mouse (the same hand movement, so the same counts a second at any rate), a walk, a long jump and a jump tapped for
8 ms, strafing, a walk round a bend, each of the 16 weapons for two seconds at a dummy (the sniper rifle zoomed), eight
taps of 8 ms on weapon 3 and ten seconds beside the nearest enemy that has a brain (`1_1_jungle` has none near its start: that part stays empty). Beside each other it prints where the player was at
each mark and how far he had turned, the heights of the jumps, what each weapon spent and did, the zoom, the health after
the fight, and how evenly the **drawn** camera moved from frame to frame (the spread of its speed, and the worst frame, as
a share of the mean). The paces are 15, 20, 30, 60, 75, 144, 240, 500 and 1000 frames a second, `u` (frames of 5 ms and
30 ms in turn) and `h` (60 a second, with a frame of 200 ms every 3 s and one of 2 s every 15 s). It judges nothing: read
the columns against the 60 one. One pace takes 40 s (60 frames a second) to 11 minutes (1000) in a debug build.

```sh
SS2_DATA_DIR="<the game folder>" SS2_PACE=15,60,144,u,h SS2_PACE_OUT=/some/file.txt \
  cargo test -p ss2-app --lib the_same_stretch_at_every_frame_rate -- --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_PACE` | the paces, comma separated (`1` is all of them) | none: the test does nothing |
| `SS2_PACE_OUT` | a file for the table | the table goes to the test's output only |
| `SS2_PACE_ONLY` | only these parts: weapon numbers, `taps`, `fight`, `bend` (the walk to the bend), comma separated (`3,4`) | all |
| `SS2_PACE_TRACE` | print every frame from the first weapon's: the fire key, the ammunition, the play time | off |
| `SS2_PACE_PATH` | print the feet and the turn every 25 ms from 10 s to 12 s (the bend) | off |

What a column that differs from the 60 one means is in the roadmap line of T03-107: the cause, what was fixed and what
the original does by frame on purpose. The game's own time is the script's (a frame is simulated for its real length, up
to the 0.1 s step cap, T03-101), so at `h` the game's clock runs behind the script's: the "play time" rows show it.

## A player who does what nobody plans for (`reckless_tests`, T12-028)

`crates/ss2-app/src/reckless_tests.rs` plays a level the way people do in the first hour: seeded, with no window, through the keys, the mouse, the
pad, the fingers and the window events a person has, in the real app loop. It runs and turns wildly, jumps off every edge, holds fire and
changes weapon in the middle of a shot, a reload or a throw, throws a grenade and sets off a serious bomb at its own feet, presses use on
everything and gets on rides, quick saves and quick loads at any moment (dead, falling, in a cutscene, in a ride, in the frame a level
changes), loads an older save or one of another level, opens the pause menu and dives into every row of the options with the keys, the mouse
and the pad, types into every text field (any character, 4,000 of them), opens the developer console and types real and unreal commands, loses
and regains the focus, minimises and resizes the window, leaves to the main menu and starts another level, also while a level loads, quits,
and lets time pass unevenly (a frame of 0 s, 0.25 s, 2 s or 30 s, and thirty frames of 1/240 s). Everything goes through input, except where
the tool puts the player somewhere (told below). With `SS2_RECKLESS_COOP` the host is this player in a hosted game and up to three guests of the guest tool play as recklessly
(they run, jump, shoot, change weapon, press every key, die, come and go, and the host changes the level while one of them is dead).

What is **not** a person's input: every weapon and the ammunition to its cap every ten seconds (a player finds them); now and then the player
is **put** next to a thing of the level (a ride, a door, a switch, an item, a spawner) or in the air 3 to 63 m over one, and next to a ride
looking at it; another level is started by the app's own function for it (`start_loading`), and a level left for the main menu by `leave_game`
(the clicks that do the same are made as well); an older quick save is written back to the quick save's place before F9 is pressed; one
quick save at a moment of the tool's choice is read by a second app of the level and the two are compared (`SAVE`). The first three are named in the lines
that `SS2_RECKLESS_LOG` prints. Sound is on (the audio engine on its headless device); the picture is not drawn (no renderer: a card that stops
the app the frame it is given one is what an offscreen renderer of 64 by 64 gave here, which nobody has looked into).

```sh
SS2_RECKLESS_LEVEL=1_2_approachingvillage SS2_RECKLESS_SECONDS=90 SS2_RECKLESS_SEEDS=1-5 \
  cargo test --release -p ss2-app --lib the_reckless_player -- --nocapture --test-threads=1
```

Build with `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true` to have the overflow and debug checks of a
debug build at the speed of a release one (about 4 s of game time in 1 s). Needs the game data and does nothing without `SS2_RECKLESS_LEVEL`.

| Variable | Meaning | Default |
|---|---|---|
| `SS2_RECKLESS_LEVEL` | level ids, comma separated, or `all` (the campaign) | none: the test does nothing |
| `SS2_RECKLESS_SECONDS` | game time of each run | 60 |
| `SS2_RECKLESS_SEEDS` | `3`, `1,4,9` or `1-5` | 1 |
| `SS2_RECKLESS_PART` | `i/n`: every n-th level from number `i` on | all of them |
| `SS2_RECKLESS_UNTIL` | stop a run after this frame (to look at the state a find was made in) | none |
| `SS2_RECKLESS_LOG` | tell every macro (put somewhere, another level, a save, a console line, a window event, a long frame) with its frame | off |
| `SS2_RECKLESS_COOP` | the hosted game with reckless guests | off |
| `SS2_RECKLESS_SAVES` | the most quick saves read by a second app in a run | 2 |
| `SS2_RECKLESS_SILENT` | no audio engine | sound on |

**Repeating a find:** a run is the level, the seed and the frame. The stream of what he does is made from the level and the seed alone, one draw for
what a frame needs wherever the game is (the frames of a loading screen draw a fixed number), so two runs of the same build do the same; the line of a
find says `seed` and `frame`, and `SS2_RECKLESS_UNTIL=<frame>` stops the run after it. A level that loads on another thread may be ready a frame
earlier or later, which can move a run; a panic of that thread is told by the wait that follows it.

| Line | Meaning |
|---|---|
| `PANIC` | a panic (also an overflow or an index error), with its place and what the game was doing |
| `HANG` | no frame for five minutes: the process is ended (a loop cannot be caught) |
| `NUMBER` | a position, a speed, a health or an armour that is not finite (the checks of the campaign sweep) |
| `CAMERA` | no camera to look from: a position or an orientation that is not finite |
| `UNDER` | alive 30 m under the level for ten seconds |
| `STUCK` | dead for a minute of fire presses, a cutscene for a minute, a menu for two minutes of pressing everything, or, after the run, no way back to the game (Escape, Enter, fire, use in turn), or no way to move in any of four directions |
| `SEAT` | in a seat for four minutes of use presses, or after the run, no way out of one |
| `LOAD` | a level that never finished loading (and the last panic, if the loader's thread had one) |
| `SLOW` | one frame that took five seconds |
| `SAVE` | a quick save that does not load, or loads into another game (what differs is told; the app's own "Game loaded" line and a co-op seat's name are not) |
| `ODD` | what looks odd and may hurt nobody: things outside the level's box, lists that only grew, a puppet that fell far, a player put into rock |

What the lines say is game content: keep it out of the repository.

## A whole evening of play (`evening_tests`, T03-108)

A tool, not a test: it plays in minutes what a run of the program does in hours, without a window, and prints what grows. It does
nothing unless `SS2_EVENING` is set, needs the game data and a graphics card, and runs through `cargo test --release -p ss2-app
--lib evening -- --ignored --nocapture` (the executable of the build may be started by itself with `evening --ignored --nocapture
--test-threads=1`). It prints the memory of the process (working set, private bytes, threads, handles), what the graphics card holds
(the allocator's own report: allocations, bytes used, bytes reserved) and, in `hour`, the length of about 130 lists of the session
(`PlaySession::sizes`: entities, corpses, projectiles, particles, debris, sounds, script threads, events queued, the lists of the
co-op host and so on), and which of them grew.

| `SS2_EVENING` | What it does |
|---|---|
| `hour` | One level for `SS2_EVENING_MINUTES` (60) minutes of game time in steps of `SS2_EVENING_STEP_MS` (100) ms: a wave of enemies every 20 s that the player shoots at while walking about at random, deaths (by a blow of the world every 150 s) and respawns, the level started again when the lives are out, a quick save every 240 s. Every `SS2_EVENING_EVERY` (5) minutes: memory, GPU, frame time, size of a save, the lists. At the end the lists that grew and the GPU labels that gained allocations. `SS2_EVENING_LEVEL` names the level. 60 minutes take about 20 minutes. |
| `levels` | Every level of the install (or the `SS2_EVENING_LEVELS` named, comma separated) one after another through the loading screen, `SS2_EVENING_ROUNDS` (2) rounds, `SS2_EVENING_SECONDS` (20) seconds of play in each, memory and GPU after each. What is higher in round 2 than in round 1 is a leak; what rises and then stays is the heap getting used to the work. |
| `again` | One level `SS2_EVENING_TIMES` (20) times over by each way of starting it again: Restart Level, a quick load, and the main menu and back. |

`SS2_EVENING_ALL=1` also prints the lists that went up and down. Memory is asked of PowerShell, so the tool is for Windows.

## What a level takes on the graphics card (`vram_tests`, T04-157)

A tool, not a test: it enters levels one after another without a window and prints what the graphics card holds, by what holds it. It
does nothing unless `SS2_VRAM` is set, needs the game data and a card, and runs through `cargo test --release -p ss2-app --lib vram --
--ignored --nocapture --test-threads=1`. The graphics card is shared with `gpu` (T04-156): while the folder `gpu.busy` (in the scratch
folder, or `SS2_GPU_BUSY_DIR`) exists the tool draws nothing, for at most 20 minutes.

| `SS2_VRAM` | What it does |
|---|---|
| `levels` | For each tier of `SS2_VRAM_TIERS` (`low,medium,high,ultra`) and window size of `SS2_VRAM_SIZES` (`1920x1080,3840x2160`), with the anti-aliasing the tier gets, every level (or the `SS2_VRAM_LEVELS` named) through the loading screen, `SS2_VRAM_SECONDS` (4) seconds of play with every weapon and no damage. One line a level (CSV): the load time, the most the card held while the level loaded and when it had settled (the allocator's report, in MiB), the memory the card's driver reports for the process, and what the allocator holds split into textures, meshes, render targets, the interface's pictures and the rest. `SS2_VRAM_LABELS=1` adds the largest labels of each level; at the end it says what the menu holds after the last level against before the first. |
| `memory` | The main memory of the process (T03-110, `docs/PERF_BUDGETS.md` 5.13): the first of `SS2_VRAM_SIZES`, each tier, every level (or the `SS2_VRAM_LEVELS` named) in turn. One line a level (CSV): the working set and private bytes (MiB) before it, the most while it loaded (and while it was read and while it was sent to the card), settled, the most in play, the most in a fight (`SS2_VRAM_FIGHT=1`: up to six kinds of enemy of the level, eight of each, eight seconds of fire), the time to load, the card's share, the sounds' decoded bytes and the bytes of pictures the renderer keeps; `SS2_VRAM_CHANGES=n` adds n level changes over the first ten levels; `SS2_VRAM_TRIM=1` empties the working set after the play and plays two more seconds (the `active_*` columns: what the level touches). `SS2_KEEP_IMAGE_PIXELS=1` makes the renderer keep the interface pictures' pixels as before T03-110. PowerShell reads the process; on another system the mode is skipped. |
| `parts` | What the CPU side of a level weighs by itself (T03-110): no window, no card, no sound, only the loader: the working set and private bytes before it, while it is held and after it is dropped, and its textures, meshes, collision and world file by kind. |
| `stills` | A picture of each level at each tier (`SS2_VRAM_STILLS` is the folder, `SS2_VRAM_TAG` the first part of the names) with the player standing still for two seconds, to put two builds side by side. `SS2_KEEP_TOP_LEVELS=1` makes the build draw as it did before T04-157 (every level of a texture on the card, the sampler skipping the top ones, and a depth target of its own for the weapon): the pictures of a build with and without it must be the same. |

`SS2_VIDEO_MEMORY_MIB=1024` makes the renderer believe the card has 1 GiB (the tier a new player starts on, the room for the level's
textures and the multisampling follow it), and `SS2_GPU_REFUSE_OVER_MIB=64` refuses every object over 64 MiB as out of memory, without
filling anything: how a small card is seen from a big one. The process's memory is asked of PowerShell, so the tool is for Windows.

## The boss fights

`every_boss_fight` (`crates/ss2-app/src/boss_fights_tests.rs`, data-gated, `#[ignore]`, does nothing unless `SS2_BOSSES` is
set) plays the end boss of every world (`1_8`, `2_6`, `3_5`, `4_4`, `5_7`, `6_5`, `7_7`) without a window, with a bot that
shoots as a player can, and prints as the fight goes what a person would see: the bar (the script's title and the
character's own name), the music, the boss's state, its attacks, what hurts the player, the helpers, the items the arena
gives, the ammunition spent, and how the fight ends (the boss dies once, the level goes on, score and statistics).

```sh
SS2_DATA_DIR=... SS2_BOSSES=kwongo SS2_BOSSES_STAGE=fight cargo test --release -p ss2-app --lib every_boss_fight -- --ignored --nocapture
```

| Variable | Meaning | Default |
|---|---|---|
| `SS2_BOSSES` | parts of the names (`kwongo`, `zumzum`, `chan`, `kleer`, `dragon`, `transformer`, `pyramid`), comma separated, or `all` | none: the test does nothing |
| `SS2_BOSSES_STAGE` | `fight`, `death`, `wound`, `hit`, `leave`, `save`, `join`, `list` (see the file's header) | `fight` |
| `SS2_BOSSES_MAX` | game seconds a fight may last | 1500 |
| `SS2_BOSSES_LOADOUT` | `minigun` (refilled at each place), `arena` (what the arena gives, nothing refilled) or `full` | `minigun` |
| `SS2_BOSSES_PLAYERS`, `SS2_BOSSES_DIFFICULTY` | players the fight starts with; `Tourist` to `Serious` | 1, the profile's |

The stages after `fight` run the fight once to count its changes (a state, the boss turning vulnerable or not, a
phase event), then once more for each change with the action done at that change. The bot is a stand-in where a person
would dodge: it is put at a place with a clear line to the boss (a teleport), its health is kept at the most, the
Kleerofski bot shoots the diamond hands shut, the Dragon bot sits in the crossbow turret, the Transformer bot flies the
helicopter and the Pyramid bot flies the fighter, with the ride mended below half (counted). A fight takes a few
seconds to some minutes of wall time (the Transformer longest).

### The pilot of the Transformer's helicopter (T09-877)

Stage `pilot` (with `SS2_BOSSES=transformer`) plays `6_5_bossarena` as a person who flies: `crates/ss2-app/src/boss_pilot_tests.rs`
presses the keys the profile binds (forward, back, sideways, up, down, fire, the machine gun) and moves the mouse, and nothing
else: no teleport after the one next to the helicopter (see below), no health or ammunition given, the ride not mended. It
keeps moving at the craft's real speed and acceleration, turns to aim, leads the boss, waits with the rockets until he can
be hurt, flies to the nearest rocket pickup when it is empty, dodges what it sees coming (a shot in the air; the boss when he comes
at the craft fast), and gets over what holds it. A death brings it back as it is (next to a new helicopter, 6 rockets, the boss
at his start health); it climbs in by the real use key.

| Variable | Meaning | Default |
|---|---|---|
| `SS2_BOSSES_PILOT` | style: `strafe` (always on the move), `cover` (hides behind what the level has and looks out), `clumsy` (reacts 0.4 s late, aims up to 3 degrees off) | none: the old bot |
| `SS2_BOSSES_TRIES` | tries (each a new seed, the level started again) | 1 |
| `SS2_BOSSES_SEED` | where the seeds start | 1 |
| `SS2_BOSSES_HOARD` | fly to rocket pickups until this many are on board before shooting | 0 (when empty) |
| `SS2_BOSSES_MG` | also use the machine gun (the secondary fire) | off |
| `SS2_BOSSES_NODODGE` | do not dodge the boss himself | off |
| `SS2_BOSSES_TRACK` | a `BOSSPOS` line every game second: the boss's place, how far he went in that second, his state and attack, his distance to the player | off |
| `SS2_BOSSES_ONFOOT` | (the Transformer, without `SS2_BOSSES_PILOT`) the ordinary bot on the ground instead of the helicopter bot; with `SS2_BOSSES_LOADOUT=arena` it has what the player brings | off |
| `SS2_BOSSES_VALVE` | (with `SS2_BOSSES_ONFOOT`) put the player on the item the script lays out 480 s after its timer starts, so it is picked up (a stand-in for the walk to it) | off |

Per try the log tells: each rocket (aim off, craft speed, distance), each pickup, each hit the craft took and by what, each death with
the last three seconds before it (`PILOT trail`: where craft and boss were, how fast, the keys), a line per life (how long, rockets
fired and hit, pickups) and a line per try (`PILOT style`). **Stand-ins:** the pilot walks to the helicopter in a straight
line, and where that does not get there in a second it is put 6 m beside it once (`PILOT (stand-in) put beside the helicopter`; the way
is 800 m of level it does not know); it sees where things are (a person's eyes do not give the boss's speed as exactly); a pilot's mistakes
are the three styles, no more.

