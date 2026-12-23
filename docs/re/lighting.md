# Lighting: baked and dynamic light, light types, shadows, ambient (T01-045)

- **Roadmap task:** T01-045
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for what is stored (the light members and their copies, the baked shadow buffers, the lightmap chain, the one GI object) and for the size, count and value statistics; **medium** for the meaning of the unnamed light members (taken from the editor's help text, the value types and ranges, and the order of the properties); **high** for the three light flags, for `EntityShadowType` and, unless "Run-time rules" says otherwise, for how the renderer combines the layers (T01-079, read from the engine).

Prerequisites: `wld-lighting.md` (the entities, sources, the lightmap chain and the light list; this page does not repeat them), `wld-geometry.md` (model instances), `mtr.md` and `shaders.md` (modifiers, `CalcLight` and `FullBright` variants, the nine SH constants), `help-digest.md` (the editor help the property names come from).

## Summary

A level is lit in **two layers**:

1. **Baked light.** The editor bakes every light that has "affects light-map" set, together with its shadows and a directional **ambient occlusion** term, into one **lightmap texture per model instance** (18,392 instances, 18,679 textures, stored inside the world file). A lightmapped instance is almost always drawn with a **constant BOOL shader modifier** next to the lightmap modifier (17,799 of 18,392), which fits the "full bright" shader variant: the baked colour is the lighting, no run-time light is added.
2. **Run-time light for dynamic things** (the player, enemies, props that move, projectiles, effects). All 11,438 lights stay in the world as entities and in the light list, because moving objects cannot be baked. Each light carries an intensity multiplier for dynamic surfaces ("dynamic lighting intensity"), and the shaders of lit materials take **nine spherical-harmonics ambient constants** plus a light direction (`shaders.md`).

**Shadows** are therefore baked for the static world. For *dynamic* objects under a **directional light** the world stores a **baked shadow buffer** (`CShadowBuffer`): a 16-bit depth map of the static scene seen from the light, 40 of the 89 directional lights have one. Moving things also cast a run-time shadow onto the level (a disc or a projected outline, `ren_iDynamicShadowQuality`; T05-100, T04-011), which is separate from the buffer.

**Ambient** comes from three places: an *ambient colour* on each light (applied inside a directional light's box, scaled in the lightmap bake by an "ambient brightness" setting), the **ambient occlusion** baked into lightmaps (a half-resolution mask is kept as editor data), and the SH ambient constants of dynamic objects. The world holds no per-object or per-cell SH data: the light grid is only a spatial index of the lights, and the single **GI cube** object (`CCubeGISHC`, one in the whole game) holds nine zero vectors. So the SH ambient of a dynamic object must be **computed at run time from the lights** (inferred).

## Evidence

`tools/re/shading_verify.py` (read-only, `SS2_DATA_DIR`; about 20 minutes) over all 59 worlds; the printed result is `lighting-tables.md`. The editor's help (`Help/SeriousEngineTools.chm`, pages "Entities", "Texture oven", "Ambient occlusion", read for this task; described in our own words here) names the light properties and what they do. Where this page maps a stored member to a property name, the **mapping rests on the value type and range and on the order of the help text**, and the confidence says so.

## Light types

| Kind | Entity | Count | How the data tells them apart |
|---|---|---|---|
| Omnidirectional point light | `CPointLightEntity` | **10,263** | cone and soft angle both 360° |
| Spot light | `CPointLightEntity` | **1,086** | cone angle below 360° (pairs of cone and soft angle in degrees, most common: 22/49 in 152 lights, 60/120 in 132, 45/90 in 78, 20/35 in 72, 10/20 in 48) |
| Directional light | `CDirectionalLightEntity` | **89** | a separate entity: parallel rays inside an oriented box |

A "spot" is a point light with a cone; there is no separate spot class. 4,046 point lights have a parent entity (a static model in nearly all) and move with it; the others are root aspects.

### Point light record (`CPointLightProperties`, 11,349 records)

| Member | Type | Meaning (help name) | Values in the game | Confidence |
|---|---|---|---|---|
| `.1` | COLOR | diffuse colour | 40+ distinct | high (copied to the source) |
| `.2` | COLOR | ambient colour | 0 in nearly all | medium |
| `.3` | FLOAT | **hot spot**: metres from the centre with full strength | 0 to 373.8; **0 in 5,018** lights | medium |
| `.4` | FLOAT | **fall-off**: metres from the centre where the light reaches zero (not added to the hot spot, T01-079) | 0.36 to 3,000; at most 10 in 6,575 lights | medium |
| `.18` | INDEX | **cone angle** in degrees (full strength inside) | 0 to 360 | high (source holds the same angle in radians) |
| `.19` | INDEX | **soft angle** in degrees (zero at its edge) | 8 to 360 | high (as `.18`) |
| `.21` | FLOAT | **near clip plane**: no shadows are cast inside this distance | 0.1 in 9,551, 0.01 in 213, 0.5 in 2; **absent in 1,583** (13 worlds use a 15-member variant with `.8` and `.9` instead) | medium |
| `.7` | BOOL | **dark light** (subtracts light) | 1 in 235 | high (T01-079) |
| `.13` | BOOL | **don't cast shadows** | 1 in 20 | high (T01-079) |
| `.14` | BOOL | **affects light-map** (equals `CLightSource.5` of the source) | 1 in 11,286, 0 in 63 | high (T01-079) |
| `.16` | FLOAT | **dynamic lighting intensity** (multiplier for moving surfaces) | 1.0 in 5,937, **0.0 in 5,107**, 0.3 in 219, 0.2 in 40, 0.1 in 24, up to 2.0 | medium |
| `.11` | FLOAT | preview sphere size (editor only) | 0.008 to 6.5 | medium |
| `.12` | COLOR | preview colour (editor only, alpha set) | | medium |
| `.20` | IDENT | `empty` | | |

Notes. The unnamed second colour of `wld-lighting.md` is the **ambient colour**; `CPointLightProperties.12` is the **editor preview colour**, not a light colour. A hot spot of 0 means the light starts to fall off at the centre. **`.16` is 0 in 45 % of the lights**: if that is the dynamic intensity, nearly half of all point lights are for baking only and do not light moving objects. The three BOOLs are confirmed by code (T01-079): the entity copies `.7`, `.13` and `.14` into the source, where `.7` is what `CLightSource::IsDarkLight` returns, `.14` what `IsStatic` returns, and `.13` is what the light-map baker tests before it renders shadows. The dynamic lighting intensity is clamped to 0 to 2 when the entity creates its source. The 63 lights whose `.14` is 0 are the only ones the runtime source reports as 0 in `CLightSource.5`.

### Directional light record (`CDirectionalLightProperties`, 89 records)

| Member | Type | Meaning (help name) | Values | Confidence |
|---|---|---|---|---|
| `.1` | COLOR | diffuse colour | | high |
| `.5` | COLOR | ambient colour (applies inside the box) | | medium |
| `.2`, `.3`, `.4` | FLOAT | **width, height, depth of the influence box** (the rays run inside it) | 22.5 to 20,000 | medium |
| `.7` | BOOL | dark light | **0 in all 89** | medium (never used, as expected) |
| `.8` | BOOL | **don't cast shadows** | 1 in 22; **none of those 22 has a shadow buffer, and all 40 buffers sit on lights where it is 0** | medium |
| `.14` | FLOAT | **diffusion bias** (a gamma-like curve on the diffuse term) | 1.0 in 74, 0.0 in 7, others 0.5 to 1.9 | medium |
| `.12` | BOOL | probably **affects light-map** | 1 in 61; it is the near-opposite of `.8` (1 in 60 of the 67 lights with `.8` = 0, and 0 in 21 of the 22 with `.8` = 1) | low (a second member with the same number is the shadow buffer, below) |
| `.21` | FLOAT | dynamic lighting intensity | 1.0 in 86, 0.75 in 2, 3.0 in 1 | low |
| `.20` | INDEX | **occlusion map size** (the resolution of the shadow buffer for dynamic objects) | 0 in 40, 1024 in 37, 512 in 10, 1 in 2 | high for the link to the buffer width (below) |
| `.12` (second) | Ptr&lt;`CShadowBuffer`&gt; | the baked occlusion map | present in 40, null in 49 | high |
| `.9` | Ptr&lt;`CTexture`&gt; | the GI cube-map texture | 1 non-null (an embedded `CStaticTexture` in `6_5_bossarena.wld`) | medium |
| `.19` | Ptr&lt;`CCubeGISHC`&gt; | the GI object | 1 non-null (the same world) | high |
| `.10`, `.11` | FLOAT | GI scale and GI normal skew (help names) | 1 in all 89 | low |

The help says the box is the volume in which the light acts and that the **ambient colour applies to the surfaces inside it**. The boxes are large: 55 lights have all three sizes between 1,000 and 10,000, 19 between 100 and 1,000, 5 above 10,000 and 3 up to 100 (the other 7 mix sizes), so a directional light usually covers a whole area but is bounded.

## Baked light

The chain from a model instance to its lightmap, the texture formats and sizes, the ambient mask and the editor copies are in `wld-lighting.md`. What this task adds:

- **What is baked.** The editor's lightmap baker computes the light **and the shadow** of every light with "affects light-map" on, adds an **ambient brightness** term (−1 = none, 1 = double) and, when switched on, **directional ambient occlusion** (radius, blur, number of samples, fill brightness) into one texture per instance, then optionally blurs and anti-aliases it. The **ambient mask of `CAmbientMaskCache` is that occlusion map**, kept so that a re-bake does not recompute it: the help gives the mask resolution as a fraction of the lightmap size, and the game's masks are exactly **half the width and height** (precision 0.5), which agrees with `wld-lighting.md`.
- **Lightmapped instances are lit by the lightmap alone (inferred).** 18,392 instances have a lightmap; **17,799 of them (96.8 %) also carry one or more `CConstantShaderModifier` that set a BOOL parameter to TRUE** (in the four smallest worlds the parameter ids are 14, 24 and 188: 133, 126 and 95 times; the ids are shader parameter ids whose names are not in the data). 593 have none (592 of them only a single lightmap modifier). The 4,453 instances **without** a lightmap all carry constant modifiers and 174 also a gradient modifier; in the four smallest worlds the constants on them are colour overrides (parameter 187 or 198 with a COLOR). The editor help describes a per-object lightmap as "local texture plus the full-bright flag". Together with the `FullBright` and `CalcLight` shader variants (`shaders.md`) this says: **the BOOL switches the object to full bright, so the shader outputs the lightmap-modulated texture without a run-time lighting term**.
- **`EntityShadowType`** (`CStaticModelProperties.9`, a per-model setting whose value names are not stored; the enumeration has three values): **0 in 24,167 models, 2 in 1,161, 1 in 55**. Models with value 0 have a lightmap in 73 % of the cases, value 2 in 47 %, value 1 in 3 of 55. The value is not explained by the lightmap, nor by `CStaticModelEntity.12` (which spreads 0 to 36 over the value-0 models). The code settles it (T05-101, checked again in T01-079, `CStaticModelEntity`): **0** = the model has a static shadow (it is drawn when light-maps and shadow buffers are baked), **1** = a run-time dynamic shadow, **2** = neither.

## Dynamic light

- The light list `CRenderingDomain.3` and the light grid hold **all** 11,438 lights (`wld-lighting.md`), so a dynamic object can find the lights near it without the lightmap data. Each light has a **dynamic lighting intensity**; 5,107 point lights have 0 and therefore only exist for baking, and the 63 lights with "affects light-map" off are the opposite case (run-time only, inferred).
- A point light reaches to its **fall-off** distance from the centre, at full strength up to its **hot spot** (both in metres; the source stores the same two numbers as `CPointLightSource.1` and `.2`), and a spot light has a cone with a soft edge. The curve is linear ("Run-time rules").
- A directional light acts inside its box with parallel rays; a **second, ambient, colour** applies in the same box.

## Shadows

| Receiver | Source of shadow | Stored data |
|---|---|---|
| static geometry | baked into the lightmap (light plus occlusion) | `wld-lighting.md` |
| dynamic objects under a directional light | a **baked shadow buffer** of the static scene | `CShadowBuffer`, below |
| dynamic objects under a point light | none from the light's own occluders | the "near clip plane" and "don't cast shadows" members only matter for baking |
| the level under a moving thing | run-time disc or projected outline along the average light | `ren_iDynamicShadowQuality`, T05-100, T04-011 |

### `CShadowBuffer` (class 4; 40 objects in the main section of 36 worlds, 40 references)

```
CShadowBuffer : CResource
  .1  int        width in cells
  .2  int        height in cells
  .3  Matrix44f  16 floats, an affine transform: the last row is (0, 0, 0, 1)
                 (the translation sits in members 3, 7, 11)
  .4  array of width x height ints, each 0 to 65535
```

- **Depth map.** The 40 buffers hold **16-bit values** (the largest value found is 65535 and no value exceeds it); **65535 is the "nothing there" value** (probably the buffer's far plane: it is the value of the first cells of every buffer I looked at). In the 39 non-empty buffers the share of other cells is 10 % or more in 17, between 1 % and 10 % in 13 and below 1 % in 9: the buffers look like a depth image of the static geometry seen from the light (inferred from the help text and the affine matrix; the numbers alone do not prove it).
- **Sizes.** The width is 1024 (34 buffers) or 512 (6); the height equals the width in 29 buffers, and differs in 11 (for example 1024 x 704, 512 x 1280, 1024 x 1642). **The width equals the light's `.20` ("occlusion map size") in all 40 buffers.** One buffer has height 0 and a zero matrix (an unbaked placeholder: a reader must accept an empty buffer).
- **Reference.** There are 40 buffers and 40 references, from the second `.12` member of a directional light record (a record holds two members numbered `.12`: an int and the reference, a reader must not rely on member numbers alone, `ctsemeta-objects.md`). 49 lights have none: the 42 whose `.20` is 0 or 1, and 7 whose `.20` is 512 or 1024 (a size was set but no buffer was baked).
- **Use.** The help calls `.20` the size of the "lightmap used for calculating occluded areas for dynamic objects". The buffer is therefore the **static occluder map for objects that move**: transform the object's position with the matrix, compare its depth with the stored value and treat it as shadowed when the stored value is nearer. The exact comparison is in "Run-time rules".

## Ambient

| Layer | Where it comes from | Data |
|---|---|---|
| ambient colour of a light | `CPointLightProperties.2`, `CDirectionalLightProperties.5` (and the sources) | per light; inside the directional light's box |
| ambient occlusion in lightmaps | baked once (`CAmbientMaskCache`, half size) | `wld-lighting.md` |
| **SH ambient of dynamic objects** | nine constants per draw in the lit shader families | not stored per object or per cell |
| global illumination cube | `CCubeGISHC` (members: `.1` = **nine `Vector4f`**) | **one object in the game** (`6_5_bossarena.wld`, referenced by one directional light with its cube-map texture); **all nine vectors are 0** |

- **The nine `Vector4f` are a second-order SH** (9 coefficients, the same count as the shader constants of `shaders.md`), computed by the editor from the light's "global illumination cube map" with a scale and a normal skew. In the shipped game the values are zero: the boss arena does not use global illumination, and a reimplementation can **ignore `CCubeGISHC`**.
- Because the light grid and the world carry no SH data, the SH constants of a dynamic object are **computed at run time from the lights around it** (their ambient colours inside their boxes and the directional terms). The rule is in "Run-time rules" below.

## What a reimplementation needs (our design, not a parity claim)

1. **Lightmapped static models:** sample the lightmap with the UV set named by the oven modifier (`wld-lighting.md`) and draw full bright: no run-time light. Respect the "affects light-map" flag only in tools.
2. **Dynamic objects:** ambient (SH or a hemisphere term) plus the directional light whose box contains the object plus the nearest point and spot lights, each scaled by its **dynamic lighting intensity**; skip lights with intensity 0.
3. **Shadows of dynamic objects:** look them up in the directional light's baked shadow buffer where one exists (decode as above); otherwise do not shadow, or use a simple contact shadow of our own.
4. **Ignore** `CCubeGISHC`, the editor preview members and the lightmap-baker settings.

## Run-time rules (T01-079)

Read in `Engine.dll`: `CPointLightSource::{Illuminate, BakeLightMap}`, `CDirectionalLightSource::{Illuminate, BakeLightMap}` and the two software pixel programs the bakes use, `CLightSource::{IsStatic, IsDynamic, IsDarkLight}`, `shaAddSpotLight`, `shaAddPointLight`, `shaAddPlanarLight`, `shaAddDistantLight`, `shaAddAmbientLight`, `shaApproximateLights`, `shaCollectLights`, the scene's light-fetch function, `sphConvertSpotToDistantLight`, `sphAddAmbientLight`, `sphAddDistantLight`; in `Shaders.dll` `CShadeShader::Exec`; in `Sam2Game.dll` the point light entity's source set-up. Colour arithmetic is on stored bytes, saturating.

**Which draws are lit.** The shade class gathers lights only when the draw has a normal channel and `full bright` is false. A lightmapped instance is handed `full bright` by its instance list (`mtr.md`, "Which value wins"), so it gets **no run-time light**. The BOOL ids 14, 24 and 188 are numbers inside single world files that fit that name (the common shader member `.8`; medium, not resolved world by world here).

**Gathering, once per model and frame.** The light grid gives the lights that touch the model's box. Lights with dynamic intensity 0 are dropped. Additive lights are applied first, dark lights after them. A world without lights gives ambient `0x3F3F3F` and one light `0x9F9F9F` from a fixed direction. Colour and ambient are first scaled by the intensity.

**Point and spot light** (one evaluation for the whole model):

1. `hot` = hot spot, at least 0; `end` = fall-off, at least `hot` plus a small step (value not read; ours 0.01 m). Nothing when the distance to the centre of the model's box exceeds `end`.
2. `f` = 1 within `hot`, else `(end - d) / (end - hot)`: **linear in distance**. The light-map baker uses the same ramp per texel.
3. **Soft angle:** `s` = 1 inside half the cone angle, 0 outside half the soft angle, between them **linear in the cosine** of the angle to the light's axis. A cone of a full circle skips this.
4. `z` = min(1, 2 (`hot` + `end`) / diagonal of the model's box): a light small next to the model is weakened.
5. The light becomes a distant light from the direction of the light seen from the model, its colour blended from black by `f s z`. Half its ambient colour is added, blended by `f` alone beyond the hot spot.

**Directional light:**

1. With a shadow buffer: the model's box centre is put through the buffer's matrix (outside the view: not shadowed), the **four nearest cells** are compared with its depth and the passes are weighted bilinearly. One value for the whole model, not per pixel. The lit share is mapped to a factor with a floor, so full shade keeps some light, and below a low threshold the ambient drops too. The floor, scale and threshold were not read; our renderer uses 0.1, 0.9 and 0.2. A bias inside the depth conversion, if there is one, was not read either. Only this run-time path reads the buffer.
2. **The box** limits by distance: 0 inside it; outside it the colour and ambient fade as `1 - sqrt(d² / R)`, `d` the distance of the model's centre from the box, `R` in proportion to the model's squared diagonal (the factor was not read; ours 0.25); nothing when `d² > R`.

**Combination.** The ambient sum is the constant term of the nine spherical-harmonic coefficients (dark lights multiply it). Each distant light adds to all nine; the GI object's coefficients are added too (zero in this game); a dark light scales them. The vertex program of a lit model evaluates this probe at the normal and multiplies by the draw's colour (`mtr.md`). For shaders that want one light, the **average light** is the brightness-weighted direction (red 72, green 152, blue 33 of 256; a dark light weighs one minus that), its colour the additive colours each times `max(0, cos)`, capped at 255, then darkened by the dark ones; the normal-mapped class subtracts it from the probe.

**Bake only.** The **diffusion bias** is an exponent on the clamped cosine between normal and light, applied by the directional light-map baker when it is not 1 (medium: the export loses the arguments of the power call). `Illuminate` never uses it.

**Byte order of packed colours.** The brightness weights above fix red in bits 16 to 23, green in 8 to 15 and blue in 0 to 7 of the 32-bit value, so a little-endian file holds blue, green, red, alpha (high for the run-time value, medium-high that the file's dword is loaded unchanged).

## Reader invariants

1. A directional light record holds two members numbered `.12`; take the **reference** one as the shadow buffer.
2. A `CShadowBuffer` may be empty (height 0): do not allocate or sample it.
3. Cell values are unsigned 16-bit; 65535 is "no occluder".
4. The width of a buffer equals the light's `.20`; the height is read from `.2`, not derived.
5. A point light's cone and soft angles are stored in degrees in the record and in radians in the source; 360 degrees means omnidirectional.
6. Lights with dynamic intensity 0 can be dropped from the run-time light list.

## Test vectors

- `content/serioussam2/levels/multiplayer/dm_branchester/dm_branchester.wld`: object #7 is a `CShadowBuffer` of **1024 x 1024** (array length 1,048,576), matrix last row (0, 0, 0, 1), last column (members 3, 7, 11, 15) = (0.011, 0.048, −0.868, 1.0); the first cells are 65535.
- `content/serioussam2/levels/01_mdigbo/1_3_village/1_3_village.wld`: object #19 is a `CShadowBuffer` of **512 x 512** (262,144 cells).
- `content/serioussam2/levels/06_kronor/6_5_bossarena/6_5_bossarena.wld`: object #31 is the one `CCubeGISHC` (nine `Vector4f`, all zeros); the directional light that refers to it also refers to the embedded `CStaticTexture` #8162.

## Open questions

- The constants named above as not read: the shadow factor's floor, scale and ambient threshold, the box fade's factor, the spherical-harmonic weights, the depth conversion of the shadow look-up.
- The second `.12` of a directional light by name; the variant of 13 worlds with `.8` and `.9` instead of `.21`.
