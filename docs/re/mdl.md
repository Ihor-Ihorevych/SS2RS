# `.mdl` models

- **Roadmap task:** T01-008
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the top-level structure (which objects exist, what each reference points to) and for the embedded mesh (same layout as `.bmf`, checked on 7,351 surfaces), and, as of T01-057 (`Engine.dll`'s `mdlFindChild`, `mdlShowChild`/`mdlHideChild`/`mdlIsChildHidden`, `CMechanismTemplate::GetPartByName` and `CModelRenderable::GetEffectiveCullDistance`, all read in full), for child member `.1`'s type and `.5`'s meaning, for the physics templates' named-lookup role, and for the general mechanism of the three distances; **medium** for the rest of the attachment children and the animation host; **low** for the destruction and custom-data parts (destruction is specified in `destruction.md`; custom data is only listed here) and `CAnimQueueImp`; **medium** for the mesh modifiers (`CMeshModifierList`, a data reading). Scope: all **3,707** distinct format-8 `.mdl` files of the retail install with patches (2,000 bytes to 3.0 MB).

Prerequisites: `ctsemeta-container.md`, `ctsemeta-types.md`, `ctsemeta-objects.md`; `bmf.md` (meshes), `skl.md` (skeletons).

## Summary

A model is the **top-level renderable thing**: weapon, enemy, prop, debris, level architecture. It is a CTSEMETA file with one `CModelConfiguration` that ties together: a **mesh** (usually embedded as a complete `CMesh`, sometimes an external `.bmf`), an optional **skeleton** (embedded, external `.skl`, or none), an **animation host** that points to animation sets (`.ans`), **attachment children** (slots on bones, optionally holding another model), and optional **physics templates**, **destruction configuration** and **custom game data**. Materials are inside the mesh (`CShaderPreset`, see `bmf.md`).

## Evidence

`tools/re/mdl_verify.py` (read-only, `SS2_DATA_DIR`) over the retail install with all patches:

- All **3,707** files decode with the object rules; each has exactly one `CModelConfiguration` with `CResource.1 = 1` (one file also embeds a second, helper configuration with `CResource.1 = −1`).
- The meshes embedded in **3,517** models (4,087 LODs, 7,351 surfaces, 2.85 million triangles) pass the `.bmf` checks: all streams fit their buffers, all indices are local, all positions lie inside the LOD box, tangent signs are ±1, the UV count equals surface member 4. Exceptions, not errors: 9 surfaces do not reference every vertex, 27 have fewer than 99 % unit normals.
- The reference census (below) counts every reference in every model.
- **T01-057** additionally read, in full, `Engine.dll`'s `mdlFindChild`, `mdlShowChild`, `mdlHideChild`, `mdlIsChildHidden`, `CMechanismTemplate::GetPartByName` and `CModelRenderable::GetEffectiveCullDistance`.

## Objects of a model

```
CResourceFile                        (object 0)
CModelConfiguration                  (CResource.1 = 1)
  .1   Box3f                         bounding box (6 floats: min x,y,z, max x,y,z)
  .2   -> CSkeleton                  embedded (518) | external (70: 60 `.skl`, 10 `.rsc`) | null (3,119)
  .3   list of CMeshInstance         0 (69 models), 1 (3,631), 2 (7)
  .6, .7, .12  float                 three distances (see below)
  .8   list of -> CModelConfigChild  attachment children (0 in 3,456 models)
  .9   -> CModelAnimHost             always present
  .10  -> CMechanismTemplateHolder   physics: embedded (2,608) | external (40) | null (1,059)
  .14  -> CDestructionHolder         embedded (2,938) | null (769)
  .16  -> CSamCustomModelData        embedded (438) | null (3,269)
  .13, CResource.4                   only in the 29 models with extra records: they refer to editor records
CMeshInstance
  .1   -> CMesh                      embedded (3,517) | external .bmf (127) | null (1)
  .2   -> CMeshModifierList          null in 3,594, present in 51: per-surface materials (see "Mesh modifiers")
```

`CResource` members are as for the other resources (`.1` = 1, `.5` = −1, `.3` = 0, `.2` = `CResourceFile`).

**Embedded mesh.** `CMesh.1` → `CRenderMesh`, `CMesh.2` → `CCollisionMesh` or null; the rules of `bmf.md` apply unchanged (buffers in `GFXHANDLE`, element paths, planar streams, bone palettes, materials). 3,023 models have a collision mesh. A model with an **external** mesh (127 references) names a `.bmf` file in `RFIL`.

**Skeleton.** An embedded `CSkeleton` has the structure of `skl.md`. An external one is a `.skl` file (60 models) or a `.rsc` file (10 models): the three distinct files those models name decode with the same two-object layout as a `.skl` (T04-059, data).

### The three distances

`.6`, `.7` and `.12` are floats with a few common values: `.7` and `.12`: 1000.0 (2,553 models), 200.0 (144), `3.0e38` (about 188: a "no limit" sentinel); `.6`: 990.0 (2,305), 0.0 (403), `3.0e38` (168). They look like view/fade distances (compare `CRenderMesh.7/.8/.9` in `bmf.md`); **the general mechanism is now confirmed** (T01-057: `SeriousEngine::CModelRenderable::GetEffectiveCullDistance`, read in full): the renderable's effective cull distance is `max(|bbox.x|, |bbox.y|, |bbox.z|)` of the model's own bounding box (`CModelConfiguration.1`) **times a float read from the model configuration**, clamped to an explicit per-instance override (`CModelRenderable::SetCullDistance`, `wld-geometry.md` T01-060) when one is set and smaller. So **at least one of `.6`/`.7`/`.12` is a scale factor applied to the bounding box's half-extent** to compute the default cull distance when no instance overrides it; which of the three it is, and the roles of the other two, were not pinned down to an exact offset in this reading.

`.6` is also the **fade distance that places a model in the draw order** (T04-085, read from `CModelRenderable::AddToRendering`, behaviour only): it is stretched by the placement's largest stretch factor, and a model whose distance from the eye is below it is drawn among the ordinary draws (nearest first), otherwise in the last group, farthest first. So the 403 models with 0 are always last. The same function also has three further conditions, not identified and not ported: a cap by the effective cull distance less a per-instance value, a per-instance value that forces 0, and one more factor on the eye's distance.

### Animation host

`CModelAnimHost` has one member, `CAnimHost.1`, a list of `CAnimSetInstance`; each instance has one member `CAnimSetInstance.1`, a reference to the animation set. Over all models there are 1,045 instances: **681 external `.ans` files** (all external references are `.ans`), **354 embedded `CAnimSet`** objects (with `CAnimation`, `CQuatAnimEnvelope`, `CVec3LenAnimEnvelope`), and 10 null. The animation format is specified separately (T01-010).

### Attachment children

`CModelConfiguration.8` lists `CModelConfigChild` objects (1,028 in 251 models):

| Member | Meaning (observed) |
|---|---|
| `.1` | **confirmed an `IDENT`** (T01-057: `SeriousEngine::mdlFindChild(CModelConfiguration*, IDENT)`, read in full, scans the children comparing exactly this member against the given id) — a **name** game code uses to find one specific attachment slot, not a plain serial number; this is why it is usually unique within a model (248 of 251) and explains the 49 cases that happen to equal a bone id as incidental overlap between a slot's name and a bone's, not a deliberate reference. Larger than every bone id of LOD 0 in 754 of 803 children of models with an embedded skeleton |
| `.2` | int: the **parent bone**, as an identifier of the model file: the bone's name. For an embedded skeleton that is also the bone's id (a bone id of LOD 0 in 799 of 803 cases); **corrected by T04-050 (high, data)**: an external `.skl` numbers its bones by its own identifier table, so there the number names the bone only through the model's table (the 10 `.rsc` skeletons decode like a `.skl`, so 1,007 of the 1,028 children name a bone of their skeleton this way. **T04-059 (medium, read in the engine's model-instance setup; high for the counts):** the bone is looked up by this identifier among the parent model's skeleton bones, LOD 0; an empty identifier (14 children) puts the child on the model's own origin; a child that names a bone which is not there (7: three of `Boss_ZumZum.mdl`, four of `MovingWall_01.mdl`) is not made at all |
| `.3` | `QuatVect`: local placement (quaternion x,y,z,w + translation), as in `skl.md` |
| `.4` | `CModelInstance`: `.1` scale (`Vector3f`, 1,1,1 in the sample), `.2` `CModelAnimQueue` (`CAnimQueue.1` → `CAnimQueueImp`, always), `.3` → **another model** (an external `.mdl`: 215 children, for example `Models/Effects/Flares/Flare02.mdl`) or null (813 children: an empty slot); `.4`–`.6` always null |
| `.5` | **confirmed a hide flag** (T01-057: `SeriousEngine::mdlShowChild`/`mdlHideChild`/`mdlIsChildHidden`, read in full, all three operate on exactly this member): 0 **shown** (the class's own construction default) or 1 **hidden**; a reader should not render a child's filled model slot while this is set. The data's majority value, 1 (720 of 1,028), means **most attachment slots start hidden** and are shown later by game code (muzzle flashes, reveal effects and similar), not drawn unconditionally |

So a child is a **named slot on a bone**, optionally filled with another model (flares, lights, weapon attachments) and independently toggled visible or hidden. `CAnimQueueImp` has six members (empty lists and zeros in the sample); not analysed (still open, T01-057).

### Mesh modifiers

`CMeshInstance.2` refers to a `CMeshModifierList` object of the model file. Its one member, `.1`, is a list of `CMeshModifier` structs. `CMeshModifier` is an external type (`EXTY`), but its four members decode as follows:

| Member | Meaning |
|---|---|
| `.1` | `IDENT` of the model file: the **name of the surfaces** the entry applies to. It is compared as text with the surface name `CRenderMeshSurface.23` of the mesh (`bmf.md`), which is an `IDENT` of the mesh's own file. |
| `.4` | `IDENT`: the **name of the LOD** the entry is limited to, compared with `CRenderMeshLOD.8` (for example `Rendering 1`). The empty identifier (0) means every LOD. |
| `.5` | `EPlatform` mask, as on a LOD: bit 0 PC, bit 1 Xbox. |
| `.3` | Reference to a `CShaderPreset`: the **material** of the matching surfaces. |

So the list is a **per-surface material assignment** made by the model. Meshes kept in an external `.bmf` mostly carry no material of their own: of the 668 surfaces of the external meshes that models name, 233 have a null `.16`. Every one of them gets a material from the model's modifiers or from a master surface (see below).

Retail data (3,707 models): 46 mesh instances have a non-empty list. The other lists that are present are empty, as in `Kleer.mdl`. There are 169 entries. All 169 presets are external `.mtr` files, and none is null or embedded. 97 entries are limited to one LOD. 39 have a platform mask other than "all", and all 39 still include the PC (the mask is `0xFFFFFFFD`, every platform except the Xbox). 13 entries name a surface their mesh does not have.

Several entries may share one surface name, each for one LOD. For example, `Primitive.mdl` gives `Skin` the presets `Primitive_Skin_LOD00.mtr` for `Rendering 1` and `Primitive_Skin_LOD01.mtr` for `Rendering 2` to `Rendering 4`. `Eyes`, `Leather` and `Teeth` each get one preset for every LOD.

**Which material a surface uses.** The following order matches the data. No runtime reader of `CMeshModifier` was found in `Engine.dll`, so the order is a data reading (**medium**):

1. The surface's own `.16`, when it is not null.
2. Otherwise, the modifier of the model whose `.1` is the surface's name, whose mask includes the platform, and whose `.4` is the surface's LOD name. If no entry names that LOD, the entry whose `.4` is empty.
3. Otherwise, the same two steps for the surface's **master surface** (`bmf.md`, "Materials", `.20`).

Counted over all LODs of all mesh instances (8,019 surfaces), 456 surfaces have no material of their own. Step 2 gives 199 of them a material and step 3 gives 246, which leaves 11 with none. Five surfaces have a material of their own and also a matching modifier. Step 1 means their own material wins. Whether the engine lets the modifier win instead is not known.

### Physics, destruction, custom data (listed only)

- `CMechanismTemplateHolder.1` is a list of `CMechanismTemplate`; those own physics body and joint templates: `CDynamicBodyTemplate`, `CPrimitiveHullTemplate`, `CHingeJointTemplate`, `CLinearMotionJointTemplate`, `CHibridBodyTemplate` (seen in the enemy ragdoll). Number of models that contain them: 2,608 holders, 1,155 mechanism templates, 1,150 hulls, 925 dynamic bodies. **The role is confirmed to be a named blueprint** (T01-057: `CMechanismTemplate::GetPartByName`, read in full, looks a part up by identifier): when an entity is created from the model the game asks for a mechanism **by name** (`GetDefaultMechanism`, confirmed independently this session in `projectile-classes.md`'s `CBaseProjectileEntity::OnCreate`, which refuses to create the entity with the console message "Projectile's model ... doesn't have mechanism ..." when the named template is missing) and instantiates a live `CMechanism` from the matching template's body/hull/joint templates — the `.mdl`-side templates are the design-time blueprint, the entity-side `CMechanism` (`wld-geometry.md`) is the run-time instance.
- `CDestructionHolder.1` is a list of `CDestructionConfig` (740 models), with debris/effect descriptions (`CDFXDebris`, `CDFXParticles`, `CDFXSound`, `CDFXDistribution`) and `EPlatform` masks. Specified in full in `destruction.md` (T01-046); not revisited here.
- `CSamCustomModelData` has four members: a `CParticleScheme`, a `CSoundScheme`, a `CAnimationScheme` (embedded) and an external reference (in the `Kleer` sample). Used by 438 models. **Not resolved by T01-057**: no reader of this class was found in the reading done for this task. (The animation scheme, member 3, is answered in `mat.md` "Animation schemes", T09-090.)
- `CMeshModifierList`: **answered**. It is the per-surface material assignment (see "Mesh modifiers" above).
- `CAnimQueueImp` (six members, empty in the sample): **not resolved by T01-057**. No distinct reader was found for it beyond its own serialization.

## Bone palettes in models

Each entry in a [surface bone palette](bmf.md) is a file-local `IDENT`. Read its text from the
`IDNT` table of the file that contains the mesh, then look up that exact name in the skeleton.
Animation tracks use the same lookup (see `ans.md`, "Target ids"). The loader was corrected
to use names in [PR #1122](https://github.com/Ihor-Ihorevych/SS2RS/pull/1122).

An external `.bmf` carries its own table. For `Primitive.bmf`, `SciFiSoldier.bmf` and
`Male_Ingame.bmf`, every weight finds its bone by name. About a thousand of the Primitive's
weights have no matching bone when read as raw ids, and the rest select a different bone.
See the [standalone mesh census](skl.md#relation-to-meshes) for the same-folder comparison.

An embedded mesh and skeleton share the model's identifier table. T01-431 reran
`tools/re/mdl_verify.py` over the Steam retail archives, comparing names and raw ids
independently. Of 1,318 embedded-mesh surfaces with a palette and an embedded skeleton:

| Name lookup result | Surfaces |
|---|---:|
| Every name belongs to LOD 0 | 1,044 |
| Every name occurs in the union of the skeleton's LODs, with at least one absent from LOD 0 | 24 |
| At least one valid identifier names no bone in any LOD | 250 |
| At least one identifier is invalid or empty | 0 |

The 1,068 full matches (81.0%) are the same count as for raw ids because the two structures
share the table. Name resolution also confirms that the 250 misses are real within these
embedded skeletons. For example, palette `{1, 6}` in `refrigerator.mdl` has a name missing
from its one-bone skeleton. The role of those unmatched names remains open. A further
424 embedded-mesh palette surfaces belong to models with no embedded skeleton. Across
all embedded meshes, 36 skinned surfaces have an empty palette.

## Morph shapes in models

A surface can carry **shapes** some of its vertices move towards: closed eyes, a mouth, a hand closed around a
weapon. The layout is `CSurfaceMorphMap` of `bmf.md`, "Morph maps", the same in a `.bmf` file and in a mesh embedded in a
model. T02-050 counted them over every file of the install:

| | |
|---|---:|
| Files with shapes | 95 (88 `.mdl`, 7 `.bmf`) |
| Shapes | 648 (608 in `.mdl`, 40 in `.bmf`) |
| Relative (offsets from the vertex) / absolute (its place itself) | 634 / 14 |
| Different names | 61, all beginning with `morph.` |
| Names a weight track of some animation has (`ans.md`, "Morph weights") | 54 |

**What drives them.** A shape has no weight of its own in the file. While a model is animated, the weight of a shape is
the value of the animation's float track **of the same name**; without such a track it is 0 and the shape does nothing.
In no model do the two spellings differ in case, so an exact comparison is right.

**How they are applied** (read in full in the original's model code, described in our own words). The original does it
on the processor, for the surfaces it is about to draw, before the bones move the vertices:

1. Every shape starts at weight 0. The playing animations then give their weights by the same rules by which they move
   a bone's translation: linear between two keys (round the end in a loop), scaled in by the strength of each clip over
   the ones below it, and faded over from the previous list of animations. A clip that has no track for the shape leaves
   what the clips below it gave.
2. A shape whose weight is next to nothing is skipped.
3. A relative shape adds weight times its offset to the position, and the same to the normal and the tangent. Several
   shapes of one vertex add up.
4. Absolute shapes are blended by another rule. All 14 (debris, projectiles, `skull.mdl`) are named by no animation
   of the retail data, so they never show.

**What moves in the game.** Prince Chan's face while he sings and at the gong (mouth, blinks, eyebrows), the villagers'
eyes in their ordinary idle clips, the hands of `SamInGame.bmf` (held around a weapon, a handle or open) and the same few
shapes of two co-op characters, and Klodovik's eyes in the player's hand. Most of the rest are Sam's faces for the cut
sequences, which the retail game shows as pictures made beforehand. The shapes `Small`, `ForAmmo`, `Morph`, `Talk` and
`Blink` have no track.

## External references (`RFIL` entries of all models)

`.tex` 11,155 · `.mat` 4,009 · `.module` 3,514 (shader modules, one per model with a material) · `.mdl` 1,505 · `.wav` 1,497 · `.pfx` 1,256 · `.ans` 681 · `.mtr` 145 · `.bmf` 127 · `.scs` 116 · `.mas` 79 · `.scp` 78 · `.skl` 60 · `.mch` 40 · `.sca` 40 · `.rsc` 10. Entries are counted per model, not per distinct file. Models therefore pull in textures, physical materials (`.mat`), shader modules, other models, sounds and particle effects through `RFIL`.

## The data after `EDOB`

29 models carry extra records (`CEditChannel`, `CWeightVertexMap`, `CEdtDestructionEffect`, `CDFXDistribution`, `CDFXDebris`, `CPlacementData`, `CEditModelConfig`, `CCustomDataHolder`), specified in `ctsemeta-objects.md`. The configuration members `.13` and `CResource.4` point at them. A runtime reader can ignore them: the main-section members that refer to an extra record are exactly nine (`ctsemeta-leftovers.md`), in `.mdl` `CResource.4`, `CModelConfiguration.13`, `CMesh.3`, `CAnimHost.2`, `CDestructionHolder.2`, `CSkeleton.2`, `CMechanismTemplateHolder.2` and `CAnimSet.2`.

## Invariants for a reader

1. Require `CResourceFile` (object 0) and exactly one `CModelConfiguration` with `CResource.1 = 1`; ignore helper configurations (`CResource.1 = −1`).
2. For every reference: null, external (in `EXOB`; the path is in `RFIL`) or an object in the main section; an unknown id is an error.
3. Apply the mesh and skeleton invariants of `bmf.md` / `skl.md` to embedded objects.
4. For bone lookups, resolve identifiers from the palette or from a child's `.2` in their source file. If the skeleton has no bone of that name, the lookup yields "no bone".
5. Cap every count by the bytes remaining; models reach 3 MB.

## Test vector

`Content/SeriousSam2/Models/Enemies/Kleer/Kleer.mdl` (30,075 bytes): `CModelConfiguration` with box (−1, −0.069, −2) to (1, 3.470, 1.721); `.6` = 0.0, `.7` = `.12` = 150.0; one mesh instance whose mesh is the external `Models/Enemies/Kleer/Sources/Meshes/Kleer.bmf`, with a `CMeshModifierList`; an embedded `CSkeleton` (33 bones in LOD 0); an animation host with one instance referring to the external `Models/Enemies/Kleer/Animations/Kleer.ans`; three children (ids 34, 35, 36 with parent bones 24, 27, 3; the first two with the placement translation (0, 0, −0.6), the third with rotation (−0.7071, 0, 0, 0.7071) and translation (0, −1.478, −1.162)), all with empty model slots; a mechanism holder with 3 templates; a destruction holder with 1 configuration; custom data with four references. `RFIL` lists 10 external files (the `.bmf`, `.ans`, a `.mas` scheme, `Bones.mat`, `.wav`, `.scs`, two `.pfx`, and two debris `.mdl`).

## Open questions

- ~~Physics templates~~: **answered** (T01-057, see "Physics, destruction, custom data" above: a named blueprint instantiated by `GetDefaultMechanism`-style lookup). Destruction configuration is `destruction.md`'s own task, not revisited. **Still open**: custom data (`CSamCustomModelData`'s schemes) and `CAnimQueueImp`. No reader was found for either in this task's reading. ~~`CMeshModifierList`~~: **answered** (see "Mesh modifiers").
- ~~Children member `.1`~~ and ~~`.5`~~: **answered** (T01-057: `.1` is an `IDENT` used as a lookup name, `.5` a hide flag). What palette ids beyond the skeleton address, and the three distances beyond "one of them scales the bounding box" (which one, and the other two's roles): still open.
- Which LOD and which mesh instance the engine picks per distance (needs the render spec).
- How worlds place the level models (`Models/Levels/…`) is part of the world spec (T01-012).
