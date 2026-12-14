# Multithreading Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Shorter frames on a multi-core PC: measure, run the heavy loops on workers, then draw on a render thread.

**Architecture:** `rayon` for data-parallel loops over borrowed data, with all GPU calls and game-state writes kept serial on the main thread. The `Renderer` value is handed back and forth with a render thread through one owner type, so only one thread can ever reach it.

**Tech Stack:** Rust, wgpu, rayon, `std::sync::mpsc`, `ss2_core::jobs::ThreadPolicy`.

**Spec:** `docs/superpowers/specs/2026-12-14-multithreading-design.md`

## Global Constraints

- Game logic (`ss2-sim`, `ss2-physics`, `ss2-net`, the `ss2-game` tick) stays on one thread in a fixed order.
- Same picture and behaviour with any number of threads.
- A loop is parallelised only if it costs at least 0.5 ms; the render thread only if rendering is at least 20% of the frame (CPU time, vsync off).
- `SS2_WORKERS=1` runs loops on one worker; `SS2_RENDER_THREAD=0` turns the render thread off.
- No `unsafe`. Roadmap claim per task (`AGENTS.md` §1), commits `-s` with the task ID, merge own PR when green.
- At most two agents at once; no long in-game tests; never touch a running `ss2-app`; test one crate, filtered.

## Review Focus

- Window minimised, resized or closed while a frame is on the render thread: no hang, no panic.
- Device or surface lost during present: handled on the main thread as today.
- Level change (new world generation) while a frame is in flight: nothing from the old world is drawn with new handles.
- A panic on the render thread: the app ends with a crash report, not a frozen window.
- `SS2_WORKERS=0`, empty or garbage: the default count is used.

---

Tasks run in this order, one at a time (they all touch `app.rs`). Tasks 3 and 4 are skipped, with the numbers
recorded, if their gate fails. Start after the kill slowdown fix has merged; use its timings.

### Task 1: Frame stage timing

**Files:**
- Create: `crates/ss2-app/src/frame_stats.rs`
- Modify: `crates/ss2-app/src/app.rs` (`App::frame`, `advance`, `redraw`), `crates/ss2-app/src/main.rs`, `docs/PROFILING.md`
- Test: in `frame_stats.rs`

**Interfaces:**
- Produces: `pub(crate) enum Stage { Logic, Particles, Pose, Upload, Render }`; `FrameStats::from_env() -> Option<FrameStats>` (`SS2_FRAME_STATS=1`); `record(&mut self, Stage, Duration)`; `end_frame(&mut self)`; `summary(&self) -> Vec<(Stage, Duration /* mean */, Duration /* p99 */, Duration /* worst */)>`.

- [ ] Write failing test `summary_reports_mean_p99_and_worst_per_stage`: 100 frames with `Pose` = 1..=100 ms give mean 50.5 ms, p99 99 ms, worst 100 ms; a stage never recorded gives zeros.
- [ ] Run `cargo test -p ss2-app --bin ss2-app frame_stats`; expect a compile failure.
- [ ] Implement; wrap each stage in `redraw`/`advance` with a `profile_scope!` of the stage name and a `record`; log the summary every 5 s and clear it.
- [ ] Run the test; expect PASS.
- [ ] Capture release numbers: `SS2_FRAME_STATS=1 ss2-app --level 1_1_jungle --frames 600` and the same for `6_5_bossarena`, vsync off in settings. Put the table in `docs/PROFILING.md` with each gate's verdict.
- [ ] Commit.

### Task 2: Workers, then parallel puppet posing

**Files:**
- Create: `crates/ss2-app/src/workers.rs`
- Modify: `Cargo.toml`, `crates/ss2-app/Cargo.toml`, `crates/ss2-app/src/main.rs`, `crates/ss2-app/src/puppet_render.rs` (`pose`), `crates/ss2-app/src/script_anim.rs`
- Test: `workers.rs`, `puppet_render.rs` tests

**Interfaces:**
- Produces: `pub(crate) fn init(requested: Option<&str>) -> usize` — builds rayon's global pool once with `ThreadPolicy::detect(ThreadRole::reserved_count())`, the override from `parse_worker_override`, threads named `ss2-worker-{n}`; returns the count.
- `pose` keeps its signature. Inside: (1) serial pass choosing clips and transforms and doing every `ScriptAnims` write; (2) `par_iter_mut` sampling palettes through `&self`; (3) serial `renderer` calls in entity-ID order.

