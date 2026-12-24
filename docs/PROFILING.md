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
- `ss2-server` is not instrumented yet.
