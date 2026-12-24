# T12 — QA, Performance, Packaging & Release

PC first. Mobile budgets/devices/packaging are Phase 2.

- [x] **T12-001** · Test strategy doc: unit / synthetic-fixture / data-gated / golden-image / golden-audio / sim-scenario / netsim / soak / fuzz layers; what runs on PR vs nightly · `S` · `P0`
- [x] **T12-002** · Data-gated CI design: self-hosted runner(s) operated by contributors with legal copies; data never leaves the machine; results only (pass/fail/coverage); trust model for fork PRs · `M` · `P0`
- [x] **T12-003** · Parity checklist template per level/weapon/enemy; signed off in the PR that completes the task; evidence stored as text/CSV, not game assets · `S` · `P1` · 🟢
- [x] **T12-004** · PC performance budgets (frame ms, draw calls, memory, load time) on 2–3 reference PCs (low/mid/high); automated perf runs on fixed scenes, regression alerts · `M` · `P1`
- [x] **T12-007** · Nightly fuzz + sanitizer jobs: `fuzz/` (8 targets) and `.github/workflows/nightly.yml` (fuzz and Miri jobs; `docs/FUZZING.md`). ASan/UBSan have no `unsafe` of ours to check (`unsafe_code` is denied); the workflow has not run in CI yet · `M` · `P1`
- [x] **T12-008** · Nightly/release artifacts for Windows/Linux/macOS; reproducible builds; checksums; changelog: nightly schedule, `scripts/dist-flags.sh`, deterministic archives (`scripts/make_archive.py`), `scripts/repro-check.sh` and a `reproducible` job, checksum verification (`docs/RELEASING.md` section 6); verified on Windows only · `M` · `P1`
- [ ] **T12-008b** · Verify reproducibility on Linux and macOS (and from a checkout in another folder for `ss2-app`), and make the `reproducible` job also compare the archives and `ss2-app`; needs Actions or a Linux and a macOS machine · `S` · `P1` · *Narrowed 2026-12-22: left: macOS, `ss2-app`, the archives and another folder; the `reproducible` job builds `ss2-server` on Linux and Windows.*
- [x] **T12-009** · PC packaging & distribution: GitHub Releases, Windows zip/installer, AppImage/Flatpak, macOS `.app`; no game assets in any package · `M` · `P2`
- [x] **T12-010** · Compliance: license audit/SBOM per release, clean-room audit log (RE spec ↔ implementer), DCO check · `M` · `P1`
- [x] **T12-011** · Playtest program: build channels, structured feedback form (no telemetry by default), crash-report triage · `M` · `P2`
- [x] **T12-012** · Accessibility review (input remap, subtitles, contrast, motion) · `S` · `P2`
- [x] **T12-013** · Localization QA pass (text overflow, fonts) · `S` · `P3`
- [x] **T12-014** · User docs: "Install & point to your data", FAQ, troubleshooting, supported game versions (Steam/GOG/retail, patch level) · `M` · `P1` · 🟢
- [x] **T12-015** · Bug triage process, severity definitions, issue templates (crash, desync, visual parity, gameplay parity) · `S` · `P1` · 🟢
- [ ] **T12-016** · Soak test farm: nightly long co-op bot sessions on a dedicated server; leak/desync detectors · `L` · `P2`
- [x] **T12-017** · PC 1.0 release checklist & go/no-go criteria (perf, parity, crash-free %, legal) · `S` · `P2`

## PHASE 2 — Android & other platforms
- [ ] **T12-005** · Mobile memory budgets (4 GB-class devices): per-subsystem caps, texture streaming limits, OOM recovery tests · `M` · `PHASE 2`
- [ ] **T12-006** · Android device matrix: tiers (low/mid/high; Adreno/Mali/PowerVR), Vulkan vs GLES, OS versions; community device-lab process · `M` · `PHASE 2`
- [ ] **T12-018** · Android distribution: signed APK/AAB, F-Droid/Play policy review (user-supplied data), update channel · `M` · `PHASE 2`
- [ ] **T12-019** · Mobile perf budgets & thermal test protocol (sustained 20-minute runs) · `M` · `PHASE 2`
- [ ] **T12-020** · Cross-play test matrix PC ↔ Android (protocol versions, latency profiles) · `M` · `PHASE 2`
- [ ] **T12-021** · Light, sound and frame time against the running original, by its own demo playback: nobody has compared them · `M` · `P2` · See also T06-033, T06-040, T12-004 · *How:* `docs/ORACLE_HARNESS.md` starts the original on `Demo_0001` to `Demo_0003` without a player; `ss2-app --demo-view <dem> --at <s,...> --screenshot out.png` draws the same moments from the same eyes; record the sound through the system's loopback device and compare levels and starts, not samples; compare frame time at one size, in one scene, with nothing else running. The pictures and recordings stay out of the repository. *Tried 2026-12-23 and blocked:* the original stops one second after `Steam initialize`; it needs a Steam client logged in to an account that owns the game.
- [x] **T12-022** · The Windows package starts on a PC without the Visual C++ package · `S` · `P1` · *Delivered 2026-12-24:* the programs needed `vcruntime140.dll`, which is not a part of Windows (every machine that builds or tests has it, so nothing showed it); a release build now has Microsoft's C runtime inside (`scripts/dist-flags.sh`) and the release job stops if a packaged program names one of its files. *Not checked:* a start on a PC that never had the package; a plain `cargo build --release` still needs it.