- [ ] Write failing test `worker_count_ignores_zero_and_garbage`: `init` input `Some("0")`, `Some("x")` and `None` resolve to the policy default; `Some("3")` to 3 (test the pure resolver, not the global pool).
- [ ] Write failing test `posing_gives_the_same_palettes_on_one_and_four_workers`: 16 slots at distinct times, run step 2 inside `ThreadPoolBuilder::num_threads(1)` and `(4)` pools, assert the palettes are equal.
- [ ] Run `cargo test -p ss2-app --bin ss2-app -- workers posing`; expect failure.
- [ ] Add `rayon` to `[workspace.dependencies]`, run `cargo deny check`, implement. If `GameplayWorld` is not `Sync`, pass step 2 only the per-slot data it reads.
- [ ] Run the tests; expect PASS.
- [ ] Re-capture Task 1's numbers. Merge only if `Pose` got faster.
- [ ] Commit.

### Task 3: Parallel particles (gate: `Particles` ≥ 0.5 ms)

**Files:**
- Modify: `crates/ss2-particles/src/system.rs` (`update`, `build_frame`), `crates/ss2-particles/Cargo.toml`
- Test: `crates/ss2-particles/src/sim_tests.rs`

**Interfaces:**
- Signatures unchanged. `update` steps slots in parallel only when the free budget (`config.budget - live`) is at least the sum over occupied slots of `emitters × per_emitter_cap`; otherwise serially, as today. Removal and `UpdateStats` stay serial, in slot order. `build_frame` builds one `ParticleFrame` per emitter in parallel and appends them in sorted draw order. `ParticlesView::update`'s writes into `GameplayWorld` stay serial.

- [ ] Write failing test `parallel_and_serial_updates_give_the_same_frame`: 64 effects, 120 steps of 1/60 s, on 1 and 4 workers, equal `UpdateStats` and equal `ParticleFrame` vertices and batches.
- [ ] Write failing test `a_tight_budget_keeps_the_serial_result`: budget 100 with effects wanting more; both worker counts give the same live count per slot.
- [ ] Run `cargo test -p ss2-particles parallel tight_budget`; expect failure, implement, expect PASS.
- [ ] Re-capture numbers; merge only if `Particles` got faster. Commit.

### Task 4: Render thread (gate: `Render` ≥ 20% of the frame)

**Files:**
- Create: `crates/ss2-app/src/render_host.rs`
- Modify: `crates/ss2-app/src/app.rs` (every `self.renderer` use; the end of `redraw`; `App::frame`; `window_ready`; `window_lost`)
- Test: in `render_host.rs`

**Interfaces:**
- Produces:
  - `pub(crate) struct RenderHost<R, J, O>` owning `R` when idle; `new(run: fn(&mut R, J) -> O, threaded: bool) -> Self`
  - `put(&mut self, R)`; `get(&mut self) -> Option<&mut R>` (waits for the job in flight); `take(&mut self) -> Option<R>` (waits)
  - `submit(&mut self, job: J)` (waits, then sends `R` and the job; runs inline when not threaded)
  - `result(&mut self) -> Option<O>` (the last finished job's output)
- In the app: `R = Renderer`, `J = FrameJob { camera: Option<Camera>, list: DrawList, hud: Option<UiFrame or the type `self.hud.frame()` returns, by value>, clear: Color }`, `O = (Result<(), RenderError>, DrawList, hud)` so buffers are swapped back and reused without allocating (`docs/UI_BUDGET.md`).

- [ ] Write failing test `get_waits_for_the_job_in_flight`: `R = Vec<u32>`, the job blocks on a channel; `get` returns only after release, with the job's push visible.
- [ ] Write failing test `a_panic_in_the_job_reaches_the_caller`: the next `get` panics with the job's message (`resume_unwind`), it does not hang.
- [ ] Write failing test `take_during_a_job_returns_the_renderer` and `unthreaded_runs_inline`.
- [ ] Run `cargo test -p ss2-app --bin ss2-app render_host`; expect failure.
- [ ] Implement with one long-lived thread named `ss2-render`; `SS2_RENDER_THREAD=0` sets `threaded = false`. Add `const _: () = { fn send<T: Send>() {} fn check() { send::<Renderer>() } };`. If it does not compile, or presenting off the main thread fails on Windows, stop and write an RFC (spec, Stage B).
- [ ] In `app.rs`, reach the renderer only through `host.get()`; move `set_render_scale` out of `App::frame`'s start to the upload step, so `advance` never waits.
- [ ] Run the tests; expect PASS. Render one frame with the thread on and off and compare them.
- [ ] Capture numbers, then ask the owner to play: stutter, input lag, resize, alt-tab, level change, quit.
- [ ] Commit.

## Not planned yet

Parallel CPU culling of grass and scenery, and preparing assets before they are needed: written after Task 1 shows
what they cost, and after the kill slowdown's cause is known.
