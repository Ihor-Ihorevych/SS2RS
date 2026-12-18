# T05 — Shaders (`ss2-shaderxlat` and material shader library)

Context: the install ships `Bin/GPU-Programs.asm` (≈83 KB, D3D9-era vertex/pixel shader assembly) and
`Bin/Shaders.module`; materials (`.mtr`, `.mdl`) reference `Bin/Shaders.module`. Two ways to get
the same look in WGSL: **translate** the original assembly, or **re-write** shader families by hand
from the behavior spec. The spike T05-006 chooses (likely: translate for coverage + hand-tune hot ones).

- [ ] **T05-001** · Parser for D3D9 shader assembly (`vs_1_1/2_0/3_0`, `ps_1_x/2_0/3_0`) → typed AST/IR; declarations, defs, modifiers, swizzles, write masks, predicates, loops/if · `L` · `P0` · 🟢-ish · Deps: T01-020 for samples
- [ ] **T05-002** · IR → `naga` IR → WGSL/SPIR-V emitter; scalar/vector ops, saturate, source modifiers, dst masks · `L` · `P0` · Deps: T05-001
- [ ] **T05-003** · Register/constant model: `c#`, `i#`, `b#`, sampler `s#`, `v#`/`t#`/`o#` semantics → stable binding layout (bind groups, UBO std140-compatible, push consts avoided on GLES) · `M` · `P0`
- [ ] **T05-004** · Instruction coverage matrix & tests (texld/texldp/dp3/dp4/mad/lrp/cmp/exp/log/pow/rcp/rsq/sincos/nrm/…); CPU reference interpreter for the IR · `L` · `P0` · 🟢
- [x] **T05-005** · Understand/describe shader module composition: how `.mtr` params choose program + permutation; build `ShaderLibrary` index (spec T01-020 → code) · `M` · `P0` · *Delivered: `docs/re/shaders.md` records fragment order, argument gates and pixel-program selection for all eight material classes, including the terrain passes at each shader tier. `ss2_shaderxlat::ShaderLibrary` indexes user-supplied program text by exact label, family and stage in source order and distinguishes headers, fragments and empty stubs. Seven focused tests passed. Independent local checks found 125 labels in the base archive and 128 in the patched archive and installed file, including the single empty stub. Material selection evidence is static.*
- [ ] **T05-006** · **SPIKE**: translate vs hand-write per shader family; measure parity and mobile cost; RFC with recommendation · `M` · `P0`
- [ ] **T05-007** · Numerical validation: render a probe quad with CPU-interpreted vs GPU-executed shader across a parameter grid, max error report · `M` · `P1` · Deps: T05-002/004
- [ ] **T05-008** · Pipeline/shader cache keyed by (shader id, permutation, target features); precompile on first run with progress (avoids hitching on PC too) · `M` · `P1`
- [ ] **T05-009** · Cross-backend validation: naga output through Vulkan/Metal/DX12 validators in CI (GLES added in Phase 2); limits report (samplers per stage, UBO size) · `M` · `P1`
- [ ] **T05-010** · Fixed-function-era behavior emulation (alpha test, fog, texture stage states) when materials depend on it · `M` · `P1`
- [ ] **T05-011** · Hand-written WGSL "base library": unlit, lit-lightmapped, skinned-lit, additive particle, water, sky, glass, decal, post effects — as per T05-006 outcome · `XL` → split by family · `P0` · *Split (2026-12-18): the dynamic shadow family is T05-100 and T05-101; the other families stay open here.*
- [ ] **T05-012** · Mobile variants: reduced-precision, fewer lights/taps, no dynamic branching hot spots · `L` · `PHASE 2`
- [ ] **T05-013** · Shader debug tooling: disassembly viewer, permutation explorer, overdraw/heat views (viewer in T11-006) · `M` · `P2`
- [ ] **T05-014** · Documentation: "how SS2 materials map to our shaders" for artists/modders · `S` · `P2` · 🟢
- [~] **T05-100** [INPRG @Ihor-Ihorevych/agent · branch `T05-100-dynamic-blob-shadows-the` · 2026-12-18] · Dynamic blob shadows, the engine's default shadow quality (`ren_iDynamicShadowQuality` 1, split off T05-011 and T04-011): a soft dark disc on the ground under each moving thing, as the original draws it (a ray along the main light's direction from the model's box centre, the disc as large as the box's mean width, darkening the ground by the average light, fading with height above it, skipped below a screen-size cutoff); the pass in `ss2-render` (a `BlobShadow` list in the scene boundary, RFC 0013 amendment) and the app feeding it the living and dead puppets (the player's body, enemies, characters, animals) · `M` · `P1` · Deps: T04-040
- [ ] **T05-101** · Blob shadows of the other things that cast one (follow-up to T05-100): weapon pickups, debris, props and static models whose shadow setting is "dynamic" (`EntityShadowType` 2, 1,161 models in the install), projectiles that ask for one; and the `shadows` quality setting (off draws none) read by the pass · `S` · `P2` · Deps: T05-100
