# Materials and shaders

This page is for artists and modders. It says how a Serious Sam 2 material ends up on screen in SS2RS: which of its
numbers are used, which shader draws it and what is left out. The field-by-field evidence is in
[mtr](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/re/mtr.md) and
[shaders](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/re/shaders.md).

## Where a material lives

A material is a **shader preset**: a list of **configs**. Each config names a shader class, its numbered arguments
(written `.1`, `.10` and so on), common settings (blend, alpha test, two sides, full bright) and **modifiers** that
change arguments, some of them over time. A preset is stored either in a `.mtr` file (one preset per file) or inside a
`.bmf` or `.mdl` file. Most presets are embedded.

There is **no material editor** and nothing in the repository writes a material. The practical way to change a surface
is to replace one of its textures: a mod file with the same path as the game's `.tex` wins
([mod layout](start-here.md)). To see which textures and numbers a material has, use `meta-dump`
([formats](formats.md)).

## From preset to picture

`ss2-format-mtr` reads the preset. `ss2-world` (`load.rs`) turns it into a `MaterialData`
(`ss2-render-api`, `scene_data.rs`). `ss2-render` draws that with its own WGSL shaders. They are written by hand from
the spec: the original's shader programs are not translated or run.

| Shader class (code) | Arguments class | What the loader makes | Drawn by (`crates/ss2-render/src/`) |
|---|---|---|---|
| Shade (1000) | `CShadeShaderArgs` | `ShadeMaterial` | `world.wgsl` |
| Specular (1010) | `CSpecularShaderArgs` | `SpecularMaterial`, a pass | `world/passes.wgsl` |
| Reflection (1020) | `CReflectionShaderArgs` | `ReflectionMaterial`, a pass | `world/passes.wgsl` |
| Refraction (1025) | `CRefractionShaderArgs` | `RefractionMaterial` (glass, the bed of a river) | `world/refraction.wgsl` |
| BlendLayers (1030) | `CBlendShaderArgs` | `ShadeMaterial` with `BlendLayers` | `world.wgsl` |
| Terrain (1040) | `CTerrainShaderArgs` | `LayeredMaterial` | `world/layered.wgsl` |
| PolyBump (1050) | `CPixelightShaderArgs` | `NormalMappedMaterial`, a pass | `world/passes.wgsl` |
| Water (1070) | `CWaterShaderArgs` | `WaterMaterial` | `world/water.wgsl` |

A config of any other arguments class gets no program of its own: only its base texture, alpha and two-sidedness are
drawn, and as a later config it is left out.

## Which config is drawn

Only configs marked for the PC are used (a preset without any falls back to its first config). The loader picks the
**first one drawn** in this order:

1. a water config;
2. else the first config, if it is a shade config without a base texture (one flat colour: lamps, light panels);
3. else the first config with a base colour texture;
4. else the first config.

Every PC config **after** it is drawn over it as a pass, in order, each with its own blend type. Only shade, blend-layers,
normal-mapped, specular and reflection configs can be a pass: a later one of another class is left out (glass refraction
has its own path, below). Configs **before** the chosen one are not drawn. Water is different: its only other config
used is refraction. A preset whose **first** config is specular,
reflection or normal-mapped draws that config by its own program, in place of the plain surface.

A preset with a refraction config and no water config is **glass**: a faint pane that bends what is behind it, drawn
over the surface's own colour texture if it has one. On an animated model it is one or the other.

## The arguments that are used

**Shade** (the standard material):

| Argument | Meaning |
|---|---|
| `.10` | base texture; `.12`, `.13` stretch, `.14`, `.15` offset, `.17` turn in degrees |
| `.1` | constant colour, doubled: mid grey leaves the texture as it is |
| `.20`, `.30`, `.40` | shade textures, each multiplied in (doubled) |
| `.6` | add colour; with a non-zero alpha (its strength) the last shade texture is added, not multiplied |

**Blend layers**: `.10` to `.40` are up to four textures. A texture marked as a mask is seen by its alpha alone and
lays the next texture over the one before it. A mask marked as a shade also multiplies by its colour.

**Terrain**: `.1` is the blend mask, `.10` to `.50` up to five tiled layers, `.60` and `.70` two shade textures. A
terrain config needs a mask texture and at least one layer.

**Water**: `.1` colour, `.2` reflection image, `.3` how much less opaque it is seen straight on, `.10` shade mask,
`.20` bump map, `.30` to `.60` four waves (height, length, direction, offset).

**Refraction**: `.1` colour (mid grey changes nothing), `.3` how far the surface normal bends the picture behind,
`.10` how far the bump map does, `.11` bump map, `.20` mask, `.30` both sides.

**Specular**: `.21` diffuse map, `.20` colour, `.9` highlight colour, `.8` exponent, `.1` gloss attenuation, `.10`
detail map, `.30` shade map.

**Reflection**: `.2` cube map, `.1` colour, `.5` fresnel, `.6` angle, `.20` bump map, `.10` shade map, `.30` height map
(parallax). Here `.10` is not a base texture.

**Normal-mapped**: `.10` diffuse, `.20` normal map, `.1` colour, `.40` specular colour, `.42` exponent, `.30` height
map (parallax).

## Common settings

| Common member | Effect |
|---|---|
| `.1` blend type | see below |
| `.5`, `.6` | alpha test on, and its cutoff (0.5 by default) |
| `.7` | double sided; without it the back face is not drawn |
| `.8` | full bright: not lit |

| Blend type | Result |
|---|---|
| 500 and below | opaque |
| 501 | alpha blend |
| 502 | modulate x2 |
| 503 | additive |
| 504 | additive by alpha |
| 505 | multiply |
| 506 | darken |
| 507 and above | premultiplied alpha |

## Texture coordinates

Each texture names a UV map of the mesh. The base texture's map is the first set. A part can carry two more sets for
shade textures, masks and pass textures that name other maps. A texture on yet another map is not drawn, and a later
config whose own base or diffuse texture is on other coordinates than the first config's is left out (a shade pass
may swap that texture with one of its shade textures to be drawn). Keep a new texture's layout on the UV map the old
one used.

Textures larger than `LoadOptions::max_texture_size` (2048 by default) are reduced on load.

## What moves

Gradient and graph modifiers animate arguments by name. Constant modifiers, and values a model instance hands down,
replace an argument once at load.

| Material | Animated arguments |
|---|---|
| Shade, blend layers | `constant color`, `illumination`, `0 rotation`, `N offset U/V`, `N stretch U/V` |
| Normal-mapped | `constant color`, `diffuse offset/stretch U/V`, `diffuse rotation`, `normal offset/stretch U/V` |
| Terrain | `N layer offset/stretch U/V`, `N shade offset/stretch U/V` |
| Water | `constant color`, `N wave height/length/direction/offset`, `bump offset/stretch U/V`, `bump rotation` |
| Refraction | `refraction color`, `bump offset/stretch U/V` |

A modifier with any other target has no effect on screen.

## Limits

- The picture is not checked against the original surface by surface. Some readings of the data are marked "medium"
  confidence in the specs.
- Effects drawn as particles or billboards are not materials of this kind and are not covered here.
- A texture that cannot be read is drawn white; the loader records it in the level's `skipped` list.
