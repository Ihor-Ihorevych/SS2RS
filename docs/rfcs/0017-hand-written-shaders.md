# RFC 0017: Hand-written shader families, no translator

- **Number:** 0017
- **Authors:** @romanzhykhor/agent
- **Status:** proposed
- **Approvers:** the owners of `ss2-render` and `ss2-shaderxlat` **plus one** other maintainer
- **Review SLA:** 3 working days after "in review"
- **Roadmap tasks:** T05-006

## Summary

The renderer's shaders are our own WGSL, written by hand from the behaviour spec `docs/re/shaders.md` (T05-011).
Nothing translates the original's Direct3D 9 assembly (`GPU-Programs.asm`), at build time or at run time. This RFC
records the choice that was made by doing it.

## Motivation

The design spec left both ways open (`ss2-shaderxlat`: translate, or hand-written replacements, to be decided by the
spike T05-006). Several open rows still assume a translator.

## Detailed design

- The material classes are drawn by WGSL files in `crates/ss2-render/src`: `world.wgsl` (static and skinned
  meshes, unlit and lightmapped, shade layers, blend layers, fog, fades), `world/layered.wgsl`, `world/passes.wgsl`,
  `world/water.wgsl`, `world/refraction.wgsl`, `world/outlines.wgsl`, `world/crumbs.wgsl`, `particles.wgsl`,
  `flares.wgsl`, `bloom.wgsl`, `gamma.wgsl`, `fxaa.wgsl` (ours, not the original's), `shader.wgsl` (2D) and
  `debug_lines.wgsl`. About 2,100 lines in all.
- A difference from the original is mended in the WGSL, after reading the behaviour and writing it into `docs/re/`.
  The program text of the game is never copied, transliterated or shipped.
- `ss2-shaderxlat` keeps only the `ShaderLibrary` index (T05-005).

### What it covers, and what is not measured

- **Coverage:** the families of `docs/re/shaders.md` that the levels' materials ask for. Where a family or a
  permutation is a stand-in, the row or the `docs/re/` page that added it says so; there is no single list, and no
  automatic comparison of every material against the original.
- **Parity:** not measured. No level checklist of `docs/PARITY.md` is complete, and there are no reference pictures
  of the original to compare by pixel.
- **Cost:** `docs/PERF_BUDGETS.md` has **no measured GPU time and no shader cost**: GPU time per frame is TBD
  (section 3.1). The renderer can time its passes (`r_gpu_times`, `docs/FRAME_TIMING.md`), but no reference tier was
  run.
- **Mobile cost:** not measured; `docs/PERF_BUDGETS.md` section 7 has no mobile numbers. Mobile variants are
  T05-012.

### What the choice costs

- Each new look is read, specified and written by hand, and checked by eye. A permutation nobody noticed is missing
  without any error.
- In exchange there is no parser, intermediate form, register model or CPU interpreter to build and maintain, the
  shaders are readable, one source serves every `wgpu` backend, and no original program is processed.

## Alternatives considered

- **Translate the assembly to `naga`** (T05-001 to T05-004): exact by construction for the programs it covers, but
  the classes in `Bin/Shaders.dll` still decide which fragments are joined and which constants they get, so that part
  would be written by hand all the same. It is much work for the look that is already drawn.
- **Run the original's programs through a third-party translator:** a dependency on the player's machine for D3D9
  bytecode, and the same open question about the classes.

## Compatibility and migration

Nothing changes in the code. If accepted, these open rows are no longer needed, and it is the owner's decision
whether to close them; this RFC does not:

- T05-001 (assembly parser), T05-002 (IR and emitter), T05-003 (register model), T05-004 (instruction coverage and
  interpreter);
- T05-013 as far as it is a disassembly viewer and permutation explorer (its overdraw and heat views would still be
  useful);
- T11-006 (assembly and WGSL side by side).

## Open questions

- Accept, or keep the translator rows for a look that cannot be matched by hand? (Owner.)
- Who measures the GPU time on the reference tiers and on a phone? (Owner, T05-012 and `docs/PERF_BUDGETS.md`.)
