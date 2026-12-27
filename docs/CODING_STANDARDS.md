# Coding standards

## Unsafe

`unsafe_code = "deny"` is set for the whole workspace. A crate that genuinely needs `unsafe` must (1) isolate it in one small module with `#![allow(unsafe_code)]` *only there*, (2) document the invariants in a `// SAFETY:` comment at every block, (3) have tests (and Miri where practical), and (4) be approved in review by the crate owner and a second maintainer. Parsers of untrusted data should not need `unsafe`.

## Errors

- Library code returns `ss2_core::Result<T>` / `ss2_core::Error` (or a crate-specific `thiserror` enum that converts into it).
- **Never panic on bad input.** Malformed game files, packets and settings produce errors, not panics. `unwrap`/`expect` are for invariants that cannot be violated by input, with a message saying why.
- Add context (`Error::io(path, source)`, `Error::invalid("what", "detail")`) instead of bare messages.

## Logging

Use `tracing` (`info!`, `warn!`, …) with the crate name as the target. Binaries call `ss2_core::logging::init_logging("info")`; users override with `SS2_LOG`, e.g. `SS2_LOG=ss2_vfs=debug`. No `println!` in libraries.

## Naming and layout

- Crates are `ss2-*`; modules and files are `snake_case`; one clear responsibility per file.
- Public items are documented. Tests live next to the code (`#[cfg(test)]`) or in `tests/`.
- A test that drives the app lets time pass. `ss2_platform_api::run_script` gives every frame a delta of 1/60 s (also the first frame of each call; until T12-024 it was zero, so a test that called it once per frame played a world that stood still). Pass many frames in one call or use `run_frames(app, n)`; to see what the app does on a window's very first frame use `run_script_from_start`. Where a test needs a frame of another length (a loading stall, a zero step), call `app.frame(&FrameInfo { .. })` itself. A test that claims "nothing moves" (paused, behind a menu) must also show that something moves when it is not paused.
- Keep GPU/window/OS types out of headless crates (`ss2-ui`, `ss2-core`, parsers, simulation).

## Performance

Hot paths (anything a frame or a tick runs many times) get a micro-benchmark in `crates/ss2-bench`; budgets, how to run and compare benchmarks, and the regression policy are in [`PERF_BUDGETS.md`](PERF_BUDGETS.md). Do not optimize without a measurement, and do not merge a change that makes a tracked benchmark more than 10 % slower without saying why.

## Sim-safe

`ss2-sim`, `ss2-physics` and `ss2-net` (and movement code in `ss2-game` that feeds prediction) must behave identically on every machine and every run, because the server and clients re-run the same movement code and compare results.

- **No `HashMap` / `HashSet`** (iteration order varies between runs). Use `BTreeMap`/`BTreeSet` or a `Vec` with a stable order. Enforced by `disallowed-types` in each crate's `clippy.toml`.
- **No wall-clock time** (`Instant`, `SystemTime`). Time is the simulation tick counter. Enforced the same way.
- No dependence on thread scheduling order: parallel work must produce the same result regardless of which thread finishes first.
- No platform-dependent math in the prediction path: avoid `f32` intrinsics whose results differ across CPUs/compilers; prefer the same operation order everywhere and test x86_64 against aarch64 (`crates/ss2-physics/tests/same_everywhere.rs`, T07-026).
- No randomness except from a seeded generator that is part of the replicated state.

If you must break a rule, add a local `#[allow(clippy::disallowed_types)]` with a comment explaining why it cannot affect simulation results, and say so in the PR.
