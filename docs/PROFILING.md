# Profiling

The client can stream frame timings to a profiler while it runs. This is optional, off by default, and costs
nothing in a normal build.

The profiler is [puffin](https://github.com/EmbarkStudios/puffin) (MIT or Apache-2.0, pure Rust, no C++ build and no
version-matched GUI as Tracy has). It is a build-time feature (`profile`) of `ss2-app`, switched on at run time with
an environment variable.

## Quick start

1. Install the viewer once: `cargo install --locked puffin_viewer`.
2. Start the app with profiling built in and turned on:

   ```
   scripts/profile.sh                 # Linux, macOS, Git Bash
   scripts/profile.ps1                # Windows PowerShell
   ```

   Both run `cargo run -p ss2-app --features profile` with `SS2_PROFILE=1`. Extra arguments go to the app
   (`scripts/profile.sh --smoke-frames 3000`). If `puffin_viewer` is on the `PATH` the script also starts it.
3. In the viewer, connect to `127.0.0.1:8585` (the default of `puffin_viewer`). Each frame of the app appears as a
   bar with its scopes underneath. Use the viewer's **Save** button to keep a capture as a `.puffin` file and open
   it later with `puffin_viewer --file capture.puffin`.

## What is measured

| Scope | Where | What it covers |
|---|---|---|
| frame | `profiling::frame()` at the start of `App::frame` | the boundary between two frames (puffin groups scopes by it) |
| `logic` | `crates/ss2-app/src/app.rs` | `App::advance`: the game's tick and what reads its results straight after it |
| `redraw` | same | the whole redraw handler |
| `pose` | same, inside `redraw` | `puppet_render::pose` |
| `particles` | same, inside `redraw` | stepping the particles, building their vertices and sending them to the GPU |
| `render` | same, inside `redraw` | `Renderer::render` (waiting for the window's next picture, encode, submit, present) |

To time more code, add `profiling::profile_scope!("name");` (a string literal) at the top of a block in `ss2-app`.
The scope ends with the block. Without the `profile` feature the macro expands to nothing.

The `tracing` spans of the engine (for example the `job` span of the worker pool, `ss2_core::jobs`) are **not**
forwarded to puffin: they are written to the log (at `trace` level) and a puffin scope has to be added by hand. A
bridge from `tracing` to the profiler is not part of this task.

## Stage times in the log, without a viewer

`SS2_FRAME_STATS=1` needs no build feature. Every five seconds of play the log gets one line with the mean, the 99th
percentile and the worst of each stage, in milliseconds:

```
$env:SS2_FRAME_STATS = "1"          # PowerShell
cargo run --release -p ss2-app
```

```
frame stats: 488 frames in 5.0 s of frame time; ms mean/p99/worst: logic 0.93/1.64/2.38, particles 0.03/0.05/0.12, ...
```

Behind it the line names the steps of a frame by their mean, the dearest first (`steps, ms mean: simulation 0.75, aim and HUD state 0.08, ...`,
T09-883). It works on a dedicated server too, where five seconds of frame time can take minutes to come together.

The line goes to the terminal and to `ss2-app.log` (on Windows `%LOCALAPPDATA%\SS2RS\logs`). Only frames of a running
level are counted: not the menus, the pause screen, loading or the frame that enters a level.

| Stage | What it covers |
|---|---|
| `logic` | the `logic` scope |
| `particles` | the `particles` scope (muzzle flashes and smoke are in `upload`) |
| `pose` | the `pose` scope: puppets only, not the other animated things |
| `upload` | the rest of `redraw`: rebuilds, the other poses, the HUD, the uploads |
| `render` | the `render` scope without the wait: encode, submit, present |
| `wait` | waiting for the window's next picture (`Renderer::picture_wait`, T03-046): the display or the GPU is behind |
| `frame` | the whole of the app's frame |

The times are the main thread's. Turn vsync off (Options, or `--set vsync=off`), or waiting for the display counts.

## Reads from the archives in a frame of play (T03-098)

Whatever a level holds is read behind its loading screen; a file the main thread still has to open or read in a frame of
play is a gap in that, and it is written down without any switch:

- a read that took 2 ms or more is logged at once, `read on the frame in play file=... ms=...` (at most 40 lines a run);
- a `slow frame:` line (above) ends with `N reads from the archives in this frame, X ms in all, the longest Y ms (file)`
  when its frame made any.

Only the main thread counts (`crates/ss2-app/src/frame_reads.rs`); the sound bank, the music streams, the save writer and
the threads that read a movie or a character read on their own and are not what it looks for. A name in such a line is
a file to add to what the level reads at its start (`level_preload.rs`, `app_entry.rs`). What is left that is known, and
its sizes, is in the roadmap line T03-098; `cargo test -p ss2-app --lib first_use_costs -- --ignored --nocapture` times those
first uses on a real install, and `preload_measure` (T06-009) lists the files a scripted fight still opens, the longest frames with what each read, and
with `SS2_MEASURE_WHO=1` the functions that asked. A test that plays has to give its frames time (`App::frame` with a
delta): `run_script` with one frame at a time plays a game that stands still, which is how the gaps T03-099 closed were
missed.

## Measured 2026-12-14 (T03-042)

A release build on the owner's PC (12 logical processors), 1920x1080 borderless, MSAA 2x, high shadows, vsync off.
The player stands at the level's start and does not move or shoot. Each row is three five-second windows after a
first one that was left out as warm-up: the mean over the three, then the highest 99th percentile and the worst.

| Stage (ms) | `1_1_jungle` mean | p99 | worst | `6_5_bossarena` mean | p99 | worst |
|---|---|---|---|---|---|---|
| logic | 0.92 | 1.64 | 2.38 | 2.21 | 3.41 | 54.64 |
| particles | 0.03 | 0.05 | 0.12 | 0.03 | 0.09 | 0.19 |
| pose | 0.12 | 0.24 | 1.72 | 0.05 | 0.14 | 0.23 |
| upload | 5.23 | 6.83 | 18.42 | 6.56 | 8.17 | 23.89 |
| render | 4.01 | 5.44 | 6.93 | 3.36 | 4.64 | 5.97 |
| frame | 10.32 | 12.54 | 26.35 | 12.21 | 14.14 | 78.53 |
| frames per second | 97 | | | 82 | | |

The gates of the multithreading design
([`2026-12-14-multithreading-design.md`](superpowers/specs/2026-12-14-multithreading-design.md)):

| Gate | `1_1_jungle` | `6_5_bossarena` | Verdict on these captures |
|---|---|---|---|
| puppet posing at least 0.5 ms | 0.12 ms | 0.05 ms | **fails** (T03-043) |
| particles at least 0.5 ms | 0.03 ms | 0.03 ms | **fails** (T03-044) |
| render at least 20% of the frame | 39% | 27% | **passes** (T03-045) |

What these captures do not show:

- **No fights.** Up to eleven puppets in the jungle and one in the arena, and next to no particles. A play log of a
  fight can overturn the two failed gates.
- **How much of `render` is waiting for the GPU.** The stage holds the wait for the window's next picture, and no
  capture at a smaller size was taken to separate it from the CPU's work. Since T03-046 the wait is a stage of its own.
- **What `upload` is made of.** It is the largest stage, half of the frame, and no task of the plan is aimed at it.
  Since T07-092 a slow frame's log line names the longest step of it.
- **What a render thread would gain.** In the design the uploads need the renderer, so only `logic` can run beside
  `render`: by these means a frame would be at most 0.9 ms (jungle, 9%) and 2.2 ms (arena, 18%) shorter. That is
  arithmetic on the table, not a measurement.

## Measured 2026-12-23

A release build on a laptop with integrated graphics (Intel Arc, Vulkan), on mains power, a
window of the default size, 4x MSAA, vsync off, everything else at its default (the app had lowered its render scale to
0.80 to 0.85 by itself). The player stands at the level's start and does not move or shoot. The mean over the
five-second windows after the first, then the highest 99th percentile of them.

| Stage (ms) | `1_1_jungle` mean | p99 | `6_5_bossarena` mean | p99 | `7_7_mental` mean | p99 |
|---|---|---|---|---|---|---|
| logic | 1.19 | 2.36 | 0.92 | 2.36 | 3.96 | 7.20 |
| upload | 1.72 | 3.24 | 2.11 | 4.81 | 1.01 | 1.78 |
| render | 8.34 | 23.13 | 2.70 | 8.05 | 3.75 | 8.53 |
| frame | 11.88 | 26.52 | 5.99 | 12.87 | 8.99 | 14.08 |
| frames per second | 84 | | 168 | | 111 | |

Another machine, size and quality than the table above, so the two do not compare. One run each. Not measured: a
fight, full screen, and the original on the same machine (T12-021).

## Measured 2026-12-24: load, step and think costs (T09-327)

`crates/ss2-game/tests/horde_cost.rs`, a release build with the install's data, no window:

```
cargo test --release -p ss2-game --test horde_cost -- --ignored --nocapture --test-threads 1
```

A laptop (22 logical processors, 32 GB, on Windows) that was busy with other builds. Read the milliseconds as
rough: runs of one build differ by up to about 40 %.

### Before and after two days of work

The same harness at commit `0e37a14f` and at the merge of about 1,000 commits later (`d02c7990`), six runs of each
in turns, the median of the runs.

| Scene | Measure | `0e37a14f` | `d02c7990` |
|---|---|---|---|
| `1_1` load, all stages | ms | 2931 | 2371 |
| `1_1` load, scene / collision / spawn / resolve | ms | 1010 / 287 / 757 / 932 | 812 / 107 / 573 / 921 |
| `7_7` load, all stages | ms | 3462 | 2665 |
| `7_7` load, scene / collision / spawn / resolve | ms | 1154 / 152 / 972 / 1173 | 846 / 60 / 543 / 1209 |
| `1_1` start, one tick | median ms | 0.49 | 0.36 |
| `7_7` start, one tick | median ms | 0.86 | 0.83 |
| 30 more enemies at the start of `1_1`, one tick | median ms | 1.48 | 1.28 |
| 200 more enemies, one tick | median ms | 9.34 | 7.45 |
| 200 more props, their first 3 s, one tick | median ms | 0.72 | 0.51 |
| 200 more props, the 7 s after, one tick | median ms | 0.82 | 0.61 |

No scene's median is slower by more than 10 %. The best runs agree except in two places where the new build's best
is 24 % higher: the resolve stage of the `7_7` load (810 ms against 1008; one run of the old build was that fast,
its other five took 1153 to 1561 ms, the new build's six 1008 to 1224) and the 99th percentile of the 30-enemy
fight (2.7 ms against 3.3; the runs of the two builds overlap, 2.7 to 8.3 and 3.3 to 8.2). The best whole loads and
median ticks are equal or lower. The fights of the two builds are not the same fight (behaviour changed between
them): 16 and 17 of the enemies had a foe with 30, 95 and 93 with 200. A tick here is
`PlaySession::update` with the player standing, not shooting and kept alive. The load is the game's stages up to
the first tick, without the models and textures the app uploads.

### What a think step costs

`GameplayWorld::think_ai` alone, 8 kinds of enemy of `1_1` within 35 m of the start, no scripts, the mean of 240
ticks (two runs).

| Horde | 50 | 150 | 300 | 600 |
|---|---|---|---|---|
| quiet, a player within 15 m of each (all stepped), ms | | 0.6 to 0.9 | | 10.1 to 12.4 |
| quiet, the player 10 km off (stepped every 32nd tick), ms | | 0.5 | | 4.2 to 5.5 |
| enemies, one player at the start, ms | 1.0 to 1.1 | 2.9 to 3.9 | 7.2 to 9.9 | 16.2 to 18.9 |
| of those, with a foe | 17 | 53 | 89 | 128 |

The quiet rows are friendly characters, which have no foe. "Near" has 11 or 12 players standing among them, and the
cost per character rises with the size of the horde, as they stand closer together.

A path search to the player (`NavGraph::find_waypoints`) took 0.002 to 0.008 ms on average in `1_1` and `7_7`, under
0.025 ms at the 99th percentile.

What follows for the AI budget (the constants stay):

- The cap of 150 thoughts (`think_rate::THOUGHT_CAP`) limits only quiet puppets that are held back, and coasting is
  not free: such a puppet still animates and keeps its floor. A step costs about 2 to 12 microseconds more than a
  coast here, so 150 thoughts are at most about 2 ms of a 16.7 ms tick.
- The bands and the cap do not touch puppets that are busy. 600 enemies around the player cost about a whole tick
  whatever these constants are.
- The path budget (8 requests a tick) is under 0.2 ms at the 99th percentile search.

Not measured: a phone, the draw and upload of these hordes, and a horde that the player shoots.

## What a co-op guest's game costs (T08-179)

`the_guest_meets_what_the_host_meets` (`docs/SCENARIOS.md`) times each frame of a guest: what arrives is read and applied, his own
moves are predicted, the others are placed. Its `GUEST OWN COST` lines sort the frames by how many characters he had. Measured
2026-12-31 on the owner's PC, a release build, one guest on a clean link, up to 103 s from each chapter's start, enemies living
20 s:

| Level | Characters | Mean, us | 99 of 100 frames under, us | Worst, us |
|---|---|---|---|---|
| `7_4_arenas_junglestadium` | 0 to 5 | 149 to 246 | 449 to 643 | 8753 |
| `7_4_arenas_junglestadium` | 6 to 15 | 169 to 229 | 630 to 681 | 4164 |
| `2_4_woodstock` | 0 to 5 | 52 to 299 | 205 to 1012 | 6055 |
| `2_4_woodstock` | 6 to 15 | 276 to 480 | 804 to 1313 | 9465 |

The host's whole frame took 0.3 to 1.7 ms on average in the same runs, so a guest pays about a third of it, and nothing was changed.
*Not measured:* a phone, more than 15 characters, a bad link, and what follows in the app's frame and is the same for everybody
(posing and drawing the characters, the sound).

## The busiest moment of every chapter (T03-104)

`busy_moment_tests::the_busiest_moments` in `ss2-app` measures, without a window, what the processor pays for the
heaviest fight each chapter's data allows. It is run by name, on an optimised build, and needs the game's data:

```powershell
$env:SS2_DATA_DIR = "C:\path\to\Serious Sam 2"
$env:SS2_BUSY_LEVEL = "2_3_branchester"      # or several with commas, or: all
$env:SS2_BUSY_OUT = "C:\some\folder"         # one table per chapter
cargo test --release -p ss2-app --lib the_busiest_moments -- --ignored --nocapture --test-threads=1
```

| Variable | Meaning |
|---|---|
| `SS2_BUSY_LEVEL` | level ids with commas between them, or `all` for the campaign; without it nothing runs |
| `SS2_BUSY_CHAPTER` | only this chapter, by its number from 0 |
| `SS2_BUSY_PART` | `1/4`: every fourth level from the second on (they count from 0), to split a run |
| `SS2_BUSY_ENEMIES` | how many enemies the started spawners may keep alive between them (60) |
| `SS2_BUSY_SECONDS` | how long the fight is measured (5) |
| `SS2_BUSY_QUALITY` | the graphics settings, as `SS2_SHOT_QUALITY` takes them; `medium,render_scale=0.75` is what most phones start with. Without it: those of a strong graphics card |
| `SS2_BUSY_OUT` | a folder for a table per chapter: a line per frame with what was there (enemies, corpses, pieces, particles, voices, files read) and the microseconds of every stage and named step |
| `SS2_BUSY_PICTURES` | with `SS2_BUSY_OUT`: the last picture of each chapter too |

Of a chapter's own spawners those that stand closest together are started at once and keep their groups alive; the
player stands in their midst, cannot be hurt, and fires the minigun and then the rocket launcher. The renderer draws
into a texture of 1280x720 and the sound goes to a device that plays nothing; the time of the graphics card is waited
for outside of the measured frame. Every frame lets a sixtieth of a second pass, so a build plays the same fight every
time, and each line begins with two digests: of where every living character is and of the sounds asked for. The run ends
with digests of the whole saved state and of the last picture. **Two builds that should do the same must agree in all
four**; that is how the changes below were checked. Start both the same way for that, one process for each level: a level
played after others in the same process does not go quite as it does when it is played first (why was not looked into).
The line `READ` names what a frame of play still reads from the archives (0.5 ms or more).

The times are only as quiet as the machine. Play the old and the new build one after the other, and compare the median, or
the smallest time each frame had over several runs; the worst frame of one run is mostly somebody else's.

### Measured 2026-12-25

A laptop (22 logical processors, 24 GB, Windows) on which up to seven other builds ran at the same time: the old and the new
build played each level in turns, and only the comparison counts. Milliseconds of processor time for a frame. Ten of the
dearest chapters were each played twice by both builds (old, new, new, old), and each frame has the smaller of its two
times; the last three rows are single runs of whole levels. `3_3` is not in them: something else took the machine while the
old build played it.

| Chapter | Enemies | Median, before | after | 99th percentile, before | after | Median |
|---|---|---|---|---|---|---|
| `7_7_mental`, 8 | 51 | 39.4 | 8.7 | 53.9 | 12.7 | -78 % |
| `7_7_mental`, 6 | 25 | 24.5 | 8.0 | 31.2 | 9.7 | -67 % |
| `7_7_mental`, 10 | 34 | 20.5 | 8.4 | 29.7 | 12.0 | -59 % |
| `7_7_mental`, 13 | 35 | 17.1 | 7.7 | 35.2 | 14.5 | -55 % |
| `7_7_mental`, 7 | 12 | 13.9 | 6.4 | 24.6 | 11.4 | -54 % |
| `7_7_mental`, 12 | 21 | 13.6 | 5.8 | 19.2 | 8.8 | -57 % |
| `7_7_mental`, 11 | 13 | 13.5 | 6.4 | 19.5 | 10.3 | -53 % |
| `3_2_chifang_city`, 6 | 33 | 11.2 | 7.7 | 19.6 | 11.7 | -31 % |
| `1_6_inside_temple`, 4 | 21 | 9.9 | 8.4 | 12.3 | 11.3 | -15 % |
| `3_3_chaolin_chambers`, 6 | 5 | 8.2 | 5.8 | 13.5 | 9.2 | -29 % |
| 22 other levels (148 chapters) | | 8.3 | 6.1 | 16.9 | 13.0 | -26 % |
| the last level (18 chapters) | | 16.8 | 8.2 | 29.2 | 14.8 | -51 % |
| these 23 levels together (166 chapters) | | 9.3 | 6.4 | 18.2 | 13.2 | -31 % |

| Step, mean of a frame | Before | After | |
|---|---|---|---|
| render | 4.34 | 3.35 | -23 % |
| simulation | 2.14 | 1.44 | -33 % |
| upload | 1.37 | 0.77 | -44 % |
| particles and shadows | 1.37 | 0.64 | -53 % |
| moving models sent | 0.56 | 0.25 | -56 % |
| scenery poses | 0.24 | 0.15 | -36 % |
| weapons and pickups | 0.13 | 0.09 | -26 % |
| weapon in view | 0.09 | 0.05 | -50 % |
| puppets and doors | 0.08 | 0.02 | -82 % |
| door poses | 0.07 | 0.00 | -95 % |

All 287 chapters of the 42 levels were played by the old and the new build, both on the `main` of that morning (62 of them
with the last change, the crowd, in too). Where every character is in each of 300 frames, the sounds asked for, the saved
state and the last picture are the same. One chapter (`7_3_arenas_desertstadium`, 5) ends the level after 25 frames, and
its saved state is not the same in every run of the old build either; the new build ended in one that the old one had too.

What was done for nothing, dearest first:

- **In the last level every enemy looked through 46,000 places for its neighbours, in every tick.**
  `hull::Crowd` keeps the characters in cells of 2 m, and each looks as far as the widest body of the level reaches. In
  `7_7_mental` that is the pyramid, whose hull has a radius of 252 m: 0.7 to 1 ms for each enemy, 68 % of the whole frame.
  Only cells with somebody in them are gone through now; the same bodies come out in the same order.
- **Every spawn and every death made all animated models of the level anew.** The level's own few hundred animated plants,
  flags and machines were copied, compared, lit and sent again because one enemy came or went: 3 to 14 ms in one frame. Only
  what comes behind them is made now (`Renderer::set_skinned_after`).
- **After a death of the player the pieces of everything that bursts or breaks were read again** in the frame in which they
  first flew: 10 to 23 ms each time. What was read stays now, only the pieces in flight go.
- **The level's static batches were copied and compared every frame** because items and weapons move behind them
  (`Renderer::set_world_after`).
- **Every draw had a small buffer of its own**, written one by one: 90 to 260 writes a frame are 8 to 28 now (one pool,
  written in runs).
- **The same mesh, material and light were bound again for each draw**: of 5600 calls 2100 are left in `2_3`, of 6200 4800 in
  `1_5`; neighbours that go on where the last draw ended are drawn as one.
- **The outlines of the enemies' shadows were a submission of their own**; they are the start of the frame's now.
- **Still things were posed or cast again**: a body at the end of its clip, a closed door, the ground under a blob shadow, a
  bone palette once for each part of a model.
- **A weapon's file was opened, unpacked and parsed at every shot** (twice for a rocket), and the list of everything that
  can be hit grew step by step, two or three times a tick.

What is still the dearest: `render`, about half of a frame. Of it the larger part is not ours but the checking of
the recorded passes in `wgpu` and the driver's own work, and it grows with the number of passes, meshes and materials in
view. After it come the simulation (the hulls of everything that moves are gathered and sorted twice a tick, in
`7_7_mental` a quarter of a frame; the enemies' thinking), the particles, and in the levels with many sounding things
the sounds' distances.

## What play does for the first time (T03-109)

A frame that opens a file or makes a texture, a mesh or a pipeline takes longer than the frames around it, and one that
does it for a whole weapon is a picture that stands still. All of that belongs behind the loading screen.
`first_use_tests::what_a_level_does_for_the_first_time` in `ss2-app` finds what does not: it loads a level as the app does
and then does everything in it once. Every weapon is taken out and fired (those the level has, then all others with
`give all`, one and a pair), the sniper zooms, a grenade is thrown, the bomb goes off; every kind of enemy of the level comes
(one, then two more), is hurt, dies and bursts; every kind of thing that lies about is taken, every ride ridden and fired
from, every kind of prop and scenery broken; every camera plays; the player dies, starts again, and does some of it once
more; every chapter begins and saves.

```powershell
$env:SS2_DATA_DIR = "C:\path\to\Serious Sam 2"
$env:SS2_BUSY_LEVEL = "1_1_jungle"           # full level ids with commas, or: all
$env:SS2_BUSY_OUT = "C:\some\folder"         # one table per level
cargo test --release -p ss2-app --lib what_a_level_does_for_the_first_time -- --ignored --nocapture --test-threads=1
```

It prints a line for each step that read or made something, with the files' names. `SS2_FIRST_PARTS` picks parts
(`weapons`, `enemies`, `items`, `rides`, `breaking`, `cameras`, `death`, `chapters`), `SS2_READ_WHO=1` adds to each file the
functions that asked for it (needs `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, and slows the frames that read).
The table has a line per frame: what was going on, its time, the counts and the five longest steps. **Counts do not depend
on the machine's load, so rank by them first.** Times do: compare the cheapest of several runs of the same frame.

`a_minute_with_every_weapon_and_every_enemy_reads_no_file` is the guard. With the game's data at hand it is one of the
ordinary tests: the campaign's first level (or `SS2_BUSY_LEVEL`), every weapon and every kind of enemy at twice the pace, and
no file may be read in a frame. `MAY_BE_READ` in the same file is the list of exceptions with the reason for each.

What a player has that no level foresees (the console's `give`, a co-op partner's gift) is read by two threads as soon as
he has it, and sent to the graphics card a megabyte a frame (`late_steps.rs`).

### Measured 2026-12-25

All 42 levels of the campaign, before and after; the counts of one run each (a second run of 14 levels gave the same ones). The times are of
14 levels, each played twice by the old and the new build in turns on a laptop on which other builds ran, and each frame
has the smaller of its two times. "Over their neighbours" is against the median of the twenty frames around it.

| What happens | Files read, before | in frames | Files read now | Longest frame, before | now | Frames 8 ms over their neighbours, before | now |
|---|---|---|---|---|---|---|---|
| a weapon the level does not have is taken out (`give all`) | 8,354 | 451 | 0 | 93 ms | 15 ms | 111 | 15 |
| its shots | 1,563 | 422 | 0 | 12 ms | 10 ms | 0 | 0 |
| one of the level's own is taken out | 764 | 346 | 0 | 12 ms | 10 ms | 0 | 0 |
| its shots | 995 | 384 | 0 | 11 ms | 11 ms | 0 | 0 |
| a weapon after a death | 264 | 171 | 0 | 15 ms | 10 ms | 1 | 0 |
| the Serious Bomb comes out and goes off | 588 | 85 | 0 | 75 ms | 14 ms | 11 | 0 |
| the sniper zooms and fires | 169 | 127 | 0 | 8 ms | 8 ms | 0 | 0 |
| a hand grenade | 210 | 42 | 0 | 8 ms | 8 ms | 0 | 0 |
| a cut-scene, the view from behind | 187 | 17 | 0 | 31 ms | 8 ms | 9 | 0 |
| the player dies and starts again | 91 | 85 | 0 | 112 ms | 18 ms | 17 | 8 |
| an enemy comes, is hurt, dies, bursts | 82 | 50 | 0 | 82 ms | 37 ms | 34 | 19 |
| a chapter begins and saves | 77 | 5 | 0 | 155 ms | 11 ms | 3 | 0 |
| something is picked up | 32 | 9 | 0 | 32 ms | 8 ms | 1 | 0 |
| something breaks | 29 | 22 | 0 | 12 ms | 9 ms | 0 | 0 |
| everything else | 33 | 9 | 0 | 14 ms | 11 ms | 1 | 0 |
| **together** | 13,438 | 2,225 | 0 | 155 ms | 37 ms | 188 | 42 |

The game makes 3,856 textures, meshes and large buffers in 866 of these frames before, and 5,011 in 1,920 after. More, because a
weapon handed out by `give all` is made as the body seen from outside holds it too, and in smaller portions: 4,617 of them
are such weapons. Without them it is 854 before and 394 after.

What still stands out, all of it 8 to 12 ms over the frames around it but the last: a single picture of 5.6 MB of a weapon that
`give all` handed out (a picture goes to the card whole); the frame in which the player starts again after a death (the
chapter's state is put back, 6 to 8 ms of simulation); the console's `spawn` itself; and a T-Mech, eleven metres wide, whom
`spawn` puts into the scenery of `6_1_compound` and who is pushed out of it ten centimetres at a time in one tick (30 ms, 75
before). Whether a spawner of the level ever puts one into the scenery was not looked at.

Loading takes as long as before: of seven levels, each loaded 7 to 13 times by both builds in turns, the shortest times differ
by -0.29 to +0.02 s (1.4 to 3.6 s), and the median memory of the process as the level is entered, about 1 GB, by -43 to
+9 MB. Three of them again with the finished code, four times each: -0.38 to -0.08 s and -13 to +10 MB. The runs of one build
on one level lie 40 to 130 MB apart.

What is still made on the graphics card in play, and stays:

| What | Why |
|---|---|
| the pictures and meshes of a weapon the level does not foresee | read by threads, spread over the frames in which it is taken out |
| another megabyte for the instances, uniforms and palettes, or for the particles | the pool grows with what is in view, once each time it is full |
| the target a refraction samples, and that of the outlines | as large as the picture; made when something that refracts or an outline is first seen |

## Settings

| `SS2_PROFILE` | Effect |
|---|---|
| unset, empty, `0`, `off`, `false` | no profiling (the default) |
| `1`, `on`, `true`, `yes` | serve on `127.0.0.1:8585` |
| `IP:PORT`, for example `127.0.0.1:9000` or `[::1]:8585` | serve there |
| anything else | a warning is logged and profiling stays off |

The server accepts connections from whoever can reach the address. The default is local to the machine; an address
such as `0.0.0.0:8585` makes the stream available to the network and the app logs a warning. Profile data is timing
only (scope names and durations), no player or game data.

A build without the feature that is started with `SS2_PROFILE=1` only logs that it has no profiler; rebuild with
`--features profile`. The options and the status are written to the log file (see `docs/user/troubleshooting.md`).

## Checking that it works without the viewer

With the app running (`SS2_PROFILE=1 cargo run -p ss2-app --features profile -- --smoke-frames 400000`), a plain TCP
connection to `127.0.0.1:8585` returns a stream that starts with the bytes `02 00 50 46 44 34` (`PFD4`, the puffin
data packet) and contains the scope names `redraw` and `render`. This is how the integration was checked on Windows.

## Dependencies

`puffin` and `puffin_http` are optional dependencies of `ss2-app`, compiled only with `--features profile`, so
they are not in a default or release build. They pull in `bincode` 1.3.3, which RustSec lists as unmaintained (not
vulnerable); `deny.toml` ignores that advisory with the reason and the condition for revisiting it. To check the
feature's dependencies, run `cargo deny --all-features check` (the CI run does not enable the feature).

## Not covered

- GPU timings (T04-019) and the in-game overlay (T10-007) are separate tasks.
- Tracy is not integrated: its client library compiles C++ and the viewer must match the library version, which
  makes setups fragile. If a developer needs it, a `profile-tracy` feature can be added next to `profile` later.
- Network profiling (`net_graph`, T08-018) and frame pacing (T03-013) have their own tasks.
