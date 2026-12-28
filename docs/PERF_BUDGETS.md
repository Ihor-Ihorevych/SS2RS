# Performance budgets and benchmarks

Status: **PROPOSED** (T12-004). Each number is one of:

- **PROPOSED**: chosen here, basis stated. Not binding.
- **MEASURED**: from a repository document that records a measurement (only §5.6).
- **TBD**: no basis in the repository yet; the task that will supply it is named.

The T00-019 draft had memory, load-time and frame-split numbers that no repository document supports.
They are removed and marked TBD. Budgets become binding when T12-004 measures them on the reference PCs
and the owners accept them (`docs/PC_1_0_CHECKLIST.md` §2).

## 1. Purpose and scope

- **Purpose:** define "fast enough" for SS2RS on PC, how it is measured, and when a change is a regression.
- **Scope:** PC first: Windows, then Linux and macOS (design spec §2, G1). Renderer target: "PC
  (Vulkan/DX12/Metal), 60 fps with hordes" (`docs/roadmap/T04-renderer.md`).
- **Mobile is not here.** Memory: T12-005. Perf and thermal: T12-019. Device tiers: T12-006. All PHASE 2, after M8.
- **Not here:** network bandwidth (T08-007). The tick rate is decided: 60 Hz, physics at 120 Hz (T01-089).

## 2. Reference PC tiers (PROPOSED, by hardware class)

Classes, not products: the repository names none. T12-004 binds each tier to one physical machine and
records its CPU, GPU, driver, RAM and storage in the report.

| | Low | Mid | High |
|---|---|---|---|
| CPU | 4 cores, about 2017 class | 6 cores, about 2020 class | 8+ cores, recent |
| RAM | 8 GB | 16 GB | 32 GB |
| GPU | integrated or entry discrete, 2 GB class | discrete, 4 GB VRAM class | recent high-end discrete |
| Storage | SATA SSD | NVMe SSD | NVMe SSD |
| Target resolution | 1280 x 720 | 1920 x 1080 | 2560 x 1440 |
| Frame target | 30 fps floor | 60 fps | 144 Hz refresh |

Basis: 1280 x 720 is the menu golden size (`docs/TESTING.md` §3.4); 1920 x 1080 is the UI canvas (T10-030);
60 fps is the renderer target (T04); the Low floor is "still playable" (`docs/PC_1_0_CHECKLIST.md` §2).
The rest is PROPOSED. The original game is 2005-era; its minimum requirements are not in the repository (§8).
HDD is not a reference tier.

## 3. Frame and simulation budgets

### 3.1 Frame budgets

| Metric | Low | Mid | High | Status |
|---|---|---|---|---|
| Frame time at target | 33.3 ms | 16.7 ms | 6.9 ms | PROPOSED (1000 / target fps) |
| 1 % low (mean of slowest 1 % of frames) | at most 50 ms | at most 25 ms | at most 10 ms | PROPOSED (1.5 x target) |
| Hitch (frame over 2 x median) | none in 10 minutes | none | none | PROPOSED |
| Visible draw calls per frame (95th percentile) | 1,000 | 2,000 | 2,000 | PROPOSED (basis §4.2) |
| GPU time per frame | TBD | TBD | TBD | timestamps, T04-019 |
| CPU time per subsystem | TBD | TBD | TBD | spans, T04-019, T11-011 |
| Render extract, 10,000 renderables | no budget | no budget | no budget | MEASURED, §5.6 |

### 3.2 Simulation step

- Tick rate: **60 Hz** (a tick is 16.7 ms), physics sub-stepped at 120 Hz (T01-089, the owner's decision; the original has no
  fixed tick, `docs/re/main-loop.md`).
- **Sim budget per system (PROPOSED, T07-017c)**, per tick of 16.7 ms on the Mid tier. A 30 fps Low tier runs two ticks in a
  33.3 ms frame, so the same per-tick shares hold there.

  | System | Budget per tick | Share | What is known |
  |---|---|---|---|
  | Physics: moving colliders, queries, character controllers | 4 ms | 24 % | queries and rebuild of the named workload about 0.9 ms once, on a laptop (section 5.7) |
  | AI think and movement | 4 ms | 24 % | not measured; the workload is in the bench |
  | Everything else of the tick (mechanisms, projectiles, scripts, network) and the CPU side of the frame | 8.7 ms | 52 % | not measured |

  The split is this project's choice, not a measurement and not the original's: physics gets about four times what the queries took
  once, to leave room for gameplay that the measurement did not have. Workloads named: 300 AI and 500 debris on a mid-range CPU
  (T07-017); a horde of hundreds (T09-017, T04-023). Nothing checks these budgets automatically.

## 4. Memory, load time, and what the original data implies

### 4.1 Memory and load time

