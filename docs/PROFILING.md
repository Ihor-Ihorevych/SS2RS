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
