# Multithreading: per-frame workers, then a render thread

Status: design, waiting for the owner's approval. Date: 2026-12-14.

## Intent

The owner does not want the engine bound to one thread. The aim is shorter frames on a multi-core PC (the owner's
has 12 logical cores), with room to grow as fights and levels get heavier.

## Today

- Own threads: level loading (`ss2-app/src/play.rs`), asset workers (`ss2-assets`), audio, server metrics.
- Everything else in a frame runs on the main thread: `App::frame` calls `advance` (game logic) and then `redraw`,
  which mixes reading game state, particle stepping, puppet posing, GPU uploads, command encoding and present.
- `ss2-core::jobs` (`ThreadPolicy`, `JobPool`) exists and nothing outside it uses the pool.
- Skinning itself is already on the GPU; only the poses are computed on the CPU.
- Nobody has measured how a frame divides between these stages.

## Goals

1. Measure each frame stage, then parallelise the ones that cost something.
2. Game logic and drawing overlap in time.
3. The same picture and the same game behaviour with any number of threads.
4. One switch back to single-threaded running, for comparison and for chasing bugs.

## Non-goals

- Parallel game logic. `ss2-sim`, `ss2-physics`, `ss2-net` and the `ss2-game` tick stay on one thread in a fixed
  order; co-op depends on repeatable behaviour.
- An ECS or task-graph rewrite.
- Mobile core pinning (Phase 2).

Anti-goals: a change that is faster on paper but not on the owner's PC; a data race or deadlock traded for a few
percent; extra threads that leave the PC unresponsive during play or builds.

## Approaches

| Approach | Gain | Cost and risk |
|---|---|---|
| A. Parallel loops inside the frame | what the parallelised loops cost today | small, piece by piece, low risk |
| B. A render thread | a frame costs the slower of logic and drawing, not their sum | moderate; ordering between upload and draw |
| C. Game logic as parallel systems | highest ceiling | large rewrite; risks repeatable behaviour |

**Picked by the owner (2026-12-14): A, then B.** C is out.

## Stage 0: measure

Time, per frame: game logic, particle stepping and vertex building, puppet posing, other uploads, encode and
submit, present. The app has only two profiling scopes today (`redraw`, `render`), so add one per stage, plus a
plain summary that needs no viewer (`SS2_FRAME_STATS=1` logs the mean, 99th percentile and worst of each stage
every few seconds). Numbers come from a release build, in two ways: short scripted captures of a few seconds for
the start views of `1_1_jungle` and `6_5_bossarena`, and the summary the owner's own play writes, for fights. The
work does not wait for the owner: without their log the gates are judged on the captures. Times are CPU time,
measured with vsync off, so waiting for the display does not count as cost.

Gates (the builder's to report, the owner's to override):

- A loop is parallelised only if it costs at least 0.5 ms in one of those scenes.
- Stage B goes ahead only if encode, submit and present are at least 20% of the frame there.

## Stage A: parallel loops

- Candidates, in order of expected worth: puppet posing, particle stepping, particle vertex building, CPU culling
  (grass and scenery), and any asset decode or GPU upload that stage 0 finds happening on the main thread during
  play.
- Data-parallel loops over borrowed data use `rayon` (new dependency; this crate forbids `unsafe`, and the
  existing `JobPool` takes owned jobs only). Its pool is sized and named from `ThreadPolicy`, and `SS2_WORKERS=1`
  runs everything on one worker.
- Background work (decoding and preparing assets before they are needed) uses the existing `JobPool` or
  `ss2-assets` workers.
- Particle stepping runs in `redraw` today and takes the gameplay world mutably. Only the per-emitter simulation
  and vertex building go onto workers; whatever writes into the gameplay world stays serial on the main thread.
- Each loop writes only to its own item; results are joined in item order. Nothing that the game tick reads may
  depend on which job finished first.
- One pull request per loop, each with before and after numbers. A loop that does not get faster is not merged.

## Stage B: render thread

The renderer is handed back and forth instead of being shared:

1. The main thread runs game logic for frame N. It does not touch the renderer.
2. It waits until the renderer is back from frame N-1, does frame N's uploads, and sends the `Renderer` value to
   the render thread.
3. The render thread encodes, submits and presents, then sends it back. Meanwhile the main thread runs frame N+1.

- A small owner type in `ss2-app` is the only way to reach the renderer; asking for it waits for the render thread.
  The compiler then rules out two threads using it at once, and resize, settings and screenshots need no special
  cases.
- Dropping or replacing the renderer (window lost, closing, device rebuild) goes through the same owner type, so it
  waits first. Errors from submit or present, device loss included, come back with the renderer and are handled
  on the main thread as today.
- This needs `Renderer: Send` and no change to the renderer's API. If that turns out not to hold (or the window
  surface cannot present from another thread on a platform), stop and write an RFC before choosing another design.
- `App::frame` must not touch the renderer before `advance` (today it sets the render scale there); such calls
  move to the upload step.
- The draw list, HUD frame and camera are moved or swapped to the render thread, not borrowed from the app.
- A panic on the render thread ends the app with the usual crash report, never a silent hang.
- Latency: none added while game logic is the slower side. When drawing or vsync is slower, input can be up to
  about one frame older. `SS2_RENDER_THREAD=0` turns the thread off.

## Testing

- Unit tests: each parallel loop gives the same output with 1 and with many workers; the renderer owner type
  blocks until the renderer is back and survives a render-thread panic.
- One rendered frame compared with the thread on and off.
- Frame statistics before and after on the owner's PC; the owner plays it and reports stutter or input lag.

## Constraints

PC first. At most two agents at once. No long in-game tests. The sim-safe crate rules of `AGENTS.md` stand.

## Left to the builder

Names, the exact statistics format, chunk sizes, the channel type, and the roadmap task split.