| Metric | Low | Mid | High | Needs |
|---|---|---|---|---|
| Process memory in a level (private bytes, driver included, mean / heaviest of 20 levels) | 795 / 850 MiB (working set 544 / 595) | not measured | 1,299 / 1,414 MiB (working set 590 / 662) | [§5.13](#513-main-memory-of-the-process-t03-110): 1920 x 1080, RTX 4050 Laptop |
| GPU memory in a level (high-water mark) | 215 MiB (Low tier) | 284 MiB (Medium tier) | 588 MiB (High tier) | the heaviest of the 58 levels at 1920 x 1080 with the tier's anti-aliasing, as the graphics library counts it; Ultra 646; at 3840 x 2160 288, 400, 950 and 998 ([§5.12](#512-graphics-memory-in-a-level-t04-157)) |
| Cold start to main menu | TBD | TBD | TBD | measurement |
| Warm level load (cache present) | TBD | TBD | TBD | measurement |
| First-run archive indexing and cooking | TBD | TBD | TBD | T02-011, cooker T11-009 |
| Loader throughput (MB/s) and memory | TBD | TBD | TBD | [PC loader baseline](#58-loader-throughput-and-working-set-t02-032) |

### 4.2 What the original data implies

Only figures in the cited documents. "derived" means arithmetic on them.

- **Install:** 14 `.gro` archives, 3,012 MB on disk (derived from `docs/re/inventory.md`); the design spec says
  about 3.5 GB (§8). Largest groups: `.wld` 1,059.0 MB (107 files), `.tex` 543.7 MB (3,281), `.mdl` 229.6 MB
  (3,827). Video (`.ogv`, 1,310.8 MB) is streamed, not budgeted (`docs/re/inventory.md`).
- **Worlds:** 59 (`docs/re/wld-root.md`). The reader rules bound a world at 20,000 entities (`docs/re/wld-root.md`, rule 6); that is a bound, not a
  census. All worlds: 73,098 entities, about 1,240 per world (derived; `docs/re/wld-entities.md`).
- **Renderables:** 99,187 in all worlds, about 1,680 per world (derived; `docs/re/wld-visibility.md`).
  The campaign village `1_3_village` has 895 (`docs/re/wld-root.md`).
- **Models:** 25,383 model entities referencing 2,258 `.mdl` files (`docs/re/wld-geometry.md`); 3,517 models,
  7,351 surfaces, 2.85 million triangles (`docs/re/mdl.md`), about 2.1 surfaces per model (derived).
- **Lights:** 11,349 point and 89 directional over 59 worlds; static light is baked into 18,679 lightmap
  modifiers (`docs/re/wld-lighting.md`).
- **Textures:** width up to 4096, height up to 2048; mip-chain size formula in `docs/re/tex.md`.
- **Culling:** 362 vis boxes in 44 worlds; no portal or sector data; run-time use of groups is not stated
  (`docs/re/wld-visibility.md`).
- **Draw calls (derived, not measured):** 895 renderables at about 2 surfaces each could issue about 1,900
  draws if all are visible and unbatched. The Mid target of 2,000 therefore depends on batching and
  instancing (T04-007, T04-009, T04-023).

## 5. How performance is measured

### 5.1 What exists today

- **Micro-benchmarks** (criterion), `crates/ss2-bench`: `src/lib.rs` holds synthetic fixtures (no game data);
  `benches/` covers assets (VFS and loads), render extract and math, platform actions and lifecycle, the
  audio voice limit and physics queries. Run `cargo bench -p ss2-bench`. CI compiles them but does not time them (`docs/TESTING.md` §4).
- **`ss2-app`:** `--smoke-frames <N>` renders N frames and exits (`crates/ss2-app/src/cli.rs`); no frame-time output was found in its source;
  `--screenshot` writes a menu screen.
- **Missing:** scene runs, frame-time capture, GPU timing, memory counters, load-time logs. The only scene
  is a placeholder (T03-032).

### 5.2 Planned

- Scene runs and frame capture: T12-004. GPU timestamps, CPU spans, overlay: T04-019, T10-007. Frame profiling with puffin
  (`docs/PROFILING.md`, T11-011, optional). RenderDoc for GPU capture from M2 (same section). Net profiling
  T08-018; UI draw budget `docs/UI_BUDGET.md` (T10-023, built for the menu screens); frame pacing T03-013.
- Original-game reference numbers: T01-038 (frame times as numbers) with the harness T11-008 and T01-039.

### 5.3 Fixed benchmark scenes (PROPOSED)

The game data is not in the repository; each scene runs only on a machine with its own install.

| Id | Category | Scene | Name source |
|---|---|---|---|
| S1 | large outdoor, campaign | `Levels/01_MDigBo/1_3_Village/1_3_Village.wld` | `docs/re/wld-entities.md`, `docs/re/wld-root.md` |
| S2 | boss fight | `1_8_bossarena`, boss `models/enemies/boss_zumzum/boss_zumzum.mdl` | `docs/re/environment-levels.md`, `docs/re/destruction-models.md` |
| S3 | small arena (floor) | `Levels/Multiplayer/DM_DockingBay/DockingBay.wld` | `docs/re/wld-root.md` |
| S4 | dense interior | TBD, from a per-world census (§8) | none yet |
| S5 | horde | synthetic, hundreds of enemies and debris (not a level) | T07-017, T09-017, T04-023 |

Rules: fixed start, camera or input path stored as text, fixed seed, 60 s warm-up discarded, and a
10-minute run on Mid for hitches (`docs/PC_1_0_CHECKLIST.md` §2). Cold shader and pipeline compiles are
timed apart from warm runs (T04-007).

### 5.4 What is recorded (PROPOSED)

Per scene, tier and build: frame-time histogram (fixed buckets), p50, p95, p99, 1 % low; hitch count; draw
calls (max, p95); CPU per subsystem once spans exist; process and GPU memory high-water marks; cold and
warm load times; commit; OS; GPU and driver; resolution; settings (T03-014). Results are numbers, CSV or text
only, with no game files, game text or game screenshots (`docs/PC_1_0_CHECKLIST.md` §3). Storage location is
undecided; until T12-002 defines it, results go in the PR or issue as text.

### 5.5 Determinism and noise

- Micro-benchmarks: `black_box` inputs and results; compare on one machine against a saved baseline
  (`--save-baseline`, `--baseline`); re-run before trusting a change under about 5 %. Close other programs.
- Scene runs: fixed seed and input path; three runs per scene; median of medians; repeat the set if
  run-to-run spread exceeds 5 % (PROPOSED). Vsync off (T03-013).
- Movement code that feeds prediction follows the sim-safe rules (`docs/CODING_STANDARDS.md`).

### 5.6 Micro-benchmark baseline (MEASURED)

T00-019 author's run: release profile, criterion 1 s warm-up and 2 s measurement, Intel Core Ultra 5 225U
laptop, 15 GB RAM, Windows 11. **Not re-run for this document.** Order of magnitude only.

| Benchmark | Time |
|---|---|
| `assets/load_cached_100` | 57.1 us |
| `render_extract/reset_and_fill/10000` | 147 us |
| `render_extract/validate/10000` | 674 us |
| `render_extract/submit_null/10000` | 715 us |
| `platform/action_query_frame` | 155 ns |

Finding: `RenderWorld::validate` costs about 5x more per item at 10,000 than at 1,000 (a `BTreeSet`
duplicate check). At 2,000 renderables it is about 0.1 ms, so no change now.

### 5.7 Physics query baseline (MEASURED, T07-017)

`cargo bench -p ss2-bench --bench physics -- --warm-up-time 1 --measurement-time 2`, release profile, 12th Gen Intel Core i5-12450HX (8
cores, 12 threads), 23.7 GB RAM, Windows 11, one run by the author of T07-017. A laptop, not a reference tier; the numbers are the
**middle value** of criterion's interval and are an order of magnitude, not a budget. Synthetic scenes (no game data): boxes scattered
over a 200 by 200 arena, a hilly terrain of two triangles per cell, capsules and spheres as moving colliders.

| Benchmark | Time | Per item |
|---|---|---|
| `physics_bvh/build/1000` | 0.76 ms | 0.76 us per box |
| `physics_bvh/build/10000` | 19.3 ms | 1.9 us per box |
| `physics_bvh/build/100000` | 303 ms | 3.0 us per box |
| `physics_bvh/nearest_hit_256_rays/1000` | 1.90 ms | 7.4 us per ray |
| `physics_bvh/nearest_hit_256_rays/10000` | 2.31 ms | 9.0 us per ray |
| `physics_bvh/nearest_hit_256_rays/100000` | 1.64 ms | 6.4 us per ray |
| `physics_mesh/raycast_256/8192` (triangles) | 1.15 ms | 4.5 us per ray |
| `physics_mesh/raycast_256/131072` | 1.02 ms | 4.0 us per ray |
| `physics_mesh/sphere_sweep_256/8192` | 1.91 ms | 7.5 us per sweep |
| `physics_mesh/sphere_sweep_256/131072` | 2.13 ms | 8.3 us per sweep |
| `physics_horde_tick/rebuild_800_colliders` | 0.78 ms | 1.0 us per collider |
| `physics_horde_tick/queries_300_sight_300_ground_100_projectiles_20_blasts` | 5.77 ms | 8 us per query (720 queries) |

The workload of T07-017 is the last two rows: 300 enemies (capsules) and 500 debris (small spheres), a 131,000-triangle terrain, every
enemy looking at the player (a ray) and probing the ground (a sphere cast down), 100 projectiles (sphere casts) and 20 explosions
(sphere overlaps). **One tick of it costs about 6.5 ms of physics queries**, single threaded.

**Measured again (T07-017b, 2026-12-24)**, same command and the same processor model, one run before and one after the change. "Before" is already far
below the table above (which was not explained; the machine's load at the time is unknown).

| Benchmark | Before | After |
|---|---|---|
| `physics_bvh/build/1000`, `/10000`, `/100000` | 0.20, 3.96, 62.5 ms | 0.079, 1.30, 19.5 ms |
| `physics_bvh/nearest_hit_256_rays/1000`, `/10000`, `/100000` | 0.40, 0.51, 0.36 ms | 0.14, 0.19, 0.15 ms |
| `physics_mesh/raycast_256/8192`, `/131072` | 0.20, 0.19 ms | 0.074, 0.071 ms (0.28 us per ray) |
| `physics_mesh/sphere_sweep_256/8192`, `/131072` | 0.33, 0.38 ms | 0.32, 0.36 ms (1.3 us per sweep) |
| `physics_horde_tick/queries_...` | 1.25 ms | 0.90 ms |

What changed: a walk keeps its nodes on the stack instead of a fresh `Vec`, a box test divides by the direction once per ray and
gives only the distance, and the build selects the median instead of sorting (the same tree, item for item). A sphere sweep hardly gains: its
cost is the exact test against each triangle it is offered. The findings below are of the first measurement.

Findings (and what they do not say):

- **A query costs 4 to 9 microseconds almost whatever the size of the scene** (a ray over 1,000 boxes costs about the same as over
  100,000, and over 8,000 triangles about the same as over 131,000). So the cost is not the depth of the tree: it is **per-query
  overhead** (the traversal stack is a fresh `Vec` per query, every box is padded and tested with the general slab routine, and the
  results go through closures). That is a suspicion from reading the code, **not a profile**; nobody has profiled it. A query that
  costs a few hundred nanoseconds should be possible.
- **The BVH build is not linear:** 0.76, 1.9 and 3.0 microseconds per box at 1,000, 10,000 and 100,000. The median split sorts at every level
  (`O(n log^2 n)`); a selection instead of a sort would remove a log. Rebuilding 800 colliders each tick (0.78 ms) is cheap enough now.
- **No mobile numbers and no thread scaling**: the task asks for a re-run on mobile CPUs in Phase 2, and queries are single-threaded here.
- The queries workload has **no gameplay** in it. Since T07-017c the same group also times `controller_4_players` (four players'
  character controllers, one tick) and `ai_think_300_puppets` (`GameplayWorld::think_ai` on 300 enemies with no behaviour file, so the
  shared stand-in AI; the game's own pacing lets far quiet ones coast; one world is stepped over all iterations, so its state
  drifts as the bench runs). **No times are recorded for these two**: the machine was busy
  when they were added. No animation and no attack effects, so the real tick will cost more.

### 5.8 Loader throughput and working set (T02-032)

The `assets` benchmark measures cold asset-manager batches and the archive reader's stored and
deflated paths. Each cold batch reads 100 of the 1,000 synthetic 4 KiB files through `MemoryVfs`
and the `LenLoader` test loader. Criterion creates one manager and registry per iteration.
An untimed preflight checks that all 100 loads complete with the expected size. The archive cases read
one 4 MiB entry per iteration, with alternating fixed and pseudorandom bytes, through `ArchiveVfs`.
Archive creation and mount happen before timed reads. The archive reads use a warm OS file cache.
Throughput counts uncompressed bytes. The cached asset-manager case reports time because the
cache hits do not read asset bytes.

Measured on 2026-11-23 with the bench profile, Rust 1.99.1, an Intel Core Ultra 5 225U,
15.4 GiB visible RAM, and Windows 11 build 26100. Throughput is the middle estimate from one
20-sample Criterion run. Peak working set is the highest observed OS high-water mark per
benchmark process in a separate profiling run. It includes the harness and fixture setup.
Use these measurements as a baseline for this machine and workload.

| Benchmark | Throughput (MB/s) | Peak working set (MiB) |
|---|---:|---:|
| `assets/load_cold_100` | 3,472.9 | 9.37 |
| `asset_archive/stored_4mib` | 1,740.2 | 9.05 |
| `asset_archive/deflated_4mib` | 230.02 | 9.17 |

Run the same throughput cases from the repository root.

```sh
cargo bench --locked -p ss2-bench --bench assets -- 'asset_archive|^assets/load_cold_100$' --sample-size 20 --warm-up-time 1 --measurement-time 4 --color never
```

Collect a fresh five-second working-set sample per case in Windows PowerShell.

```powershell
$messages = cargo bench --locked -p ss2-bench --bench assets --no-run --message-format=json
if ($LASTEXITCODE -ne 0) { throw 'Benchmark build failed' }
$bench = $messages | ConvertFrom-Json |
    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'assets' -and $_.executable } |
    Select-Object -ExpandProperty executable -First 1
if (-not $bench) { throw 'Benchmark executable not found' }

foreach ($case in 'assets/load_cold_100', 'asset_archive/stored_4mib', 'asset_archive/deflated_4mib') {
    $process = Start-Process -FilePath $bench -PassThru -WindowStyle Hidden -ArgumentList @(
        $case, '--exact', '--bench', '--profile-time', '5'
    )
    $peak = 0L
    while (-not $process.WaitForExit(50)) {
        $process.Refresh()
        try { $peak = [Math]::Max($peak, $process.PeakWorkingSet64) }
        catch { if (-not $process.HasExited) { throw } }
    }
    if ($process.ExitCode -ne 0 -or $peak -eq 0) { throw "Measurement failed for $case" }
    '{0} {1:F2} MiB' -f $case, ($peak / 1MB)
}
```

### 5.9 Level load and scene memory (T02-021)

What a level load reads and keeps, and what T02-021 changed. The app logs it on every load: `scene memory as
loaded` (what `LevelScene::memory` counts, by kind), and the `--level NAME --screenshot OUT` mode also logs
`load stages began at (ms)`, `upload_ms` and `scene memory once on the GPU`. Run with `SS2_LOG=info`.

What a load does (unchanged by T02-021): it reads and parses the whole `.wld` (embedded models and every lit
placement's lightmap with it), reads and builds every model the world places, then reads and converts every texture
the materials, the sky and the crumbs name, all before the first frame. Until T02-045 the app then read the `.wld` again for its
entity records (movers, script-hidden models, the gameplay entities). The first frame uploads everything to the GPU.

Measured on 2026-12-10 with the release profile, 640 x 360 offscreen shots, Windows 11, 12th Gen Intel Core i5-12450HX
laptop (not a reference tier), median of three runs each, back to back, with another `ss2-app` running on the same
GPU. "Before" is `main` at the T02-021 claim, "after" the T02-021 branch. Peak working set and peak private bytes are
the process's high-water marks over the whole run, sampled from outside; they include the GPU driver's own memory,
which is most of the private bytes (about 300 to 450 MiB appear when the renderer is made).

| Level | Load (ms) | Scene on the CPU as loaded (MiB) | of which textures | Scene on the CPU once on the GPU, before / after (MiB) | Peak working set, before / after (MiB) | Peak private, before / after (MiB) |
|---|---:|---:|---:|---:|---:|---:|
| `1_1_jungle` | 759 / 775 | 56.8 | 50.3 (lightmaps 5.8) | 56.8 / 6.5 | 328 / 276 | 632 / 587 |
| `1_2_approachingvillage` | 591 / 611 | 46.3 | 41.8 (lightmaps 8.4) | 46.3 / 4.5 | 340 / 303 | 607 / 571 |
| `3_2_chifang_city` | 726 / 743 | 45.1 | 37.7 (lightmaps 9.9) | 45.1 / 7.4 | 365 / 317 | 635 / 587 |

Findings:

- **Textures are 84 to 90 % of what a level keeps on the CPU**; meshes, collision, animations and crumbs together are
  4.5 to 7.4 MiB. Since T02-021 the app takes the texels out of the scene, uploads them and drops them: a level keeps
  4.5 to 7.4 MiB instead of 45 to 57 MiB, and the peaks fall by 36 to 52 MiB. A GPU device rebuild reads the textures
  again from the install (the level is loaded again for them, on the main thread, about as long as a load), and
  "Restart Level" loads the level again behind the loading screen.
- **Load time did not change** (within run-to-run noise). In single jungle runs the world took about 0.15 s, the
  models about 0.13 s and the textures, lightmaps and sky about 0.13 s; the app's second read and parse of the
  `.wld` for its entity records took about 0.19 s of a 0.66 s load, the largest single step after the world itself.
- **Not measured:** the interactive app (a window), the sound bank's decoded sounds, GPU memory, and a low-RAM
  machine. The load itself still holds every decoded texture until the first frame (the peak during the load phase
  is unchanged); the follow-ups in `docs/roadmap/T02-data-formats.md` stream them to the GPU during the load.

**One read and one decode per load (T02-045).** The app now reads and decodes the `.wld` once: the scene, what
movers and scripts carry out of the baked batches, the gameplay entities (on a second thread, T07-091) and the
navigation mesh all come from that one decoded file, which is dropped before the models and textures are read
unless the entity spawn is still running. Before, one load read the file three times and decoded it up to eight
times. Measured on 2026-12-23 on the same laptop with a temporary test that calls the interactive app's whole load
(collision, session and particle effects included, no GPU upload) on `1_1_jungle` four times in one process,
release profile, median of runs 2 to 4: **3.81 s before, 2.37 s after**. Peak memory was not measured.

**What is left of the load phase (T02-044).** The upload no longer happens in one frame (T03-095: the loading
screen uploads for about 80 ms a frame) and the first pictures are drawn under it (T03-046). Measured on
2026-12-24 on the same laptop, other builds running, with `load_memory_measure` (`ss2-app`, release, the app's own
load to the level entered, a 64 x 64 offscreen renderer, one process a run, three runs): peak working set 551, 522
and 553 MiB and peak private 1,425, 1,159 and 1,299 MiB in `1_1_jungle`, `1_2_approachingvillage` and
`3_2_chifang_city` (medians). The same runs with each texture dropped as soon as it was uploaded: working set 543,
534 and 559 MiB, private 1,424, 1,157 and 1,299 MiB, which is within the spread of the runs, so the change was not
kept. Not measured: dropping textures while the worker is still decoding, which needs the loader to hand them over
one at a time.

The longest frame of the same load (one run a level) was 628, 863 and 615 ms in the three levels, far above the
80 ms a frame the upload works for. It was found on 2026-12-24 (T02-044) by timing the parts of each frame: the
frame that takes the loaded level also made the upload's entry (about 40 ms), read the HUD's pictures (150 to
300 ms, one call) and did its first 80 ms of upload. The entry and the HUD's pictures now have a frame each and the
upload starts in the third. Measured with the same test, release profile, same laptop, longest frame of the whole
load, its range over six runs before and three after:

| Level | Before (ms) | After (ms) |
|---|---:|---:|
| `1_1_jungle` | 364 to 503 | 182 to 205 |
| `3_2_chifang_city` | 319 to 490 | 200 to 213 |
| `7_7_mental` | 342 to 558 | 184 to 210 |

What is left over 100 ms are single steps that are not cut: one model of an enemy, a weapon or an item, the
pipelines of one kind of material pass, the rest of the world after the last texture (to 330 ms in one
`7_7_mental` run), and the first frame of play.

**Reading ahead (T02-047).** What the entry's steps cost on the main thread (`5_1_village`, optimised test build, a
throwaway probe on the same laptop, other builds running): about 4.7 s, of which reading and inflating from the
archives was only about 630 ms (13 %: 2,364 reads of 944 files, 448 files read more than once, about 360 ms of reading
that was done again, 138 MB of `.tex`), the rest parsing, building meshes, skeletons and animations, and the upload.
So the parsing and building now run on worker threads (`ss2-app` `load_ahead.rs`: the machine's cores less two, 1 to
6, 2 at most on a phone, `SS2_LOAD_WORKERS=N` to set it and `0` for the serial load) from the first frame of the entry,
at most 24 steps ahead of the main thread, and the steps take the results in their own order; what a worker did not
make a step makes itself. The median entry (from the level coming up to play being possible), in turns, five runs
after one thrown away, the lowest medians of the sessions:

| Level | 4 cores pinned, 2 workers: serial, read ahead | 12 logical cores, 6 workers: serial, read ahead |
|---|---:|---:|
| `1_1_jungle` | 2.86 s, 1.21 s | 2.75 s, 0.89 s |
| `1_5_city_suburbs` | 3.11 s, 1.44 s | 3.06 s, 1.57 s (best runs 2.69, 0.90) |
| `5_1_village` | 3.33 s, 1.50 s | 2.6 s, 1.0 s (quiet; 3.7 s, 2.8 s on busy runs) |

The whole load (the loading worker's first half included, which is unchanged: 1.7 to 2.4 s) fell from 4.94, 4.91 and
5.59 s to 3.46, 3.27 and 3.72 s on 4 cores. The process's CPU time is the same within the noise (jungle 8.6 s serial
and 7.75 s read ahead on 12 cores; 7.7 and 7.5 s on 4), so the gain is the work spread over idle cores and is smaller on
a busy machine. The main thread waited for the workers 30 to 76 ms of an entry (the log line "level entered in
steps"). The loading screen's frames over 100 ms fell from 9 to 21 to 1 to 7 a load; the longest frame is 109 to 182 ms
in quiet runs. What is left on the main thread is the upload (about 0.75 s), the pipelines and the first level's HUD.
Not measured: a windowed game, a phone, a machine with 2 cores or a slow disk.

**The first half in parallel (T02-048).** The loading worker's half, from the start of the load to a session ready to
be entered, was one thread. A throwaway probe on the same laptop (optimised test build, other builds running) said
where its time went, in ms:

| | `1_1_jungle` | `1_5_city_suburbs` | `5_1_village` | `7_7_mental` |
|---|---:|---:|---:|---:|
| the `.wld`: read, unpack, decode | 98 | 132 | 154 | 83 |
| the world and the records of it | 109 | 113 | 116 | 75 |
| models (read, decode, build) | 86 | 71 | 73 | 29 |
| textures and lightmaps | 193 | 196 | 159 | 130 |
| ground crumbs | 28 | 25 | 148 | 136 |
| what breakable things turn into | 70 | 64 | 34 | 737 |
| collision | 115 | 138 | 76 | 3 |
| boxes of the pieces set apart | 22 | 1 | 7 | 288 |
| the enemies, props and rides of the session | 409 | 220 | 572 | 595 |
| cameras, scripts, lengths of sounds | 116 | 100 | 110 | 67 |
| effects of the level and its fights | 663 | 598 | 576 | 717 |

Reading and unpacking are a small part again; much of the rest was done more than once: the two animation sets the
bipeds share were decoded 7 to 10 times a load, a kind of enemy's parameter file was opened by each of about ten
readers, and `7_7_mental` read the model and the texture of one broken tree 134 times. A file is now decoded once a
load, and the decoding, the crumbs and the shapes run on helper threads (`ss2_core::crew`; as many as T02-047 reads
ahead with, and those start when these have ended), while the loading thread puts the results together in the order it
always did. The medians of five loads, the two builds in turns, each a new process whose first load is thrown away:

| Level | 4 cores pinned, 2 helpers: before, after | 12 logical cores, 6 helpers: before, after |
|---|---:|---:|
| `1_1_jungle` | 1.59 s, 0.61 s | 2.20 s, 0.63 s |
| `1_5_city_suburbs` | 1.40 s, 0.60 s | 1.81 s, 0.61 s |
| `5_1_village` | 1.74 s, 0.77 s | 1.71 s, 0.58 s |
| `7_7_mental` | 2.93 s, 0.98 s | 2.59 s, 0.59 s |

The five runs of a cell lie within 20 % of each other; other builds shared the machine (the session on 12 cores was the
busier one: its "before" is slower than that on 4). Without helpers (`SS2_LOAD_WORKERS=0`, 4 cores) the new build takes
1.18 s in the jungle and 1.53 s in `7_7_mental`: that much is work no longer done twice. The whole load, to the level
entered (`load_memory_measure`, medians of five in turns), fell on 4 cores from 3.59 to 2.13 s in the jungle and from
5.49 to 3.04 s in `7_7_mental`, on 12 from 2.85 to 1.43 s in the jungle and from 3.06 to 1.77 s in the village. The
longest frame of the loading screen is what it was (medians 121 to 143 ms after, 128 to 149 before); the first run of
the new program had one of 520 and 390 ms, which none of the 24 after it had and which was not looked into. The peak
working set of the whole load is the same within 4 MiB (medians), the peak private memory 6 to 41 MiB higher; the first
half alone peaks 6 to 21 MiB higher. A load that is left (Escape, another load, a client's level change) ends within
0.2 s of it, measured at every 25 ms of two levels; before it ran to its end. What is left is mostly one thread's: the
`.wld` file and the world made of it (about 0.2 s) and the collision tree (0.1 to 0.15 s, the enemies are read beside
it). Not measured: a windowed game, a phone, a machine with 2 cores or a slow disk.

**The same level again (T02-049).** A saved game of the level being played, "Restart Level", or a co-op host's restart
that his guests follow: the scene, the collision, what is on the graphics card and the models and sounds of the fights
go from one game to the next, and only the session is made again. All 59 levels of the install, each loaded whole,
played a little, restarted, saved and loaded (`again_compare`, optimised test build, 320x180 without a window, 12
logical cores with 6 helpers, other builds on the machine); the 42 campaign levels, median (least to most):

| | Whole load | Restarted | A saved game loaded |
|---|---:|---:|---:|
| to the level entered | 1.66 s (1.07 to 2.79) | 0.44 s (0.42 to 1.12) | 0.48 s (0.43 to 1.00) |
| longest frame | 120 ms (94 to 181) | 13 ms (6 to 46) | 28 ms (10 to 62) |

A least time of 0.4 s is in these: the loading screen stands that long, or it would only flash up. What is left is the
`.wld` file and the world made of it, and the enemies, props and items of the session. No mesh is on the card twice
after a restart, and at most two small textures more (128 KiB: pictures that play first needed), once.
Two things were found on the way that every load of a saved game had: its state was read twice, and putting it over the
level looked each triangle of the collision up in the list of everything that breaks. `1_7_city_metropolis` stood still
for 194 ms there and now for 55; a chapter that begins again after a death did the second of them too. And what a
breakable thing turns into is in the scene once and not once for each placement: the peak working set of `7_7_mental`'s
load fell from 675 to 611 and 621 MiB (two runs of each build in turns); the peak private memory did not
(1,093 and 1,103 before, 1,104 and 1,116 MiB after).
The process does not grow with the restarts: in `5_1_village`, played a little each time, the working set was 407 MiB in
the first game, 471 in the ninth and 488 in the eightieth; whole loads one after another do the same (409 in the first
game, 517 in the sixteenth).

### 5.10 GPU time per pass on a weak chip (T04-156)

Measured on 2026-12-26 with the release profile, stills of 1920 x 1080 from the start of a level (`ss2-app --level ID
--screenshot`, `SS2_SHOT_TIMING=40`: the fastest tenth of 40 frames per pass, timestamp queries, the passes added up;
the outline shadows and the interface are not in it), Vulkan, an Intel UHD 770 (`SS2_GPU_POWER=low`, FXAA, no
multisampling, the settings a first start picks) and an RTX 4050 Laptop (`SS2_GPU_POWER=high`, 4x multisampling).
Old and new builds in turns, six rounds, while the machine did nothing else. Sum of the passes, ms:

| Level | Intel old, new (median of 6) | RTX old, new (fastest of 6) |
|---|---:|---:|
| `1_1_jungle` | 22.74, 21.36 | 1.98, 1.88 |
| `1_7_city_metropolis` | 17.88, 17.27 | 1.23, 1.25 |
| `2_1_swamp` | 16.16, 15.50 | 1.16, 1.11 |
| `2_2_deserted_base` | 19.44, 19.13 | 1.47, 1.42 |
| `1_6_inside_temple` | 13.64, 13.07 | 1.09, 1.09 |
| `5_1_village` | 15.06, 14.93 | 1.04, 1.01 |
| `6_3_snow_base` | 16.71, 16.66 | 1.16, 1.16 |
| `6_5_bossarena` | 15.84, 15.66 | 1.03, 1.03 |
| mean | 17.18, 16.70 (0.48 ms, 2.8 % less) | 1.27, 1.24 (0.03 ms, 2.1 % less) |

The RTX changes its clock between runs (the same build gives 1.0 or 3.0 ms a few minutes apart), so only the fastest
round of each build is compared there; the Intel rounds of one build lie within 1 % of each other when nothing else
runs (and within 3 % when a build runs beside them: those rounds were measured again). Where the milliseconds went
(`1_1_jungle`, Intel, old to new): the bloom 1.18 to 0.69 (its full-screen copy is gone), the weapon in hand 1.93 to
1.82, the world 14.82 to 14.19 (grass and models nearest first); FXAA, 4.4 ms, is what it was.

*What the render scale settles at on the Intel chip* (the game lowers it until the passes plus 4.5 ms of what is not
timed fit 16.7 ms; the scales 0.5, 0.6, 0.7, 0.85 and 1 measured with `SS2_SHOT_QUALITY=auto,render_scale=X`, the
scale where the sum meets 12.17 ms found between them): mean over the eight levels 0.868 old, 0.885 new; `1_1_jungle`
0.72 to 0.75, `1_7_city_metropolis` 0.81 to 0.84, `2_1_swamp` 0.90 to 0.93, `1_6_inside_temple` 1.0 either way.

*A busy fight* (`gpu_time_of_a_busy_fight`, `SS2_FIGHT_GPU=1`: `1_1_jungle`, a fight set up by the fight-frames test with
about 1,400 particles, 1920 x 1080, the fastest tenth of 12 frames, frames 80 to 220 averaged; the weapon in hand and the
bloom are not in it): Intel 23.44 to 23.21 ms, RTX (4x) 0.92 to 0.89 ms. Left out one kind at a time on the Intel chip
the particles cost 7.2 to 7.5 ms of the 23 (about 5 of them the texture reads of large soft quads that overlap; a
shader that returns a constant colour costs 2.2), grass 2.5 to 3.2, the ground 1.3 to 2.0.

*Where a frame goes on the Intel chip, `1_1_jungle` at full scale, by leaving one kind out* (ms of the total): grass
4.5, skinned models 4.5 (those more than 100 m away 2.8 of them, mostly cut-out foliage), layered ground 1.6, solid
walls 1.1, sky 0.9, particles 0.6, the weapon in hand's own passes 1.9 (reflection 0.5, normal-mapped 0.9), bloom 1.2
(0.6 of it the copy), FXAA 4.4 (0.9 if every pixel only copies, 1.5 with the five reads that find the edges, 2.9 on an
edge), the upscale 0.47 at any scale. A full-screen pass costs about 0.5 to 0.9 ms at 1080p: the chip is bound by
memory and by texture reads, and most things cost 3 to 8 ns a pixel.

*The processor* (the fight above, no read-back, the RTX): 1.2 to 1.8 ms to record and submit a frame; not changed.

*Not measured:* the game in play, an AMD chip, a phone, other views than a level's start.

### 5.11 The time of a frame that no pass timer counts (T04-159)

T04-151 found a windowed frame on the Intel UHD 770 that took 5.0 to 6.7 ms more than the sum of its timed passes, and
the render-scale controller added a flat 4.5 ms for it. Measured on 2026-12-26, release profile, 1920 x 1080, Vulkan,
no window (the owner's screen is not used), the Intel chip and the RTX 4050 Laptop:

*A timer round the whole frame.* `Renderer::gpu_frame_ms` is the GPU's time from the first command of the picture to
the last (two empty compute passes write the start and the end; the outline shadows, which are drawn in a pass of their
own before the picture, have a timer of their own and are counted as "outlines"). Intel, fastest tenth of 40 frames:

| What | Passes added up | First to last command | Left over |
|---|---:|---:|---:|
| `1_1_jungle` start, scale 1 | 18.60 | 18.75 | 0.15 |
| `2_1_swamp` start, scale 1 | 13.40 | 13.43 | 0.03 |
| the other four levels without glass, scale 1 | 14.5 to 17.0 | 0.02 to 0.12 more | 0.02 to 0.12 |
| `5_1_village` (water), scale 1 | 12.92 | 13.68 | 0.76 |
| `1_6_inside_temple` (glass), scale 1 | 11.87 | 12.14 | 0.27 |
| a fight, 24 enemies, shadows high, 1,500 particles | 26.65 | 26.66 | 0.01 (outlines 0.1 to 0.4) |

What is left over in the two levels with glass is the copy of the picture behind each glass surface (a copy is not a
pass and no timer sits in it); the crop passes and the passes that go on drawing after each glass surface were not timed
either and now are ("refraction", 0.53 ms in the village, 0.28 in the temple, at scale 1). At scale 0.7 the village
leaves 0.39 over, so the copy shrinks with the picture. Nothing else is left over: the clears, the changes of layout, the
upscale and the gamma pass are timed passes or cost nothing to speak of.

*The frames one after the other.* With the frames drawn without a window (so that nothing waits for a picture to be
shown), the same fight on the Intel chip: a frame every 30.06, 25.61, 25.89 and 24.16 ms (four runs of the fight) against
the GPU's own median of 29.88, 25.57, 25.80 and 24.13 ms: the renderer adds 0.03 to 0.2 ms by waiting or by gaps. The
only waits in the renderer are `finish_gpu_work` (the loading cover) and the read-back of a capture; the timer's
`collect` does not wait. The processor records a frame in 1.9 to 2.6 ms on the Intel chip and 1.3 to 1.6 on the RTX, far
below the GPU's time.

*So the 3 to 7 ms are not in the renderer.* Between the first and the last command the GPU leaves over 0.0 to 0.8 ms, and
the frames follow each other at the GPU's own time. What T04-151 saw in the window is the present, the window system's
own drawing and the processor's work between two frames; none of it can be timed without a window, and the owner's
screen is not used to look at it. 4.3 of the 4.5 ms stay as a flat number for that (`WINDOW_MS`); the part the GPU
leaves over is now measured instead of guessed.

*What the controller takes* (`gpu_scale::controller_input`): the GPU's frame from first to last command (never less than
the sum of the passes) plus `WINDOW_MS`, 4.3, instead of the passes plus 4.5. Where the scale settles on the Intel chip
(the same sweep as 5.10, the scale where the controller's number meets 16.67 ms), mean over the eight levels: 0.885 with
the passes plus 4.5, 0.883 with the frame plus 4.3. `1_1_jungle` 0.755 to 0.758, `1_7_city_metropolis` 0.836 to 0.844,
`2_1_swamp` 0.934 to 0.943, `2_2_deserted_base` 0.802 to 0.807, `6_3_snow_base` 0.881 to 0.886, `6_5_bossarena` 0.886 to
0.894, `1_6_inside_temple` 1.0 either way, `5_1_village` 0.985 to 0.929 (the copies behind the water, which the passes
did not count). With shadows in view the frame is up to 0.9 ms longer than the passes at the first frame and the scale
follows.

*The outline shadows* (`gpu_time_of_a_busy_fight`, `SS2_FIGHT_ENEMIES=3|24`, shadows high, three rounds, old and new in
turns): the pass costs 0.10 to 0.11 ms on the Intel chip (0.05 at medium; 0.86 ms in the first frame, when the picture is
made) and 0.05 to 0.09 ms on the RTX. The picture they are drawn into was always 8 tiles by 8 (4,096 pixels a side at
high, 64 MB, cleared and stored every frame); up to four shadows now use a picture of 2 by 2 tiles (the full one for
more, both kept: a 16th more memory when both have been needed). Three shadows: Intel 0.10 to 0.09 ms, RTX 0.05 to 0.08
before, 0.01 to 0.04 after (the RTX's clock moves between runs, so only the order is certain); 24 shadows (the full
picture either way): Intel 0.11 to 0.10. So the clearing and storing of a large picture costs the Intel chip next to
nothing; what is saved is memory while a few shadows are in view, and a few hundredths of a millisecond.

*Not measured:* the present, the compositor and the display's sync (window only); the game in play; an AMD chip.

### 5.12 Graphics memory in a level (T04-157)

What a level takes on the graphics card, at every tier, measured with the `vram` tool (`docs/SCENARIOS.md`; a test executable of `ss2-app` that
enters levels without a window; the allocator's own report, `Renderer::gpu_memory`, split by label; `SS2_VRAM=levels`). Measured on 2026-12-26
with the release profile, Windows 11, NVIDIA GeForce RTX 4050 Laptop GPU (6 GiB; Intel UHD Graphics 770 not used), every level one after the other
through the loading screen, two seconds of play in each with every weapon and no damage, the settings of the tier (Low: Quarter textures,
render scale 0.7, no anti-aliasing, no bloom; Medium: Half, 0.85, FXAA, bloom; High: Full, 1.0, 4x, bloom; Ultra: Full, 1.0, 4x, 16x anisotropy),
dynamic resolution off. "Before" is `main` at the claim; "now" the T04-157 branch. MiB; one run each, so a figure moves by a few MiB.

**Per level, 1920 x 1080, all 58 levels** (settled: after 30 frames in the level; the most while it loaded in brackets):

| Tier | Before: mean, heaviest | Now: mean, heaviest | Textures now: mean, heaviest | Most while loading, now | The driver's count of the process, heaviest now |
|---|---|---|---|---|---|
| Low | 358, 477 | 162, 215 | 21, 32 | 218 | 270 |
| Medium | 382, 501 | 216, 284 | 59, 84 | 287 | 338 |
| High | 471, 598 | 452, 588 | 211, 290 | 576 | 653 |
| Ultra | 503, 646 | 503, 646 | 211, 290 | 649 | 689 |

(The Ultra row is from the pass made before the weapon's depth and the targets' release; with them the ten heaviest levels at Ultra
settle at 572 mean and 637 heaviest.) **At 3840 x 2160, the ten heaviest levels** (heaviest in brackets): Low 551 before,
288 now (the driver's count 366); Medium 636, 400 (528); High 954, 950 (1037); Ultra 1002, 998 (1071). The render targets are most of the
difference between the sizes: 140 at 1920 x 1080 with four samples, 500 at 3840 x 2160.

**The ten heaviest levels at High, 1920 x 1080, now** (settled; textures, meshes, render targets, interface pictures, the rest):

| Level | Settled | Textures | Meshes | Targets | Interface | Rest |
|---|---|---|---|---|---|---|
| `7_7_mental` | 588 | 289 | 28 | 143 | 91 | 36 |
| `5_1_village` | 580 | 290 | 24 | 144 | 91 | 30 |
| `1_7_city_metropolis` | 545 | 283 | 27 | 130 | 91 | 14 |
| `1_4_approachingcity` | 532 | 273 | 28 | 130 | 91 | 10 |
| `5_2_seasidetownapproaching` | 525 | 273 | 23 | 114 | 91 | 24 |
| `6_2_military_base` | 520 | 258 | 26 | 142 | 91 | 2 |
| `1_6_inside_temple` | 512 | 254 | 23 | 140 | 91 | 4 |
| `7_6_city_part_iii` | 509 | 277 | 28 | 107 | 91 | 6 |
| `1_5_city_suburbs` | 509 | 250 | 21 | 140 | 91 | 6 |
| `6_1_compound` | 508 | 250 | 26 | 139 | 91 | 2 |

**Old and new level at once?** No: the level's textures are dropped from the card before the next level's are sent (`TextureUpload::begin`
clears the world), so the most the card holds while loading is no more than when the level has settled (576 against 588 at High). What the
menu keeps of the previous level is the next point.

**The main memory at the same moments.** The process takes 1.0 to 1.7 GiB of private bytes in a level (working set up to about 600 MiB at High) and 340 MiB
of working set in the menu; most of the private bytes is the graphics driver's own, and the driver's count of what the process holds on the card is a tenth
above the allocator's. What the game keeps in main memory that the card has as well is the interface's pictures (91 MiB on the card in every
level, the same again in main memory: `Renderer::create_image` keeps the pixels so that a rebuilt device can send them again). Not measured:
which part of the private bytes is the driver's and which the game's.

**What was wasted, and what was done about it** (the sizes at 1920 x 1080 with four samples):

| What | Size | Done |
|---|---|---|
| The texture size option sent every level of every texture and only told the sampler to skip the top ones | Medium 157, Low 196 of 211 MiB of textures (mean level) | the top levels are not sent; the picture is the same to the byte at Low, High and Ultra and within 0.3 of 255 on average at Medium (stills below) |
| The depth, multisampled colour, bloom and refraction pictures of the last level stayed in the menu | 110 MiB (500 at 3840 x 2160) | given back with the level |
| A depth target of its own for the weapon | 32 MiB (127 at 3840 x 2160) | the weapon draws into the world's depth in a level without lens flares (they read it after the weapon) |
| The interface's pictures: 176 images, uploaded uncompressed (the menu's 50, the HUD's and the rest) | 91 MiB in every level, 62 of them still in the menu after a level | not changed: compressing them changes the picture, and what a level may free of them was not measured |
| The outline atlas for shadows, made at the largest size (64 tiles) when the first outline is drawn | 16 MiB in nearly every level | not changed: a smaller atlas changes the coordinates the shadows read |
| The mip chain of textures the card draws small | not measured | not changed |
| `mips_to_skip` of `ss2_render_api::texture_sampling` (leave a texture alone below 64 pixels) is not what the renderer does: it skips the same number of levels from every texture | not measured | not changed: it is the behaviour of the old clamp |

**Does the picture stay the same?** Ten levels (`1_1_jungle`, `1_4_approachingcity`, `1_6_inside_temple`, `2_2_deserted_base`,
`3_1_chifang_suburbs`, `5_1_village`, `5_6_skyislands`, `6_2_military_base`, `7_7_mental`, `dm_dockingbay`), 1280 x 720, the player standing
still for two seconds, the app's own screenshot, at each tier, the new build against the same build with `SS2_KEEP_TOP_LEVELS=1` (the old way:
all levels kept, the sampler skips them, a depth target of its own for the weapon). **High, Ultra and Low: all thirty pictures are the same to the
byte.** **Medium is the same to the byte with the anisotropy at 1 (ten of ten), and not with the tier's 4x**: the mean difference is 0.05 to 0.29
of 255, 9 to 22 % of the pixels differ at all (by a few steps of one channel), and 0.001 to 0.38 % differ by more than 16 of 255
(largest: `5_6_skyislands` 0.38 %, the weapon's edges; `6_2_military_base` 0.20 %, `2_2_deserted_base` 0.14 %). The cause is the graphics card's own
anisotropic filter, which takes its samples a little differently from a texture that has no level above the one it starts at than from one
that has the level and is told not to read it; it does not show with one sample per axis, which is what the Low tier asks. Medium
is what a laptop's built-in graphics starts on, and keeping the picture of the old way to the byte would mean keeping the memory that the
option now gives back (`SS2_KEEP_TOP_LEVELS=1` does that). Two kinds of texture were never cut by the old clamp, because they are not read through the
world's sampler: lens flares and glows (and the particles and the beams drawn like them) and cube maps. They are not cut now either
(`Renderer::create_texture_whole`; a cube map is known by what it is); kept whole they cost, against all of them cut, 6.5 MiB in a mean level and 13.7 at the most at Low
and 5.4 and 11.1 at Medium (all 58 levels at 1920 x 1080, both ways), under the 20 MiB at which they would be cut. Before this, the same stills at Low differed from the old way by 0.006 to 0.46 of 255 and at
Medium by 0.05 to 0.40, mostly in the weapon (a reflection's cube map was cut) and the glow of lamps.

**A card of 1 GiB and one of 512 MiB, seen from the 6 GiB card** (`SS2_VIDEO_MEMORY_MIB`, the ten heaviest levels, the same rules the game
applies to a card of that size): 1 GiB at 3840 x 2160 and High: the game lowers four samples to two and the heaviest level settles at 746 (the
driver's count 846); 1 GiB at 1920 x 1080 and High: 589 (655), as with the whole card; 2 GiB at 3840 x 2160 and High: 950 (1037), as with
the whole card; 512 MiB at 1920 x 1080 and Medium: 279 (332); 512 MiB at 3840 x 2160 and Low: 267 (334). High with the texture size at Half:
373 (460) at 1920 x 1080, 734 (781) at 3840 x 2160. (These five were measured before the glows', flares', particles' and beams' textures were kept whole: at Low and Medium they are up to
14 and 11 MiB more, at 4K 7 more at Low.)

### 5.13 Main memory of the process (T03-110)

What the game holds in main memory, measured with the `vram` tool in its `memory` mode (`docs/SCENARIOS.md`; a test executable of `ss2-app`, no
window, headless sound, the real loader, the real card; PowerShell reads the process's working set and private bytes every 100 ms). **Private
bytes** (the commit charge: heap, stacks and the graphics driver's own memory) decide whether a computer has room; the **working set** is what
is in RAM now. Measured on 2026-12-26 with the release profile, Windows 11, 24 GB, NVIDIA GeForce RTX 4050 Laptop GPU, 1920 x 1080, the settings
of the tier; "settled" is two seconds into the level. MiB. A computer with 4 GB cannot be tried here (the tool does not fill the real memory on
purpose); what follows is what the game holds, and what a 4 GB computer has left is arithmetic on it.

**Before** (all 58 levels in one run, High, the first version of the tool): the menu 179 to 229 working set, 326 to 351 private. A level: settled
732 working set on average, 824 at most; 1,425 private on average, 1,617 at most; the most while loading 758 and 887 (`7_7_mental`, `7_6_city_part_iii`,
`6_4_alliance_headquarters`, `6_2_military_base`, `dm_dockingbay` are the five heaviest). Low (22 levels): 592 and 821. Back in the menu after a
level: 390 to 620 working set, 900 to 1,150 private (pages that stay with the process but are not touched: after the working set is emptied, two
seconds of play bring back 51 to 60 MiB, 250 on an integrated chip whose memory is the card's).

**Where it goes** (a level at High, settled, working set): the menu and the program 140 to 230; the level's own data 71 on average and 168 at most
(`Levels::load` by itself: textures 40, the world file 10, meshes, collision and the rest 7, then it is gone again to within 5 MiB: nothing
stays when it is dropped); the sounds of the level 62 on average, 97 at most (decoded and kept as 32-bit floats then, with 16 bits and half of it since T06-075; `BankStats`); the pictures of
the interface 91, **a copy the renderer kept of every picture it was given for a device that is rebuilt**; the rest is the heap that was
needed at the high-water mark and the graphics driver (private bytes minus working set is 650 to 700 at High and 250 at Low: what the driver
and the allocator hold that is not touched). The load's peak is not above the settled figure by more than 15 %: reading 360 to 460, sending to the card up to
the peak; the decoded textures of a level are about 40 MiB (BC compressed), so the many load threads do not pile up a spike (bounded by the
window of 24 steps and 6 threads, and measured, so no cut). After 15 level changes in one run (five levels three times, High): settled working set
500 to 584 in the first round, 632 to 667 in the second, 661 to 719 in the third; private 1,186 to 1,544. It grows in the first revisit and then by 0 to 50 a
round; not found to be a leak (a level read and dropped by itself returns to its start), put down to the allocator's and the driver's
high-water marks.

**What was cut** (the one thing the numbers named): the renderer kept a copy of the pixels of each interface picture (menus, fonts, the HUD, the loading
pictures: 91 MiB at any tier) to fill a new device. Now these pictures are made by name (`Renderer::create_image_named`), the renderer keeps no
pixels, and when a device is rebuilt it reads them again from the install (`Renderer::set_image_reloader`; a few tens of milliseconds a picture,
once, in the rare case of a lost device; a picture that cannot be read again is left out, transparent). Pictures drawn by the program (touch
art, a movie's frames, the model on the loading screen) keep theirs. `SS2_KEEP_IMAGE_PIXELS=1` brings the old way back. Same executable, same
20 levels (every third), one run each, one after the other:

| 1920 x 1080 | Menu: working set / private | Settled: working set, mean / heaviest | Settled: private, mean / heaviest | Most while loading: working set, mean / heaviest | Load time, mean |
|---|---|---|---|---|---|
| High, kept | 229 / 351 | 761 / 844 | 1,471 / 1,578 | 775 / 843 | 2,386 ms |
| High, now | 139 / 285 | 590 / 662 | 1,299 / 1,414 | 609 / 703 | 2,334 ms |
| Low, kept | 179 / 325 | 694 / 756 | 937 / 995 | 698 / 777 | 2,236 ms |
| Low, now | 140 / 287 | 544 / 595 | 795 / 850 | 540 / 611 | 2,193 ms |

That is 150 to 170 MiB less in a level (more than the 91 MiB of the copies themselves, because the copy was made by cloning and left holes in
the heap), 66 to 90 less in the menu, and loading takes as long (the two differ by 2 %, inside what a run varies by). The picture is the same: the
unit test of the renderer draws the named pictures, destroys the device and draws them again.

**What not done, and the next largest:** (the sounds' 62 MiB, 97 at most, were 32-bit floats; T06-075 holds them with 16 bits, without
changing one of them.) The textures of a level are cut on the card by the
texture size (T04-157), but the top levels are still read and held on the CPU until they are sent: 40 MiB on average, of which 30 are never used at Low
(not cut: they are not what sets the peak). **On a computer with 4 GB:** Windows takes 1.5 to 2.2 GB, which leaves 1.8 to 2.5 GB. At Low a level takes 0.8 GB
private on this machine (0.55 of it in RAM), at High 1.3 (0.6), the heaviest 1.4, so High and Low fit, with the browser closed; on an integrated
chip the card's textures come out of the same memory (at Low 162 MiB, at High 453 on top). Not measured: a real 4 GB computer, an integrated chip over a whole
walk (two levels only, Medium: working set 640 and 900, private 900 and 1,200), a game of four in co-op (the host holds the same level plus three more
bodies and their weapons; no measurement here), a phone.

**When Android says memory is short (T03-138):** the platform delivers `LifecycleEvent::LowMemory` and the app gives back the pictures the loading screen keeps between levels, once in ten seconds, with one log line (`low memory: gave back ...`). In `7_7_mental` at High that was 5.16 MiB on the card, which the card's allocator kept reserved, and the process's own memory did not fall; `SS2_VRAM=memory SS2_VRAM_LOWMEM=1` prints it. What else was looked at and why it stays is in `crates/ss2-app/src/low_memory.rs`.

**When memory is short:** a large allocation that fails ends the game without a word (the allocator's answer is an abort, which neither the panic
hook nor the crash report sees, and a window has no console to print on). Nothing here fills the memory to
see it. A line that says so before a level was tried and left out: Windows tells how much memory is free only through `unsafe`, a new dependency
or another program, and a game that starts PowerShell at every start is what virus scanners look for.

### 5.14 The sound mixer's block (T06-074, T06-076)

`cargo test --release -p ss2-audio --test mixer cost -- --ignored --nocapture` renders blocks of 512 frames at 44.1 kHz, looping mono sines, one
thread, release, i5-12450HX (the owner's PC, other work running; three runs each, microseconds of one block, 32 voices). It prints a line for each
kind of read; none is a game scene, and nothing was measured on a phone, where the mixer has a thread of its own and the saving is battery.

| Read | Before T06-076 | After |
|---|---|---|
| copied (44.1 kHz at pitch 1) | 8 to 13 | 8 to 9 |
| straight line (44.1 kHz at 1.01) | 53 to 54 | 55 to 65 (noise: the code is unchanged) |
| filter, 22.05 kHz at 1.01 (a new place of the kernel each frame) | 475 to 487 | 262 to 302 |
| filter, 22.05 kHz at 1 (two places, no blending) | 307 to 311 | 186 to 228 |

The filter's sum is put together in another order (rounding only: the largest difference is 2.4e-7 on full-scale noise). It is still about five
times the straight line, which is the 48 taps of each frame; what is left to try is fewer taps (a sound change) or a wider register (a
target feature, which a build for all phones cannot assume).

## 6. Regression policy

1. **Micro-benchmarks (in force):** a change making a tracked benchmark more than 10 % slower on one machine
   needs one sentence in the PR (`docs/CODING_STANDARDS.md`). Review enforces it; CI does not time.
2. **Scene runs (PROPOSED):** baseline is the median of the last five accepted runs of the scene on the same
   reference machine. Warn at +5 % p50, or +10 % in 1 % low or memory. Alert at +10 % p50, or any breach of a
   number in §3 or §4 once it is not TBD. Two alerts in a row open an issue.
3. **Load time (PROPOSED):** warn at +20 %.
4. **Who is told:** the subsystem owner in `.github/CODEOWNERS` and the performance owner (`docs/PC_1_0_CHECKLIST.md`
   §9; TBD). Until automation exists, whoever ran the scene files the issue and tags both.
5. **Filing:** `.github/ISSUE_TEMPLATE/bug.md` (no performance template exists). Title
   `Perf: <scene> <tier> <metric> +<n> % vs <baseline commit>`. Body: commit range, scene, machine record, run
   count, histogram as text or CSV, suspected subsystem. Labels per `docs/TRIAGE.md` §2 plus `track:T12`; a
   maintainer creates a `perf` label.
6. **Severity** (`docs/TRIAGE.md` §3): a load-time miss is S3 (the TRIAGE example). A Mid 60 fps breach on the
   1.0 scene set is S2 (PROPOSED), since it blocks M8. Memory exhaustion as a crash uses the crash template, S1.
7. **Triage:** `docs/TRIAGE.md` §4 and §7 (a regression needing design work becomes a task).
8. **Budgets move only by PR to this file, with measurements** (`docs/PC_1_0_CHECKLIST.md` §2).
9. **No automated alert yet.** GitHub Actions cannot start jobs (billing; `AGENTS.md` §1c); the scheduled
   workflows are audit, portability and claims (`docs/TESTING.md` §5). Runs happen on a local or contributor
   machine until the data-gated runner (T12-002) and then T12-004 automation exist.

## 7. Phase 2: mobile

No mobile numbers here: memory T12-005, thermal and sustained runs T12-019, device tiers T12-006, Android
frame pacing T03-022. All start after M8 (`docs/roadmap/README.md`).

## 8. Gaps and open questions

1. Sim share of a tick (the rate is 60 Hz, T01-089).
2. Original frame times, load times and memory are not in the repository (T01-038 would give frame times).
3. Per-world maxima for entities, renderables and draw calls: only totals exist. The census scripts in
   `tools/re/` print counts that are not committed. The dense-interior scene (S4) needs a numbers-only table.
4. Install size: design spec about 3.5 GB; the inventory archive table sums to 3,012 MB. One is wrong.
5. No physical machine is assigned to any tier; owner and location TBD.
6. GPU budgets and the frame-time split need T04-019 and T11-011.
7. Working-set and load budgets depend on T02-011 (cache) and the streaming follow-ups of T02-021 (§5.9).
8. The performance owner (`docs/PC_1_0_CHECKLIST.md` §9) is not named.
9. Storage of results and alert delivery: T12-002 and T12-004.
10. Linux and macOS have no reference machines or scene runs. Windows is the primary platform
    (`docs/DEV_TOOLS.md` §4).
11. The original game's minimum hardware is not in the repository.
