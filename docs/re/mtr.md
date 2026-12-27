# `.mtr` materials (`CShaderPreset`)

- **Roadmap task:** T01-011
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the object structure, the shader class codes, the member layout of all eight argument classes and the link to mesh UV maps, and, as of T01-059 (read in full: `SeriousEngine::gfuBlendType` in `Engine.dll`, confirmed against a fresh decompile of `GfxD3D.dll`'s `gfxBlendFunc`), for the blend-type mechanism down to the real Direct3D render states it sets; **medium** for the roles of the texture slots (inferred from the referenced textures) and, newly, for the modifier/graph mechanism and `ColorMap`'s true type (`CConstantShaderModifier`/`CFloatGraphShaderModifier::ApplyModifications`, `shaModifyValue`, `CShaderArgValColorMap`, all read in full); **low** for the exact named D3D blend factors (the second lookup table was not pinned down), the common flags and the per-shader-class meaning of the unexplained floats. The shader programs themselves are **not** in the data (see "Shader module"). Scope: all **91** distinct format-8 `.mtr` files, plus the **7,391** `CShaderPreset` objects embedded in `.bmf` (260) and `.mdl` (7,131) files, which use the same classes.

Prerequisites: `ctsemeta-container.md`, `ctsemeta-types.md`, `ctsemeta-objects.md`; `bmf.md` (surfaces), `mdl.md`, `tex.md`.

## Summary

A **material** is a `CShaderPreset`. It holds a short list of **configs**; each config pairs a **shader** (an external reference to a shader class of the engine's shader module, never data in the file) with an **arguments object** that holds all parameters: common render state, colours, up to eight texture slots with UV map id and transform numbers, and optional **modifiers** that animate parameters. A mesh surface refers to its preset (`CRenderMeshSurface.16`, `bmf.md`), either as an object embedded in the same file (258 of 353 surfaces in `.bmf`) or as an external `.mtr` file (the `.mtr` files hold exactly one preset). A preset also names a **physical material** (`.mat`) used by gameplay (impact effects).

## Evidence

`tools/re/mtr_verify.py` (read-only, `SS2_DATA_DIR`), over the retail install with all patches; **T01-059** additionally decompiled and read, in `Engine.dll`: `gfuBlendType`, `CConstantShaderModifier`/`CFloatGraphShaderModifier::ApplyModifications`, `shaModifyValue`, `CShaderArgValColorMap`, `CDefaultShader::Exec`; and, newly imported and analysed into the project's Ghidra database for this task (never committed), all of `GfxD3D.dll` (196 functions): `gfxBlendFunc` and its device `SetRenderState` calls — the DLL is tiny (80 KB) and was not previously decompiled by anyone on this project:

- All 91 `.mtr` files decode (classes `CResourceFile`, `CShaderPreset`, the argument classes, modifiers and graphs). Over all files: **7,482** presets, **8,009** configs.
- **All 8,009** shader references are external references to `Bin/Shaders.module`, and the `EXOB` flag word of each is determined by the argument class (table below): no exception.
- Texture slots were identified by what the referenced textures are: names and formats of the textures each slot refers to (see "Texture slots"). For example all 353 textures in the reflection class's slot 2 are DXT1 cube maps (`0x23` flags), which independently confirms the cube map flag of `tex.md`.
- **6,134 of 6,169** shade configs on surfaces use only UV map ids that occur in the surface's UV map list (`bmf.md`, surface member 12).

## Objects

```
CShaderPreset
  CResource.{1,5,3,2}   as for the other resources
  .1   list of CShaderConfig       0 (5 presets), 1 (6,955), 2 (512), 3 (10)
  .2   -> physical material        external .mat (class CSamMaterial) in 5,274; embedded CSamMaterial in 1; null in 2,207
  .3   int                         255 in all 7,482
CShaderConfig
  .1   -> shader                   external object of Bin/Shaders.module (EXOB flags = shader class code)
  .2   -> arguments object         one of the eight argument classes
  .3   EPlatform                   0x3 (6,750 configs: PC and Xbox), 0xFFFFFFFF (1,257: all platforms), 0x1 (2: PC only)
```

A preset with several configs draws **all of them**, each as its own pass (T04-071, "Several configs" below). `EPlatform` bit meanings are known: **bit 0 is the PC and bit 1 the Xbox** (`gui.md`); since 8,007 of 8,009 configs include both, the mask rarely selects between configs, and the 2 PC-only configs are the only platform-specific ones.

### Shader reference and class codes

The shader of a config is an external object. In the file's `EXOB` table (`ctsemeta-container.md`) its entry has a **flag word** that names the **shader class**, and its type id resolves through `EXTY` to the class name when the file knows it (`CShader` otherwise). The code is fixed by the argument class that goes with it:

| EXOB flags | Shader class (where named in `EXTY`) | Arguments class | Configs |
|---|---|---|---|
| 1000 | `CShadeShader` | `CShadeShaderArgs` | 6,213 |
| 1010 | `CSpecularShader` | `CSpecularShaderArgs` | 787 |
| 1020 | `CReflectionShader` | `CReflectionShaderArgs` | 362 |
| 1025 | `CRefractionShader` | `CRefractionShaderArgs` | 38 |
| 1030 | `CBlendLayersShader` | `CBlendShaderArgs` | 29 |
| 1040 | `CTerrainShader` | `CTerrainShaderArgs` | 289 |
| 1050 | `CPolyBumpShader` | `CPixelightShaderArgs` | 239 |
| 1070 | `CWaterShader` | `CWaterShaderArgs` | 52 |

(The "Pixelight" arguments go with the shader named `CPolyBumpShader`; a normal-mapped lit material.) A reader needs only the **argument class** to know the layout; the code gives the shader class an engine must implement.

### Shader module

`Bin/Shaders.module` is listed in `RFIL` of every material (flags aside), but there is **no such file**: the install has `Bin/Shaders.dll` and `Bin/GPU-Programs.asm`. The module is a native library; the shaders are its classes, and the GPU programs are outside the data format. `Shaders.dll` itself was not decompiled (out of scope here, T01-020). How the classes pick programs and what they compute is the subject of T01-020.

### The blend mechanism (T01-059: `Engine.dll` and `GfxD3D.dll`, read in full)

`SeriousEngine::gfuBlendType(GfuBlendType)` is the one function every blend-type value passes through, in both materials and particle effects (`pfx.md`): if the value is below `0x1F5` (that is, exactly `0x1F4`/500, the default) it calls `gfxDisableBlend()` and returns — **confirms `0x1F4` is "no blending"**, not merely "looks opaque". Otherwise it computes `index = clamp(value - 500, 0, 7)` and looks up an 8-entry table of `(src, dst)` engine-internal blend-factor codes (`Engine.dll`, static data, read directly from the DLL's `.data` section at its statically-linked address):

| `GfuBlendType` | index | src | dst |
|---|---|---|---|
| `0x1F4` (500) | — (disables blending instead) | | |
| `0x1F5` (501) | 1 | 26 | 27 |
| `0x1F6` (502) | 2 | 24 | 22 |
| `0x1F7` (503) | 3 | 21 | 21 |
| `0x1F8` (504) | 4 | 26 | 21 |
| `0x1F9` (505) | 5 | 24 | 20 |
| `0x1FA` (506) | 6 | 20 | 23 |
| `0x1FB` (507) and above | 7 | 21 | 27 |

It then calls `gfxBlendFunc(src, dst)` (confirmed, by a fresh decompile of `GfxD3D.dll`, to call the live Direct3D device's `SetRenderState` at vtable offset `0xE4` with state codes `0x13` and `0x14` — exactly `D3DRS_SRCBLEND` and `D3DRS_DESTBLEND`, so these genuinely are real Direct3D blend factors, not a cosmetic engine concept) and `gfxEnableBlend()`. The codes 20–27 go through one further lookup inside `GfxD3D.dll` before reaching the real `D3DBLEND_*` constant; that table's address could not be pinned down from the decompile (a symbol collision with an unrelated RTTI string), so the **named** D3D blend factor of each code is still open. One value is confirmed by the numbers alone: `0x1F7`'s src and dst codes are **equal** (21, 21) — the signature of an additive blend (`ONE, ONE`) — which matches `pfx.md`'s independent, purely data-correlated finding that `0x1F7` is additive, by a completely different method (texture alpha-channel statistics). That agreement is the strongest evidence either page has for any one blend type's exact mode.

## Argument objects

### Common layout

Every arguments object starts with the same members. Each parameter is a **wrapper object** with exactly one member `.1` that holds the value; the wrapper class says the type.

| Wrapper class | Value | Used for |
|---|---|---|
| `CShaderArgValCOLOR` | 32-bit unsigned colour, **alpha in the top byte** (the order of the other three bytes is not confirmed); default mid-grey `0xFF7F7F7F` | tint colours |
| `CShaderArgValFLOAT` | float | scales, offsets, strengths |
| `CShaderArgValBOOL` | 0 or 1 | switches |
| `CShaderArgValTexture` | reference to an external `.tex`, or null | texture slots |
| `CShaderArgValUVMap` | small int | **UV map id** (see below) |
| `CShaderArgValColorMap` | **an `IDENT`, not a plain int** (T01-059: its constructor default is the engine's own "invalid identifier" sentinel, the same one macro variables use; the stored 0 in all 6,213 shade configs is that sentinel, confirmed, not an arbitrary number) | a name the shipped data never actually sets; the feature is present in the class but unused in every retail config |
| `CShaderArgValBlendType` | `GfuBlendType` enum (4 bytes) | blend mode |
| `CShaderArgValDepthCmp` | `GfxComp` enum (4 bytes) | depth comparison |

Members of the base classes (the same in all eight argument classes):

| Member | Meaning (observed) |
|---|---|
| `CShaderArgs.1` | `CShaderModifierList` (list of modifiers, see below): empty in 5,722 of 6,213 shade configs |
| `CShaderCommonParams.1` | blend type: `0x1F4` (5,679 of 6,213 shade configs), `0x1F5`, `0x1F7`, `0x1F8`, rarely `0x1F6`, `0x1F9`, `0x1FA` |
| `CShaderCommonParams.2` | depth comparison: `0x2A`, rarely `0x29` (17 configs in the shade, specular and reflection classes) |
| `CShaderCommonParams.5` | bool |
| `CShaderCommonParams.6` | float: 0.5 in 6,156 of 6,213 shade configs |
| `CShaderCommonParams.7`, `.8` | bools |

Meaning by evidence (**medium**, now partly confirmed at the engine level, T01-059): blend `0x1F4` goes with textures without alpha channel in 4,562 of 5,679 shade configs, `0x1F5` and `0x1F8` with alpha-carrying textures (167 of 190, and 72 of 98), `0x1F7` with alpha-less ones (201 of 216): `0x1F4` looks like opaque (or alpha-tested), the others like blended modes. `CommonParams.5` is 1 for 769 of 907 alpha-carrying first textures under blend `0x1F4` but for only 88 of 4,562 alpha-less ones, so it is probably an **alpha test** switch with `.6` (0.5) as its reference; `CDefaultShader::Exec` (the engine's own fallback shader, read in full) shows the same general pairing in its own, simpler argument layout — a field selects between fully opaque with depth write (blend disabled) and alpha-blended without depth write (`0x1F5`) as one bundled choice, which supports `CommonParams.5` carrying both decisions together rather than the blend enum alone, though `CDefaultShader` is not proven to share `CShadeShaderArgs`' exact member layout. See "The blend mechanism" below for what `gfuBlendType` itself does.

### Texture slot pattern

Texture slots come in **groups**; in a group the first member is the texture and the next ones belong to it:

```
slot n   : texture   (CShaderArgValTexture)
slot n+1 : UV map id (CShaderArgValUVMap)
slot n+2, n+3 : FLOAT, FLOAT   (1.0 in most; also 0.5, 2, 3, 5, 10, 100 ...)  likely scale u, v
slot n+4, n+5 : FLOAT, FLOAT   (0.0 in most; small +- numbers)                  likely offset u, v
slot n+7 or n+8: FLOAT (0, 90, 180, 30, -90)                                    likely rotation in degrees (n+8 in the terrain and specular classes)
```

The scale/offset/rotation roles come from the value ranges only. Groups start at `.10`, `.20`, `.30`, ... (shade, specular, pixelight, reflection, terrain) in steps of 10.

### `CShadeShaderArgs` (6,213 configs; the standard material)

| Member | Value | Notes |
|---|---|---|
| `.1` | COLOR | tint; `0xFF7F7F7F` in 3,646 |
| `.2` | ColorMap | always 0 |
| `.5` | FLOAT | 0.0 in 6,116, 1.0 in 96, 0.6 in 1 |
| `.6` | COLOR | `0x00FFFFFF` in 6,004 (white, alpha 0) |
| `.10` … `.15`, `.17` | group 1: texture, UV map, scale ×2, offset ×2, rotation | texture non-null in 6,096: the **base (diffuse) map** |
| `.20` … `.25` | group 2 | non-null in 3,550: second layer (names `concrete`, `wood`, light/shadow maps) |
| `.30` … `.35` | group 3 | non-null in 1,142 |
| `.40` … `.45` | group 4 | non-null in 169: names `glow`, `noise`, `neon` (self-illumination / detail) |
| `.50`, `.51` | FLOAT | 10000.0 in 6,209: probably a distance pair; unknown |

### The other classes (members and roles)

| Class | Texture groups and other members | Slot roles established |
|---|---|---|
| `CSpecularShaderArgs` (787) | `.1` float, `.8` float (10 to 120: probably a shininess), `.9` colour; groups `.10`, `.20` (with colour `.20` first, group members `.21`…`.26`, `.28`), `.30` | `.21` = base colour map (names `base`, `ingame`, wall/metal), `.10` = gloss/specular map (300 of 431 names end in `_g`, 301 are DXT5), `.30` = illumination (`il`, `metal`) |
| `CPixelightShaderArgs` (239) | `.1` colour, `.5` float, groups `.10`, `.20`, `.30`; `.40` colour, `.42` float (10 to 80) | `.10` = base map, **`.20` = normal map** (178 named `normalmap`) |
| `CReflectionShaderArgs` (362) | `.1` colour, **`.2` = texture**, `.5`, `.6` floats (`.6` = 90.0 in 356), groups `.10`, `.20`, `.30` (always null) | **`.2` = environment cube map** (all 353 are cube textures), `.10` base map, **`.20` = normal map** |
| `CRefractionShaderArgs` (38) | `.1` colour, `.3`, `.10` floats, `.11` texture, `.12` UV map, `.13`–`.16` floats, group `.20`, `.30` BOOL | `.11` = normal / bump map (names `nm`, `bump`) |
| `CTerrainShaderArgs` (289) | **`.1` texture** with `.2` UV map and `.3`–`.6` floats; layer groups `.10`, `.20`, `.30`, `.40`, `.50`, `.60`, `.70`, each with a COLOR (`.16`, `.26`, `.36`, `.46`, `.56`) in place of the rotation float | `.1` = **blend mask** (names `mask`, 255 of 289 have flags `0x20`, DXT3 or 32-bit); the layers are ground / rock / stone / concrete maps |
| `CBlendShaderArgs` (29) | `.1` colour, `.2` ColorMap; three or four groups `.10`, `.20`, `.30`, `.40` with two BOOLs after the UV map | blend of 3–4 layers (`rock`, `ground`, `drip`) |
| `CWaterShaderArgs` (52) | `.1` colour, **`.2` texture** (names `waterreflection`, `cavereflection`), `.3`, `.6`, `.7`, `.8`, groups `.10`, `.20` (`01nm`, `bump`), many wave floats `.22`…`.63` | `.2` = reflection image (not a cube map), `.20` = normal map |

Complete member lists are in `tools/re/mtr_verify.py` output and in the type table of any file that holds such an object (the member numbers are stable across files).

### Texture slots (evidence)

Names are the last `_` token of the file name without digits; formats are `.tex` format codes (`tex.md`): 7 = DXT1, 8 = DXT3, 9 = DXT5, 0/2/6 = 24-bit, 1/3/4/5/11 = 32-bit.

| Slot | Referenced textures | Reading |
|---|---|---|
| Shade `.10` (6,096) | formats DXT1 4,613 / DXT5 845 / DXT3 230 | base map |
| Pixelight `.20` (229), Reflection `.20` (159), Refraction `.11` (38), Water `.20` (42) | formats 24-bit (0, 2) and 32-bit (1) for 381 of 468; names `normalmap`, `nm`, `01nm`, `bump` | normal maps |
| Reflection `.2` (353) | DXT1, flags `0x23` in 353 of 353 | cube map |
| Terrain `.1` (289) | DXT3 196, 32-bit 63; name `mask` | blend mask |
| Specular `.10` (431) | DXT5 301; name `g` for 300 | gloss / specular map |

### UV map ids

The `CShaderArgValUVMap` value is a **UV map id**, matched against the per-slot UV map ids of the mesh surface (`bmf.md`, surface members 12 and 14): in 6,134 of 6,169 shade configs on surfaces, every UV id used by a non-null texture is in the surface's list (for example surface list `[3, 4, 5, 6]`, material using 3 and 4). Typical ids are 3, 4 and 5; 0 for unused slots. The 35 exceptions are not analysed.

## Modifiers

`CShaderArgs.1` is a `CShaderModifierList` with one member, a list of modifier objects (references). The modifiers **animate a parameter**:

| Class | Members | Count |
|---|---|---|
| `CConstantShaderModifier` | `CShaderModifier.1` = `EPlatform`; `.1` source, `.2` target (both `IDENT`s, names); `.3` → a value wrapper (for example a colour) | 685 |
| `CFloatGraphShaderModifier` | `EPlatform`; `.1` source (empty in 626), `.2` target, `.3` → a **graph**, `.4` float, the period in seconds (3.0 in the sample), `.5` a value wrapper | 644 |
| `CGradientShaderModifier` | `EPlatform`; `.1` source (empty in 143), `.2` target, `.3` a list of (position, ARGB colour) keys, `.4` the period, `.5` a value wrapper | 150 |

**The target is an argument's display name (T04-070).** An `IDENT` is stored as a name; the "numeric ids" 0/4/20/30/56 read earlier were indices into the file's name table. `.2` is the name under which the arguments class shows the member it overwrites, `.1` a source name a model may hand a value down under (see below). The names are those of the arguments classes' own member tables (`Shaders.dll` metadata), case as stored:

| Class | Display name → member |
|---|---|
| `CShadeShaderArgs` | `constant color` `.1`, `color map` `.2`, `illumination` `.6`; `0 texture` `.10`, `0 uvmap` `.11`, `0 stretch U`/`V` `.12`/`.13`, `0 offset U`/`V` `.14`/`.15`, `0 rotation` `.17`; `N texture`, `N uvmap`, `N stretch U`/`V`, `N offset U`/`V` for N = 1, 2, 3 at the groups `.20`, `.30`, `.40` (+0 … +5); `fade start`/`end` `.50`/`.51` |
| `CPixelightShaderArgs` | `constant color` `.1`, `bump strength` `.5`; `diffuse texture`, `diffuse uvmap`, `diffuse stretch U`/`V`, `diffuse offset U`/`V`, `diffuse rotation` at `.10` … `.17` (the shade class's group 0 layout); `normal/gloss map` `.20` and `normal uvmap`, `normal stretch`/`offset U`/`V` at `.21` … `.25`; `height map` `.30`, `height bias` `.31`; `specular color` `.40`, `specular power` `.42` |

| `CWaterShaderArgs` (T04-076) | `constant color` `.1`, `reflection texture` `.2`, `fresnel term` `.3`, `flatness distance` `.6`, `wave strength` `.7`, `ripple bias` `.8`; `shade mask texture` `.10`, `shade mask uvmap` `.11`; `bump map` `.20`, `bump uvmap` `.21`, `bump stretch U`/`V` `.22`/`.23`, `bump offset U`/`V` `.24`/`.25`, `bump rotation` `.27`, `bump scattering` `.28`; `N wave height`, `N wave length`, `N wave direction`, `N wave offset` for N = 1 to 4 at the groups `.30`, `.40`, `.50`, `.60` (+0 … +3) |
| `CTerrainShaderArgs` (T04-076) | `N layer color`, `N layer texture`, `N layer uvmap`, `N layer stretch U`/`V`, `N layer offset U`/`V` for N = 1 to 5 at the groups `.10` … `.50` (`N layer rotation` for 1 to 3); `N shade texture`, `N shade uvmap`, `N shade stretch U`/`V`, `N shade offset U`/`V` for N = 1, 2 at `.60`, `.70`; `mask uvmap` `.2` |
| `CSpecularShaderArgs` (T04-142) | `diffuse gloss` `.1`, `specular power` `.8`, `specular color` `.9`; `detail texture` `.10`, `detail uvmap` `.11`, `detail stretch U`/`V` `.12`/`.13`, `detail offset U`/`V` `.14`/`.15`; `diffuse color` `.20`, `diffuse texture` `.21`, `diffuse uvmap` `.22`, `diffuse stretch U`/`V` `.23`/`.24`, `diffuse offset U`/`V` `.25`/`.26`, `diffuse rotation` `.28`; `shade texture` `.30`, `shade uvmap` `.31`, `shade stretch U`/`V` `.32`/`.33`, `shade offset U`/`V` `.34`/`.35` |
| `CReflectionShaderArgs` (T04-142) | `reflection color` `.1`, `reflection texture` `.2`, `fresnel term` `.5`, `fresnel angle` `.6`; `shade texture` `.10`, `shade uvmap` `.11`, `shade strength` `.12`, `shade stretch U`/`V` `.13`/`.14`, `shade offset U`/`V` `.15`/`.16`; `bump map` `.20`, `bump uvmap` `.21`, `bump stretch U`/`V` `.23`/`.24`, `bump offset U`/`V` `.25`/`.26`, `bump strength` `.27`; `height map` `.30`, `height bias` `.31` |

The refraction class (`CRefractionShaderArgs`) has `refraction color`, `distortion bias` and the bump map's names as the water class (`bump offset V` and so on). Names are matched without regard to case; a misspelt target in the data (`bump ofset V` in `NewRiver.mdl`'s refraction config) names nothing.

### Water (T04-076, from the water shader's code and the shipped `WaterShader_*` programs in `Bin/GPU-Programs.asm`)

Every frame, after its modifiers, the water shader clamps its arguments: wave lengths to at least 0.01, wave heights
to at least 0, the flatness distance to at least 1, the wave strength and the ripple bias to 0 … 2, the fresnel term
and the bump scattering to 0 … 1. The waves are drawn (the "wavy" program) when the strength is above 0 and a height is
not 0. Per vertex, in the mesh's own space:

- the weights of the four waves are the strength, except on a mesh with skinning weights, whose four weights (as the
  program swizzles them) times the strength are used: a static mesh such as a river uses the strength alone;
- each amplitude is height × weight × `clamp(1 − distance(eye, vertex) / flatness, 0, 1)`;
- with `d` a wave's direction in degrees, its phase is `(x cos d + z sin d − offset) / length`, taken modulo 1 and
  turned into an angle from −π to π (the program evaluates sine and cosine by series);
- the vertex moves along its normal by the sum of amplitude × sine; the normal's `x` and `z` lose the sum of
  amplitude × cosine times the **sum of the four directions** `(cos d, sin d)` (one factor for all four), and the
  normal is renormalised;
- the bump map's coordinates are the mesh's own mapped by stretch, offset and turn (the same 2×3 mapping as a shade
  texture's, the turn about the texture's centre) minus 0.01 × the normal's `(x, z)`;
- the reflection is projected from the clip position moved by −0.75 × the normal's `(x, z)`.

Per pixel (the pixel shader 2.0 program): the bump map is read at its coordinates and at those coordinates swapped and
times 0.75; the two are mixed, the plain one weighted `1 − 0.75 × scattering`, and turned from 0 … 1 into −1 … 1; the
reflection is read at its projected position plus that times 0.1 × the ripple bias (in screen units); the shade mask
times the vertex colour (the light probe times the constant colour; alpha the fresnel factor `1 − fresnel term ×
(n · v)` times the colour's alpha, times a fog factor) times the reflection times 8 is the result. The flat program
(no waves) passes the normal unchanged.

### Blend layers (T04-133, from the shipped `BlendLayersShader_*` programs in `Bin/GPU-Programs.asm`, `shaders.md` and the retail materials)

`CBlendShaderArgs`: `.1` colour; the texture groups `.10`, `.20`, `.30` are texture, UV map (+1), **mask** (+2),
**mask as shade** (+3), stretch U/V (+4, +5), offset U/V (+6, +7), rotation (+9); `.40` is texture, UV map, stretch U/V
(+2, +3), offset U/V (+4, +5). The mask-as-shade switch is also set on textures that are no mask, where it does nothing.

The surface is lit and coloured as the shade class: colour x light x 4 (x 2 when full bright), in stored values. With
`Tn` the texture of slot `n`:

- slot 1 is a mask: the surface is `T2`, its opacity `T1.a x T2.a x colour.a`;
- slot 2 is a mask: the surface is `T1` with `T3` laid over it by `T2.a x T3.a`, its opacity `T1.a x colour.a`;
- slot 3 is a mask (with slot 1): `T4` is laid over `T2` by `T3.a x T4.a`;
- a mask that is a shade, and a texture no mask lays over anything, multiply the result by twice their colour.

The class is the only config of 18 of the 28 retail models with it (the swamp's banks, the snowy rocks and mountain,
the lava falls, a canyon part, a waterfall, the grass edges of wooden platforms, which no level places) and a later one
of 10 (`cave_16`, 7, over a terrain config; the `dm_towers` towers, 3, over a shade config).

**Argument names (inferred).** `N texture`, `N stretch U` and so on with N counted from 0 as in the shade class: the
towers' configs have `2 texture` and `2 uvmap` modifiers where slot 3 is empty (their lightmap as a shade), and the lava
scrolls `0 offset V` and `2 offset V`, its two pictures, not its mask.

### Refraction (T04-078, from the refraction shader's code and the shipped `RefractionShader_*` programs in `Bin/GPU-Programs.asm`)

Members of `CRefractionShaderArgs` (display names from the string table of `Shaders.dll`; numbers checked against the
retail glass, bottle, teleporter, `NewRiver.mdl` and `Water_01/Water.mdl` materials): `.1` `refraction color`, `.3`
`distortion bias` (clamped to −2 … 2, default 1), `.10` the ripple strength (clamped to −2 … 2, default 1; its display
name was not found), `.11` `bump map`, `.12` its UV map, `.13`/`.14` `bump stretch U/V`, `.15`/`.16` `bump offset U/V`,
`.20` `shade mask texture`, `.21` its UV map, `.30` a flag: the surface is bent alike from both sides.

Before drawing, the shader projects the eight corners of the object's bounds. It discards a corner
when its homogeneous coordinates fail `z >= -w`, using the projection supplied to the CPU shader.
With two or more discarded corners, the source is the entire current viewport. Otherwise, form
the rectangle from the remaining corners after projecting to viewport pixels, truncating to
integers and clipping to the viewport. With `p` the area of that source rectangle, the strength is
`min(p − 1024, 4096) / 4096`. At zero or below, skip the refraction draw. The bump map is used
when present with a valid UV identifier and the magnitude of the strength-scaled ripple is at least 0.001. The flat
program is used otherwise. Without a shade mask, bind a mid-grey texture.

Per vertex: the normal and position in view space; `f = max(n · v, m)` with `m` −1 for a two-sided surface, else 0;
the colour is `0.5 + (refraction color − 0.5) × f²` (grey at a grazing angle), its alpha the colour's alpha times the
strength. The clip position minus the view normal's `(x, y)` × `f` × distortion × strength gives the picture's
coordinates (`x × 0.5 + 0.5 w`, `−y × 0.5 + 0.5 w`, then into the rectangle); the ripple is `f²` × strength × a tenth
of the ripple strength, times `w`.

Per pixel: the bump map's texel turned from 0 … 1 into −1 … 1, times the ripple and the mask's alpha, moves the
picture's coordinates; the result is the colour × the shade mask × the picture × 4, its alpha the colour's alpha ×
the mask's. Mid grey colour and mask leave the picture as it is. The program notes that the distortion should fade
near the clip planes and does not: close to the eye a surface bends the picture a long way.

#### Refraction copy and its edges (T04-081)

- Copy the projected source rectangle from the picture as it stands at the time of this
  refraction draw. Scale it to fill a scratch texture. Each draw updates the copy, including
  when two draws reuse the same scratch texture dimensions.
- Size each scratch axis independently. For a source span `s > 1` pixels, take the largest
  power of two strictly below `s`, divide by `2^m` with integer truncation, then clamp the
  result to 32–1024 pixels. A one-pixel span gives 32. The quality variable
  `sha_iRefractionMip` supplies `m`, limited to 0–3, with a shipped initial value of 0.
  The copy stretches to the full scratch texture. The Direct3D backend requests a linear
  stretch if its device reports both linear stretch capabilities, and the default stretch
  filter otherwise.
- Convert projected viewport coordinates to rectangle UVs by subtracting the rectangle
  origin and dividing by its source width and height. The bump offset is in those normalized
  units. Sample with linear minification and magnification, no mip filtering, and clamp to
  the scratch texture edge. Once a displaced UV goes outside the copied rectangle, it samples
  the corresponding edge of that rectangle. This is the edge of the entire picture only when
  the source rectangle is the full viewport. [Direct3D 9 clamp behavior](https://learn.microsoft.com/en-us/windows/win32/direct3d9/clamp-texture-address-mode)

**Test vectors.** A source starting at (100, 60) with span 300×128 uses a 256×64 scratch texture
at `m = 0`, or 128×32 at `m = 1`. The viewport pixel (250, 124) maps to (0.5, 0.5).
After an offset of (0.6, 0), a sample at (1.1, 0.5) reads the copied rectangle's right edge.
With two corners outside the clip test, a 1920×1080 viewport becomes the source and uses
1024×1024 scratch storage at `m = 0`.

**Evidence.** Static inspection of the local `decomp.zip` export of `CRefractionShader::Exec`,
the Engine draw-port copy, and the Direct3D backend, checked against the installed PE instructions
and sampler tables and the retail GPU program. The background sampler requests engine address
code 0x51 and filter code 0xcb. On the checked Direct3D build those map to clamp and linear
minification and magnification, with mip filtering off.
`Shaders.dll` SHA-256 `de7652d61f5af2ec8b218b902d09820b3ef76c1d796f23d66a31ea35374fd642`.
`GfxD3D.dll` SHA-256 `88749b79be36f0c0dccb623c4f1712685b5af603b451e25ed3c5029bedcdf3ed`.
An offscreen Direct3D 9 check used the 300×128 source rectangle above, with green on its left
half, blue on its right half and red beyond the rectangle. At (0.25, 0.5) the scratch sample
was green (ARGB `ff25bc91`). At (1.1, 0.5) it was blue (`ff3055e0`), while the equivalent
unclamped location in the full frame was red (`ffa02010`). This checks the crop and sampler
with synthetic colors. The close-up game comparison in `2_6_BossArena` remains open.

Graph classes seen: `CSineGraph`, `CStepUpGraph`, `CStepDownGraph`, `CStepGraph`, `CLinearGraph`, `CValueGraph`, `CRandomGraph`. Base members: `CGraph.7` stretch Y (the result's factor), `.8` stretch X (the phase is divided by it), `.10` a change counter. A control point is `CControlPoint.3` → a `Vector2f` (x, y). The classes' own members: `CLinearGraph.1` a frequency, `.2` the points; `CSineGraph`, `CStepUpGraph`, `CStepDownGraph` `.1` two points; `CStepGraph` `.1` two points, `.2` the step count; `CRandomGraph` `.3` a seed, `.4` two points; `CValueGraph` `.1` one point.

**What a graph gives (T04-070, from the original's code).** With `x` the phase over stretch X, (x0, y0) and (x1, y1) the first two points, and the result times stretch Y:

- **Sine**: `y0 + (y1 - y0) * sin(2π (x - x0) / (x1 - x0))`.
- **Step up / step down** (one code): `y0` before `x0`, `y1` from `x1` on, a straight line between.
- **Step**: `y0 + trunc((x - x0) / ((x1 - x0) / n)) * (y1 - y0) / n` for `n` steps.
- **Random**: draw `trunc((x - x0) / (x1 - x0) + seed)` picks a number `r` in [0, 1) from the engine's random table; `y0 + (y1 - y0) * r`.
- **Value**: its point's `y`.
- **Linear**: `y0` at or before the first point (or with one point), the last point's `y` at or after the last; between, `x` is wrapped `x0 + fmod((x - x0) * frequency, span)` and the segment it falls in is interpolated (an `x` on a segment's end takes the earlier segment; two points at one `x` give their average).

A gradient gives the first key's colour before the first key, the last key's after the last, and interpolates between.

**The clock.** `phase = fmod(t, period) / period` (0 for a period of 0), with `t` the animation clock in seconds (32.32 fixed point in the engine). A modifier's value replaces the stored argument, it is not added.

**The modifier mechanism (T01-059: `Engine.dll`, read in full).** Every modifier's `ApplyModifications` ends by calling `shaModifyValue(IDENT, IDENT, CShaderArgumentValue*)`, a generic function backed by a per-frame **override stack** (grown and popped around a shader's use, `shaPushModifiers`): it asks the new value's own `mdGetDataType()` and searches the current stack frame for an existing entry whose id matches the *first* `IDENT` and whose stored type matches; whatever code later reads a shader argument presumably checks this same stack for an override before falling back to the stored constant. `CConstantShaderModifier` pushes a fixed value (its own `.3`) every time; `CFloatGraphShaderModifier` first computes `phase = fmod(now, .4) / .4` (confirming **`.4` is the cycle's period in seconds**, matching the sample value 3.0), evaluates the graph at that `phase` (a virtual call), and pushes the result. Both pass their `.1` and `.2` as the two `IDENT` arguments. **Resolved by T04-070:** when `.1` is a name and the frame already holds an entry under it of the same type (one an outer model handed down), that entry is renamed to `.2` and the modifier's own value is dropped; otherwise the value is pushed under `.2`. When a shader runs, its arguments object reads each member through its display name, taking an entry of that name and type from the frame (the rendering pushes a frame per shader, starting from a copy of the outer one).

**Which value wins, and what pushes frames (T04-077).** The frame is searched from its first entry, so the first value of a name and type wins: an outer frame's value beats the material's own modifier on the same name, and within one list an earlier modifier beats a later one. Drawing a model instance pushes its own list (`CModelInstance.4`) first, then each mesh's lists (`CRenderMesh.6`, `CRenderMeshSurface.17`: one entry in all the retail data), then the shader config's own. The common members read through the names `blend type` (`.1`), `depth compare` (`.2`), `alpha test` (`.5`), `alpha threshold` (`.6`), `double sided` (`.7`) and `full bright` (`.8`) (the `sp_eBlendType`, `sp_bAlphaTest`, `sp_fAlphaThreshold`, `sp_bDoubleSided`, `sp_bFullBright` member strings of `Shaders.dll`). In the retail worlds the instance lists hand down mostly `full bright` (17,858 entries), `constant color` (4,287: the palms' and tree tops' darker colours), `diffuse color`, `0 texture` (external textures), gradients under `flare_color`, `glasscolor`/`glasscolormip`, `lampcolor`, and the terrains' `col1` … `col5`, which the terrain materials rename to `N layer color`; the leaves materials rename a placement's `LeavesColor` to `constant color` and carry their own constant for it. An oven modifier in the same list pushes the lightmap under its own name (`3 texture`, `2 shade texture`, `shade texture`, `LightMap`); some model materials rename that name to `Ignore Texture` or `Null`, which drops the lightmap for them. A material whose argument reads another name takes the lightmap by renaming the oven's name to it (`LightMap` to `3 texture`: scenery and waterfall models of `01_Mdigbo`); renamed to a name no argument has, it is dropped (T04-079: in `1_1_jungle` the boulders falling in the waterfalls of `architecture/scenery_24` rename `3 texture` to `LightMap` under an oven that pushes `3 texture`, so it is drawn full bright without its lightmap).

### Several configs (T04-071, from the engine's preset code and the shader classes' code)

When the engine finishes loading a preset it drops every config whose platform mask lacks the PC bit (bit 0). Drawing
the preset then runs **every config that is left, in order, each as its own pass** over the same geometry: each config
sets its own blend type, depth compare, alpha test and two-sidedness, its own textures and its own program. A later
config is not an alternative to the first but a layer over it: in the retail data almost every later config is
blended (`0x1F8` and `0x1F5` most of all, then `0x1F7`, `0x1F6` and alpha-tested `0x1F4`), the commonest pairs being two
shade configs, a reflection or a specular config after a shade or normal-mapped one, and a reflection before a shade
one. The depth compare (`.2`) of every retail config is `0x2A`; the engine's comparison table maps `0x29`, `0x2A`,
`0x2B` to Direct3D's `LESS`, `LESSEQUAL` and `EQUAL`, so a later config lands on the pixels the first one drew. A
config without a texture in a slot binds the engine's default texture of that slot's kind: mid grey (128, opaque) for
colour maps, the flat normal for normal maps, transparent grey and black for the others. A first config of the
specular or reflection class is no exception: it is drawn by its own program like a later one, depth written when
unblended (T04-082).

**The two sides of a see-through surface (T04-167).** A config that has two sides and writes no depth is drawn twice, first the
side turned away from the eye, then the one turned to it, so the near side always lies over the far one whatever the
order of the triangles. One that writes its depth is drawn once with both sides; so is the refracting material.

### Specular (T04-071, from the specular shader's code and the shipped `SpecularShader_*` programs in `Bin/GPU-Programs.asm`)

Members of `CSpecularShaderArgs` as the shader reads them: `.20` the colour (default `0xFF000000`), `.21` the diffuse
map with UV map `.22`, stretch `.23`, `.24`, offset `.25`, `.26` and turn `.28` (the same mapping as a shade config's
base texture); `.1` the gloss attenuation (default 0.5, clamped to 0 … 1); `.9` the highlight colour (default
`0xFF7F7F7F`, its alpha forced to 255); `.8` the exponent (default 10, clamped to 1 … 127); `.10` the detail map (its
alpha is the gloss map) tiled by `.12` … `.15`; `.30` the shade map tiled by `.32` … `.35`.

Per model the engine folds the lights around it into one **average light**: its direction is the sum of the
directions towards each light weighted by the light's brightness (red × 72 + green × 152 + blue × 33, out of 256; a dark
light by one minus that), normalised; its colour is the sum of the additive lights' colours, each times how much it
faces that direction (at least 0), capped at 255 per channel, then darkened by each dark light alike. Without a light
the direction is −Z and the colour black. The vertex program evaluates the model's light probe at the normal and
multiplies it by the colour (a constant half light when full bright), and forms the half vector of the average light's
direction and the unit vector towards the eye, in the model's space. The pixel program (2.0) multiplies the diffuse
texel by that colour and by the detail texel, adds the highlight `pow(saturate(n · h), exponent)` times the detail's
alpha times the highlight colour times the average light's colour times `diffuse × gloss/2 + (0.5 − gloss/2)`, then
multiplies by the shade texel and by 16 (the neutral greys of the detail and shade maps make that the shade program's
four). The alpha is the diffuse alpha times the colour's alpha (and the translucent fog factor, squared).

### Normal-mapped (T04-134, from the normal-map shader's code and the shipped `PolyBumpShader_*` programs in `Bin/GPU-Programs.asm`)

Members of `CPixelightShaderArgs` as the shader reads them: `.1` the colour, `.5` the bump strength (default 1, clamped
to 0 … 1), `.10` to `.17` the diffuse map and its mapping (a shade config's base texture's), `.20` the normal map tiled by
`.22` … `.25`, its alpha the gloss, `.30` a height map with its coefficient `.31` (default 1, clamped to 0 … 2), `.40` the
highlight's colour (default `0xFF7F7F7F`) and `.42` its exponent (default 10, clamped to 1 … 127). The class does not
read the "full bright" switch. The Colt, the double shotgun, the serious bomb and Serious Sam's own body are drawn with it.

The light around the model is split in two: the average light (see "Specular"), and the light probe **with that average
light taken out**. The probe's rest is evaluated at the smooth normal per vertex; the average light shines per pixel on
the normal map's normal (its two sideways components times the bump strength, renormalised). The sum times the colour
times the diffuse texel times 4 is the lit surface. The highlight is `pow(saturate(n · h), exponent)` with the bumped
normal, times the gloss, the highlight's colour and the average light's colour, times 4, added on top. The alpha is the
diffuse alpha times the colour's. With a height map (and bump strength times coefficient above 0) both maps' coordinates
move as in the reflection's parallax variant.

### Reflection (T04-071, from the reflection shader's code and the shipped `ReflectionShader_*` programs in `Bin/GPU-Programs.asm`)

Members of `CReflectionShaderArgs` as the shader reads them: `.1` the colour (default `0xFF7F7F7F`), `.2` the cube map,
`.5` the fresnel term (clamped to −1 … 1), `.6` the angle (default 90, clamped to 0 … 90), `.27` the bump power
(default 1, clamped to 0 … 2), `.20` the bump map tiled by `.23` … `.26`, `.30` a height map with its coefficient `.31`
(for the parallax variant), `.12` the shade strength (default 0.5, clamped to 0 … 1) and `.10` the shade map tiled by
`.13` … `.16`.

The vertex colour is the light probe at the normal (a constant half light when full bright) times the colour; its alpha
is the colour's alpha times `max(n · e, 0)² × (angle / 90 × fresnel) + (1 − fresnel when the fresnel is above 0,
else 1)`, `e` the unit vector towards the eye, times the fog factor. The pixel program reads the bump map, turns it from
0 … 1 into −1 … 1, scales its two sideways components by the bump power, normalises it and turns it into the world by
the surface's tangent frame; it mirrors the vector towards the eye in that normal and reads the cube map in that
direction with its Z negated (the cube's faces are Direct3D's). The result is the cube texel times the vertex colour
times 4, or, with a shade map, times the mix of mid grey and the shade texel by the shade strength, times 8; the alpha
is the bump map's alpha (the gloss; 1 without a bump map) times the vertex alpha. Without a cube map the cube is white.

The bump map's texels are directions, read as stored (not as sRGB colours). The **height-map (parallax) variant** (T04-083)
is used when `.30` names a texture and the bump power times the coefficient `.31` (default 1, clamped to 0 … 2) is
above zero: the two channels of the height map, read at the bump map's coordinates, times 0.04 times that product plus
-0.02 times it, multiply the unit vector towards the eye in the surface's frame (tangent along `u`, bitangent along `v`;
only the two sideways parts), and the sum is added to the bump map's coordinates and to the shade map's. It needs a
bump map. The frame is the mesh's tangent stream (a unit tangent and the bitangent's sign, in 120 of the 353 retail
surfaces) when the surface has one. Of the puppets of `1_1_jungle` and `1_2_ApproachingVillage` none has a height map;
the weapons' (the minigun's), the tank's, the spider mechs', the scorpion soldiers', the cars', the player models' and
the power-ups' have.

## Reader invariants

1. A preset is valid only if every config's shader reference is an external reference (or the file fails loudly) and its arguments object is one of the eight classes.
2. Resolve texture slots through `EXOB`/`RFIL`: a non-null texture value is an external `.tex`; fail on an id that is neither external nor an object.
3. Treat `CShaderPreset.2` as optional (null, external `.mat`, or embedded).
4. Use the UV map id to choose the mesh's UV stream by id (`bmf.md`), not the slot position.
5. Unknown wrapper or graph classes must fail the file, not be guessed.

## Test vector

`Content/SeriousSam2/Models/Enemies/Tank/Sources/ShaderPresets/TankGeneral_Skin_Lod01.mtr` (2,740 bytes): `RFIL` lists `Bin/Shaders.module` and `Content/SeriousSam2/Models/Enemies/Tank/Textures/Body.tex`. `EXOB`: object 2 (module, flags **1010**, type id 13) and object 4 (the texture). One `CShaderPreset`: `.1` has one config: shader → object 2, arguments → object 3 (`CSpecularShaderArgs`), platform `0x3`; `.2` null; `.3` 255. Arguments: blend `0x1F4`, depth compare `0x2A`, common `.5` = 0, `.6` = 0.5, `.7` = `.8` = 0, no modifiers; `.1` = 0.5; `.8` = 30.0; `.9` = `0xFF7F7F7F`; group `.10` with a null texture, UV map 0; colour `.20` = 4286277696 (`0xFF7B6840`); group `.21` with the texture of object 4 (`Body.tex`), UV map **1**, scales 1.0, offsets 0.0; `.28` = 0; group `.30` with a null texture.

## Open questions

- What the shader classes compute and how a class picks a program stays T01-020 (needs `Shaders.dll`, not decompiled here). **Answered by T01-059** for the rest: the blend types now trace to real Direct3D `SetRenderState(D3DRS_SRCBLEND/DESTBLEND, ...)` calls through a confirmed 8-entry table ("The blend mechanism" above) — the table's own `0x1F7` entry (src = dst) independently confirms `pfx.md`'s additive reading; `ColorMap` is confirmed to be an `IDENT`, always the "no identifier" sentinel in retail data, not a plain unused int; the modifier/graph mechanism (`shaModifyValue`, the override stack, the graph's time/period evaluation) is read in full. Still open: the named D3D blend factor behind each engine-internal code (the second lookup table's address was not found), the common bools' exact rule, the per-class unexplained floats (`.50`/`.51`, `.5`, ...), (which argument a modifier names is answered: "Modifiers" above).
- ~~Whether presets with several configs choose by platform or by quality~~: neither, every PC config is drawn as a pass (T04-071, "Several configs").
- Colour byte order (the top byte is alpha); not newly resolved.
- What the engine draws for surfaces without a preset (88 in `.bmf`, see `bmf.md`).
