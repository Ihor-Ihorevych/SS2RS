# Shader system: `GPU-Programs.asm`, the shader classes and how materials reach them

- **Roadmap task:** T01-020
- **Author:** @lxstyo/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the file structure of `GPU-Programs.asm`, its naming scheme, its program inventory and the vertex and pixel interfaces that the file itself documents; **medium** for how permutations are assembled and chosen (read from the names and from how the fragments fit together, never from the engine); **low** for what the compiled shader classes in `Bin/Shaders.dll` do beyond the class names, and for the meaning of the `CT` version tags. **T01-417** (open question 6): **medium-low** for assigning three of `CBloomRenderable`'s six numeric members to this file's documented `BloomEffect` colour/threshold/blur-scale register roles, by cross-referencing against binary-read clamp ranges (`environment.md` "Bloom"). **T01-423: medium** for where the code that actually uploads them lives (`Bin/ProcRender.dll`, not `Shaders.dll`), for the camera-box edge-fade gate, and for a strength multiplier and a built-in colour-ramp selector among the members. **T01-424: high** for every `CBloomRenderable`/`CBloomProperties` member's own CTSEMETA number and observed range (read directly from every world's own type table and object data, not inferred); **medium** for each number's functional role and for the `efxBloom` chain's exact mechanics (downscale-loop size, high-pass HDR-only threshold, blur two-tap offset and balance factor, composite blend and alpha handling, three-anchor colour-ramp values), all read from `ProcRender.dll` in full — this corrects T01-417's `.4` (it is the strength multiplier, not the high-pass threshold, which is a different member, `.19`) and settles which renderable number (`.18`, not `.12`) is the colour-ramp selector. **T01-425: medium** for the off-screen canvases' size policy (a power-of-two round-up and a [128, 2048] clamp happen once, before the quartering loop) and for their byte-width class per role (16-bit then 32-bit under standard rendering, 64-bit throughout only under HDR — the concrete surface format is renegotiated per GPU/driver, not fixed); **medium** for the stored colour's ARGB order (independently reconfirmed from `efxBloom`'s own composite stage) and for the colour ramp's interpolation running on the CPU, not as a GPU pixel program; **medium-low**, corroborating rather than proving, for the ramp's own RGBA component order; the high-pass pass's own component order is narrowed (a per-slot-distinct group versus a channel-symmetric group) but **still open** — this task could not read the per-slot group's literal constants without addresses, which this project's specs do not quote (`environment.md` "Bloom").

Prerequisites: `mtr.md` (materials, shader class codes, argument classes), `bmf.md` (vertex data), `ctsemeta-container.md` (`EXOB`). Related: `help-digest.md` (the editor help describes what each shader does).

## Summary

The engine ships **no per-material shader source**. A material (`.mtr`) names one of **eight shader classes** (`mtr.md`: codes 1000 to 1070). The GPU code for them lives in one text file, **`GPU-Programs.asm`**: Direct3D 9 **assembly** (vertex shader 1.1; pixel shaders 1.1, 1.4 and 2.0) in **128 named programs**. The same file is stored in the archive as `Sources/Shaders/GPU-Programs.asm` (two versions: 80,623 bytes in `All_PC_03.gro`, 82,917 bytes in `Patch_02_068.gro`) and is also installed beside the engine as `Bin/GPU-Programs.asm`, identical to the patched version.

The shader **classes** (`CShadeShader`, … ) are compiled code in `Bin/Shaders.dll` (278 KB), loaded as "the shader module" (the `Bin/Shaders.module` name that every material's external reference uses). The classes decide *which* programs to combine and which constants to upload; the programs are the shared building blocks. Where this spec says "the engine chooses", that is inferred from names, not read from the class code.

## Evidence

- `tools/re/shader_verify.py` (read-only, standard library) parses the file and prints counts, never program text. Reproduces every number below.
- The register interfaces come from the **comment block that the authors put above each family** (inputs `v0…`, constants `c…`, outputs `oT…`); the table below restates them. Program bodies were read to confirm the structure (fragments, tags, opcodes) and are **not** reproduced or paraphrased line by line.
- Nothing from binaries.

## File structure

- ASCII text, LF line ends, 3,389 lines. Starts with a copyright comment, then **20 section banners** of the form `// - - - - - Name shader vertex programs - - - - -` (a vertex banner and a pixel banner for each of the ten families).
- A **program** is a **label** at the start of a line, `Name:` (optionally followed by a `//` comment on the same line), up to the next label. Labels are unique (128), always of the shape **`<Family>_<VP|PP><model digits>_<variant>`**:

  | Part | Values |
  |---|---|
  | Family | `BillBoardShader`, `BlendLayersShader`, `BloomEffect`, `PolyBumpShader`, `ReflectionShader`, `RefractionShader`, `ShadeShader`, `SpecularShader`, `TerrainShader`, `WaterShader` |
  | `VP` / `PP` | vertex program (59) / pixel program (69) |
  | model digits | none, `1`, `2`, `11`, `14`, `20`: the pixel-shader generation the program is written for (none = the base program; `1`/`11` = 1.1 or 1.x, `14` = 1.4, `2`/`20` = 2.0); `VP1`/`VP2` appear once each, in the bloom family |
  | variant | a free name of the permutation (`CalcLight`, `FullBright`, `2shades1add`, `L0_M1S_L1_S`, `4lyr1shd`, …) |

- Block comments (`/* … */`, 76 of the programs have one) carry the register documentation; `//` comments follow instructions. A block comment in the middle of the file explains the billboard rotation geometry (its first line looks like a label, `ROTATION:`, but lies inside a comment).
- **Every program that has a body ends with `END`** (127 of 128). The one exception, `BloomEffect_PP1_downmax4x4`, is an empty stub (a label and nothing else); a loader must accept it or the engine never asks for it.
- **Version tags.** A program that is complete starts with a version line: `CTvs.1.1` (15 vertex programs), `CTps.1.1` (41 pixel), `CTps.1.4` (6), `CTps.2.0` (19), or the plain Direct3D form `ps.1.1` (2). The prefix `CT` is not a Direct3D token; the engine's own assembler front end evidently consumes it (probably "Croteam", marking programs for its preprocessor); what it changes is unknown.
- **Vertex programs are fragments.** Of the 59 vertex programs only the **15 headers carry a version tag**; the other **44 have none**, and are the fragments that a header program is completed with. Every family has one header (some two: `ShadeShader` and `ReflectionShader`, and the four bloom programs) followed by 2 to 10 fragments (the four bloom programs are complete headers without fragments), for example for the shade family: header `CalcLight` or `FullBright` (the two lighting modes), fragments `ColorMap` (optional vertex colour), `Output` (distance fade, projection, fog), and `1Shade` / `2Shades` / `3Shades` (the shade texture coordinates). So a final vertex program is **a header plus a chosen set of fragments concatenated in file order** (per family: lighting, optional colour map, output, optional extras). The names show the permutation axes; the exact order and the rule for combining fragments belongs to the shader classes (open).
- **Pixel programs are complete**: all 68 that have a body carry their own version tag; the variants cover the combinations of textures (layers, masks, shade textures, additive overlays).
- **Pseudo-opcodes.** Besides real Direct3D opcodes the file uses three that are not Direct3D: `col vN` (3 uses, always commented "RGBA->ARGB": it converts the byte order of the vertex colour), `txp tN` (2 uses: a projective texture fetch in the 1.1 pixel model) and `expp` (1 use, probably the partial-precision form of exp). A consumer must treat them as **macros of the engine's assembler**.
- Opcodes seen: `add`, `col`, `dcl`, `dcl_2d`, `dcl_cube`, `def`, `dp3`, `dp4`, `expp`, `frc`, `lit`, `lrp`, `m3x3`, `m4x3`, `m4x4`, `mad`, `max`, `min`, `mov`, `mul`, `nrm`, `phase`, `pow`, `rcp`, `rsq`, `sge`, `slt`, `sub`, `tex`, `texcoord`, `texld`, `texldp`, `texm3x2pad`, `texm3x2tex`, `texm3x3pad`, `texm3x3vspec`, `txp`, with the usual modifiers (`_pp`, `_sat`, `_x2`, `_x4`). Inline constants use `def` (23 programs; 1 to 4 each).
- The programs are short: 68 of 128 have fewer than 10 instructions, 36 have 10 to 19, the longest has 48.

## The ten families

| Family | Programs (VP + PP) | What it renders (from the family's own notes) | Material class (`mtr.md` code) |
|---|---|---|---|
| `ShadeShader` | 14 (7 + 7) | the basic textured, lit surface: base texture, up to three shade (overlay) textures and additive overlays, per-vertex lighting, fog, distance fade | `CShadeShader` 1000 (6,213 configs) |
| `SpecularShader` | 5 (3 + 2) | shade plus specular highlight with a detail and gloss texture | `CSpecularShader` 1010 |
| `ReflectionShader` | 20 (12 + 8) | cube-map reflection with Fresnel term, flat, bump-mapped or offset (parallax) variants, with or without a shade layer | `CReflectionShader` 1020 |
| `RefractionShader` | 6 (3 + 3) | bump-distorted projective refraction of a texture | `CRefractionShader` 1025 |
| `BlendLayersShader` | 19 (7 + 12) | up to four textured layers blended by masks (`L` layer, `M` mask, `S` shade in the variant names) | `CBlendLayersShader` 1030 |
| `TerrainShader` | 24 (8 + 16) | terrain painted from up to five layers plus up to two shades; three pixel-program generations (11, 14, 20) per combination | `CTerrainShader` 1040 |
| `PolyBumpShader` | 10 (4 + 6) | normal-mapped lighting with optional specular and offset mapping | `CPolyBumpShader` 1050 (with the "Pixelight" arguments) |
| `WaterShader` | 9 (6 + 3) | animated water: four waves summed from Taylor-series sine and cosine, Fresnel, projective reflection | `CWaterShader` 1070 |
| `BillBoardShader` | 7 (5 + 2) | camera-facing quads with rotation and colour map (particles, flares); has no class code among those found in materials, so it is presumably used by the effect renderers directly | none (no billboard class among the codes materials use) |
| `BloomEffect` | 14 (4 + 10) | the post-process bloom: 4 × 4 downscale, high-pass (contrast), separable blur, add; with 1.x and 2.0 generations | none (post effect, `help-digest.md`: "Bloom" entity) |

## Vertex and register interface (as documented by the file)

All families share one **vertex layout vocabulary** (the engine builds the vertex streams from `bmf.md` data):

| Input | Meaning |
|---|---|
| `v0.xyz` | position (billboards: centre; `v0.w` rotation angle) |
| `v1.xyz` | normal |
| `v2` / `v2.xyz`+`w` | colour map (vertex colour) in the simple families, or tangent with `w` = binormal sign in the bump families |
| next `vN.xy` | texture coordinate sets in the order of the family (diffuse, bump, detail, shade, layer 1 … 4, mask) |
| the last two inputs | **bone indices** and **bone weights**: the engine skins on the GPU |

Common **constants** (documented in each family's note; indexes differ per family): `c0` a set of small numeric constants (0, 0.5, 1, 2 or 3; the programs also define their own with `def`); `c1…c4` the **model-view-projection** matrix (billboards: projection only plus the model-view in `c9…c11`); `c5` the constant colour and alpha of the material; a stretch/offset or 2 × 2 **mapping matrix per texture** (scale, offset, rotation); the **fog scale and bias for opaque and for translucent objects** (a linear fog, `-1/(end-start)` and `end/(end-start)`); the viewer position in object space; a **distance fade** scale and bias; the light direction (in the specular and bump families); and **nine spherical-harmonics coefficients** (`c14…c22` in shade and blend-layers, `c13…c21` in specular, `c12…c20` in polybump, `c21…c29` in water) that carry the **ambient light from the baked light grid** (second-order SH of the normal: constant, 3 linear, 5 quadratic terms; confirmed by the arithmetic of the `CalcLight` fragments). Bone matrices follow after the fixed constants (`c15+` in billboards).

**Outputs:** `oPos`, a diffuse colour/alpha `oD0` (bump families also `oD1` = N·L), texture coordinates `oT0…oT7`, with tangent-space light, view and half vectors in `oT1…oT5` for the bump families. **Pixel inputs** are named in each family's second note (`t0` base, `t1` mask or normalisation cube map, `t2` layer or reflection, `t3` shade mask or cube map, `s0…` samplers in the 2.0 programs, `c0…` light colour, specular colour and power, gloss attenuation, bump strength).

Examples of the family notes: the bump families need **tangents** (`v2` with binormal sign) in the mesh; reflection needs an object-to-absolute matrix for the environment cube map; refraction needs a **projective texture** of the scene already rendered; terrain uses up to eight texture coordinate sets, one per layer; water takes **per-vertex wave weights** and four wave parameter sets.

## How materials reach the programs (what is known, what is inferred)

1. A `.mtr` config references a shader class and carries its arguments (`mtr.md`). Known.
2. The class turns the arguments into **a vertex program (header plus fragments) and a pixel program**, uploads the constants above and binds the textures. Inferred from the names: the permutation axes are the **number and kind of textures** (shade textures: `1shade`, `2shades`, `3shades`; additive: `1add`; layers: `2lyr`, `3lyr` … `5lyr`), the lighting mode (`CalcLight` vs `FullBright`: the "full bright" flag of the shader), the optional vertex colour (`ColorMap`), the bump or offset mapping, specular, and for water and terrain the hardware tier.
3. **Hardware tiers.** The terrain, reflection, refraction, water and bloom families exist in several pixel-program generations (1.1, 1.4, 2.0). The engine presumably picks the best generation the graphics card supports; the shipped game's baseline is 1.1, and **1.1 programs exist for the shade, blend, billboard, specular and polybump-base families**. A reimplementation that targets modern GPUs only needs the **semantics** of each program, not the generations: see below.
4. The compiled form: the install carries three versions of the Direct3D shader compiler library (`d3dx9_25/26/27.dll`), so the assembly is presumably **assembled at load time** by the Direct3D runtime after the engine's front end has resolved the `CT` tags and pseudo-opcodes. Unconfirmed.

**What a reimplementation needs from this spec**: for each family, the list of inputs, the lighting model (SH ambient, optional directional/specular), the texture combination rules the variant names describe, the fog and distance-fade formulas, and the effect-specific maths (water waves, billboard rotation, bloom kernels). The programs themselves are the authoritative statement of those formulas; T05-001 (a parser of this assembly) and T05 tasks may read them. This spec deliberately stops at the structure so that no program text is copied into the repository.

### Confirmed class selection (T05-005)

The shader module registers the material classes at startup. A material config names the
shader class and supplies its arguments. The registered class prepares vertex and pixel
program combinations at initialization and selects among them at draw time using the resolved
arguments and available streams. The original loader searches the program text for a
class-supplied label including its colon, extracts through the following `END` marker and
removes the label line before using the body. The library index uses structural labels and
tracks comments, so it can represent an unused empty entry without borrowing the next body. The steps below come from the local `decomp.zip` export of
`Shaders.dll`, checked against the installed DLL when the export did not show a
concatenation operand. The checked binary SHA-256 is
`de7652d61f5af2ec8b218b902d09820b3ef76c1d796f23d66a31ea35374fd642`.

**Shade (class 1000).** The vertex header is `ShadeShader_VP_CalcLight` when the draw has a
normal channel and `full bright` is false. Otherwise it is `ShadeShader_VP_FullBright`.
Append `ShadeShader_VP_ColorMap` if the color-map identifier resolves to a vertex-color
channel, then always append `ShadeShader_VP_Output`. Count the available additional textures
in slots 1–3 (argument groups `.20`, `.30`, `.40`). Append the corresponding
`ShadeShader_VP_1Shade`, `ShadeShader_VP_2Shades`, or `ShadeShader_VP_3Shades` for counts
1–3. At count 0 there is no extra UV fragment. A missing base texture is bound as gray and
has no effect on the count.

| Additional textures | Pixel label suffix, illumination alpha zero | Pixel label suffix, other illumination alpha |
|---:|---|---|
| 0 | `base` | `base` |
| 1 | `1shade` | `1add` |
| 2 | `2shades` | `1shade1add` |
| 3 | `3shades` | `2shades1add` |

These are the suffixes of `ShadeShader_PP_`. The alpha comes from the `illumination` color
(shade argument `.6`). For example, shade slots 1 and 3 assigned, full bright, a resolved
color map, and nonzero illumination alpha produce `FullBright` → `ColorMap` → `Output`
→ `2Shades` on the vertex side and `ShadeShader_PP_1shade1add` on the pixel side.

**Specular (class 1010).** A draw that passes the specular enable and fade gates uses the
pair chosen at initialization. On a pixel-shader 2.0-capable device append
`SpecularShader_VP_sendSpec` to `SpecularShader_VP_main` and use
`SpecularShader_PP2_glos`. Below that tier append `SpecularShader_VP_calcSpec` and use
`SpecularShader_PP_glos`. The specular material changes the constants, textures, and UV
bindings on this path. It uses the same vertex and pixel program pair within a tier.

**Refraction (class 1025).** The header is `RefractionShader_VP_main`. The flat draw appends
`RefractionShader_VP_pixProjMap` and uses `RefractionShader_PP_flat` on either tier.
The bump draw needs a bump texture, a valid bump UV identifier, and absolute ripple strength
after the size fade and 0.1 scale of at least 0.001. On a pixel-shader 2.0-capable device
it appends `RefractionShader_VP_pixProjMap` and uses `RefractionShader_PP20_bump`; below
that tier it appends `RefractionShader_VP_vexProjMap` and uses `RefractionShader_PP11_bump`.
See `mtr.md`, "Refraction", for the rectangle-size and material gates.

**PolyBump (class 1050).** The vertex header is `PolyBumpShader_VP_bump`. The class enables
the specular variant when the RGB product of the material's specular color and the
draw's average light is nonzero. Below pixel-shader 2.0, that variant appends
`PolyBumpShader_VP_spec2` and selects `PolyBumpShader_PP_bumpSpec`; the base variant
uses `PolyBumpShader_PP_bumpOnly`. At 2.0 or above, specular appends
`PolyBumpShader_VP_spec5`. Offset mapping requires the 2.0 tier, the global offset-mapping
switch enabled, a height texture, and a positive product of the clamped bump strength
and height bias. It appends `PolyBumpShader_VP_viewOut` after the optional specular
fragment. The four 2.0 pixel suffixes are `bumpOnly`, `bumpSpec`, `offsetBump`, and
`offsetSpec`, all under `PolyBumpShader_PP2_`.

**Water (class 1070).** Start with `WaterShader_VP_header`. Append
`WaterShader_VP_wavy` when the clamped wave strength is positive and any clamped
wave height is nonzero; append `WaterShader_VP_flat` otherwise. Then append
`WaterShader_VP_mainCalc`. A bump texture, a valid bump UV identifier and positive
ripple bias enable the bumped pixel variant. Below pixel-shader 2.0, that variant uses
`WaterShader_VP_vexProjMap` and `WaterShader_PP11_bump`. At 2.0 and above, it uses
`WaterShader_VP_pixProjMap` and `WaterShader_PP20_bump`. A draw without a valid bump
variant uses `WaterShader_VP_pixProjMap` and `WaterShader_PP_flat` on both tiers.
A wavy vertex program can pair with a flat pixel program.

**Blend layers (class 1030).** The vertex order is `BlendLayersShader_VP_header`, then
`CalcLight` or `FullBright`, optional `ColorMap`, `Output`, optional `3rdTex` and
optional `4thTex` (all under `BlendLayersShader_VP_`). The lighting and color-stream
checks are the same as in shade. The last two blocks follow the presence of slots 3 and 4.

The first two texture slots must exist. A mask in slot 2 needs a following slot 3
texture, and a mask in slot 3 needs a slot 4 texture. These are the pixel selection
key rules. Mask and mask-as-shade are the first and second BOOL after each texture
slot's UV identifier, respectively.

| Contribution to the key (OR together) | Condition |
|---:|---|
| 1 | Slot 1 is not a mask |
| 2 | The mask and mask-as-shade flags are both set on slot 1 or both set on slot 2 |
| 4 | Slot 3 has a texture and neither slot 2 nor slot 3 is a mask |
| 8 | Slot 4 has a texture and slot 3 is not a mask |
| 16 or 32 | Slot 3 has a texture and is a mask. Use 32 if its mask-as-shade flag is set, otherwise 16 |

In key order `1, 3, 9, 11, 0, 2, 4, 6, 14, 16, 18, 34`, the pixel suffixes are
`L0_M1_L1`, `L0_M1S_L1`, `L0_M1_L1_S`, `L0_M1S_L1_S`,
`M1_L1`, `M1S_L1`, `M1_L1_S`, `M1S_L1_S`, `M1S_L1_S_S`,
`M1_L1_M2_L2`, `M1S_L1_M2_L2`, and `M1S_L1_M2S_L2`, all under
`BlendLayersShader_PP_`. Unlisted keys take the engine's error-draw path.
The key order was verified from the installed module's initialized constants.

**Reflection (class 1020).** The vertex program starts with `calcLight` or
`fullBright` (common full-bright flag), then `trans`, all under `ReflectionShader_VP_`.
The class treats the draw as flat when flat reflections are forced, the cube texture is
missing, or fast flat reflections are enabled and there is no effective bump. Effective
bump needs a bump map, a valid bump UV identifier, and positive bump strength. The shade
test requires a shade texture, a valid shade UV identifier, and positive shade strength.

| Draw | Vertex suffixes after `trans` |
|---|---|
| Flat | `reflFlat`, followed by `shade1` for a shaded draw |
| Cube, effective bump | `reflBump`, `reflMatrix`, `texcBump11` below 2.0 or `texcBump2` from 2.0 |
| Cube, no effective bump | `reflNoBump`, `reflMatrix`, `texcBump11` below 2.0 or `texcBump2` from 2.0 |

On 2.0 and above, append `shade5` to shaded cube draws. The pixel dispatch starts with
key 0 for flat or 2 for cube, plus 1 if shaded. At 2.0 and above, add 2 if offset mapping
is enabled, the height texture is present, and bump strength times the clamped height
coefficient is positive. Keys 0 through 5 resolve, in order, to
`ReflectionShader_PP_flat`, `ReflectionShader_PP_flatShade`,
`ReflectionShader_PP2_bump`, `ReflectionShader_PP2_bumpShade`,
`ReflectionShader_PP2_offset`, and `ReflectionShader_PP2_offsetShade`. The vertex
choice remains independent of that offset increment.

Below 2.0, a cube's first pass uses `ReflectionShader_PP11_bump` whether shaded or not.
A shaded cube adds a second pass that disables depth writes and uses
`ReflectionShader_PP11_shadeOnly` with vertex fragments `fullBright`, `trans`,
`bumpMap`, and `shade1`. Flat draws use the same `flat` and `flatShade` pixel
labels on either tier.

**Terrain (class 1040).** Layer count starts at two. It adds the contiguous textures
starting in slot 3, stopping at the first missing texture through slot 5. The shade count
is the number of available shade textures. A single shade in the second slot is passed
as the only shade. The tier selects the pass list below. Entries are ordered pixel label
suffixes under `TerrainShader_PP`; they describe the count in each pass rather than the
total across the terrain draw.

| Layers | Shades | 1.1 tier | 1.4 tier | 2.0 tier |
|---:|---:|---|---|---|
| 2 | 0 | `11_2lyr` | `11_2lyr` | `11_2lyr` |
| 2 | 1 | `11_2lyr1shd` | `11_2lyr1shd` | `11_2lyr1shd` |
| 2 | 2 | `11_2lyr`, `11_2shd` | `14_2lyr2shd` | `14_2lyr2shd` |
| 3 | 0 | `11_3lyr` | `11_3lyr` | `11_3lyr` |
| 3 | 1 | `11_3lyr`, `11_1shd` | `14_3lyr1shd` | `14_3lyr1shd` |
| 3 | 2 | `11_3lyr`, `11_2shd` | `14_3lyr2shd` | `14_3lyr2shd` |
| 4 | 0 | `11_3lyr`, `11_1lyr2` | `14_4lyr` | `14_4lyr` |
| 4 | 1 | `11_3lyr`, `11_1lyr2`, `11_1shd` | `14_4lyr1shd` | `14_4lyr1shd` |
| 4 | 2 | `11_3lyr`, `11_1lyr2`, `11_2shd` | `14_4lyr`, `11_2shd` | `20_4lyr2shd` |
| 5 | 0 | `11_3lyr`, `11_2lyr2` | `14_5lyr` | `14_5lyr` |
| 5 | 1 | `11_3lyr`, `11_2lyr2`, `11_1shd` | `14_5lyr`, `11_1shd` | `20_5lyr1shd` |
| 5 | 2 | `11_3lyr`, `11_2lyr2`, `11_2shd` | `14_5lyr`, `11_2shd` | `20_5lyr2shd` |

For each selected pass, start its vertex program at `TerrainShader_VP_base` and append
the first N consecutive fragments from `TerrainShader_VP_inOut1` through `TerrainShader_VP_inOut7`. The draw
helpers select N as follows.

| N | Pixel suffixes |
|---:|---|
| 0 | `11_1shd` |
| 1 | `11_2shd`, `11_1lyr2` |
| 2 | `11_2lyr`, `11_2lyr2` |
| 3 | `11_2lyr1shd`, `11_3lyr` |
| 4 | `14_2lyr2shd`, `14_3lyr1shd`, `14_4lyr` |
| 5 | `14_3lyr2shd`, `14_4lyr1shd`, `14_5lyr` |
| 6 | `20_4lyr2shd`, `20_5lyr1shd` |
| 7 | `20_5lyr2shd` |

The pass order and vertex/pixel pairs were checked against the installed module's
dispatch tables. A 2.0 terrain draw therefore still uses a lower-tier program if it
already covers the resolved texture combination.

The Direct3D backend encodes pixel program version as ten times the major version plus
the minor version. The shader query can cap the effective version. The relevant tiers
for these classes are 11 for 1.1 and 20 for 2.0. Terrain additionally registers its
1.4 entries at version 14, retaining its lower-tier entries.

## Reader invariants

1. Labels are unique and the file ends after the last program's `END`; accept the one empty stub.
2. Split programs at labels; strip `//` comments and block comments before looking at instructions.
3. A program is a vertex program iff its label contains `_VP`; vertex programs without a version tag are **fragments**; they only make sense appended to a header of the same family.
4. Treat `CTvs.x.y`, `CTps.x.y` as the versions `vs_x_y` and `ps_x_y`; accept the bare `ps.1.1`.
5. Implement `col` (colour byte-order), `txp` (projective fetch) and `expp` as macros; reject any other unknown opcode.
6. The line ends are LF; text is ASCII; do not depend on the code page.

## Open questions

1. The runtime program selection for the billboard and bloom effects, outside the material classes covered above.
2. What the `CT` prefix does, and the exact semantics of `col`, `txp` and `expp`.
3. The register map of the pixel programs for the families whose pixel note is short (shade, blend: partly documented). **A pattern noted but not reconciled** (T01-408, `wld-lighting.md` "Baked lightmaps"): across the shade family's "full bright, N shade textures" pixel programs, each additional shade texture scales the overall output twice as hard as one fewer (identical on the Direct3D and OpenGL code paths, which reach it through different instruction sequences); net of that, each shade texture itself is combined with the base texture by a plain, unscaled multiply. Read naively this looks like a ×2 "overbright" brightness factor for a lightmapped draw, but a direct real-game visual comparison (T03-039b) found ×1, not ×2, matches the retail game, and T01-408 could not reconcile the two — treat the pixel-program pattern as an open question, not an answer. The full per-input register role (which input is the lightmap versus a detail or bump-adjacent "shade" texture in each family) also stays open.
4. Which pixel generation the shipped PC game selected on which hardware (the loader), and how the 1.x programs differ visually from the 2.0 ones (quality tiers).
5. The shadow and sky handling that is not material-based (T01-044, T01-045). **Fog is answered for the non-material half** (T01-412, `environment.md` "Combining several hazes into one screen fog"): the several-haze combination into one per-frame colour/near/far triple happens in `Engine.dll` (`CViewRenCmd::ActivateExecution`), not in a shader class, and the vertex program's own fog term (the `Output` fragment, `ShadeShader` family) uses **clip-space depth**, not Euclidean view distance — a separate, unrelated "distance fade" term in the same fragment is the one that uses true 3-D distance, for translucency near the camera, not for fog. Whether the sky cube is itself fogged by render-state leakage (its own draw call never arms or disarms fog, instead bypassing the material pipeline entirely via `gfuUseSimpleShader`) is **narrowed but still open** (T01-416, `environment.md` "The sky cube's fog state"): the GPU's actual fog-enable bit is armed or disarmed only by `shaGetFogFactors` (called once per material draw), not by `shaEnableFog` itself, and every view disarms it unconditionally at its own end, so the answer turns on whether the sky sorts before or after a fogged material in the same view's per-frame render-command list — a question the decompiled C's `qsort` comparator does not answer (T01-422). **Whether the haze colour's alpha byte reaches the rendered fog is now settled** (T01-427, `environment.md` "Whether `shaGetFogFactors` reads the haze colour's alpha byte"): `shaGetFogFactors` does forward the stored colour's alpha byte unmodified, all the way to Direct3D's own fog-colour render state, on the function's opaque-draw path (the decompiled C's apparent float round-trip there is a decompiler artefact, not real code) — but that render state's alpha component is itself defined by Direct3D 9 to be ignored by the fixed-function fog blend, so the haze's averaged alpha has no visible effect on the rendered fog regardless.
6. The compiled `Shaders.dll` also holds the **class implementations**; whether any shader work happens there beyond choosing programs (software skinning, the bloom chain) is open. **Narrowed for bloom, then settled by T01-423 (`environment.md` "Bloom"):** `CBloomRenderable`'s own field layout and clamp ranges were confirmed from a `Sam2Game.dll` routine (T01-417), giving a medium/medium-low-confidence mapping of colour, a high-pass threshold and a blur spread/scale to three of the six numeric members. **T01-423 found the per-frame code is not in `Shaders.dll` at all** — `CBloomRenderable`'s own virtual overrides and the `efxBloom` free function that actually runs the chain (downscale, high-pass, two-pass blur, additive composite, directly against the current back buffer) live in a fifth, previously-undecompiled module, `Bin/ProcRender.dll` (binary, medium): `Sam2Game.dll`'s own import table resolves the class's constructor/destructor there, not to `Engine.dll`. So `Shaders.dll`'s role for bloom is limited to owning the `BloomEffect` GPU programs themselves (`GPU-Programs.asm`); the CPU-side logic that picks constants and drives the chain is entirely outside it. Whether `Shaders.dll` still does any *other* shader work beyond selecting per-material programs (for example software skinning) stays open; the bloom-specific half of this question is closed. **T01-424 read `efxBloom` in full and corrected the member-role mapping** (`environment.md` "Bloom"): the "high-pass threshold" T01-417/this file attributed to renderable `.4` is actually renderable `.19` (always authored 3, and only read under HDR rendering); `.4` is in fact the per-entity strength multiplier `efxBloom` combines with the camera fade and the global `efx_fBloomBias`. The downscale/blur stages are fused into one ping-ponged loop (quarter both dimensions per iteration until ≤128 texels, with a two-tap ±1.5-texel offset-accumulate blur folded into each iteration) rather than two separate passes. **T01-425 settles the off-screen canvases' own size and pixel-format policy** (`environment.md` "Bloom"), which this question's own text had attributed to `Bin/GfxD3D.dll`'s `gfxGetCanvasDrawPort`/`gfxGetTextureCanvasHandle` — those two names actually resolve to `Engine.dll` (simple accessors on a canvas already held, not where one is created); the real creation path goes from `ProcRender.dll`'s own canvas-cache helper into a `GfxD3D.dll` texture-canvas constructor that negotiates the concrete surface format against the GPU driver at start-up (one preferred format, up to five fallbacks), never a fixed literal format. It also finds the three-anchor colour ramp's interpolation itself is CPU, not GPU, work, and reconfirms the stored colour's ARGB order independently; the high-pass pass's own per-channel component order is narrowed but still open (needs the run-time instrumentation harness, not more static reading, to read its source constants' literal values).

## Test vectors

`tools/re/shader_verify.py` on the retail install prints (among others): 128 programs; 59 `VP` and 69 `PP`; 10 families; version tags `CTps.1.1` 41, `CTps.2.0` 19, `CTvs.1.1` 15, `CTps.1.4` 6, `ps.1.1` 2, none 45 (the 44 vertex fragments and the one stub); 127 programs end with `END`; the longest program has 48 instructions; 20 section banners.

The first program in the file is `BloomEffect_VP_downscale4x4`: tag `CTvs.1.1`, 10 non-blank non-comment lines (tag, one `def`, three arithmetic instructions, four coordinate adds, `END`), documented as taking a 2D position in texture-coordinate space and producing four sample coordinates `oT0…oT3`. The first fragment-only vertex program is `BillBoardShader_VP_constColor` (no version tag; one instruction and `END`); a typical file-order group of the shade family is header `ShadeShader_VP_CalcLight`, fragments `ShadeShader_VP_ColorMap` and `ShadeShader_VP_Output`.
