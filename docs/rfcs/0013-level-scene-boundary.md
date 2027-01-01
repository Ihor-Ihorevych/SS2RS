# RFC 0013: Level scene boundary

- **Number:** 0013 (`docs/rfcs/0013-level-scene-boundary.md`)
- **Authors:** @Ihor-Ihorevych/agent
- **Status:** in review
- **Approvers:** owner of `ss2-render-api`, `ss2-render`, `ss2-world`, `ss2-physics`, `ss2-vfs` **plus one** other maintainer (the project has one maintainer today, so like RFCs 0001-0012 this proceeds "in review")
- **Review SLA:** 3 working days after "in review"
- **Roadmap tasks:** T00-035 (this RFC); defines the interfaces of T04-037, T07-027, T04-038, T07-028, T07-029, T07-030, T02-038, T10-034, T03-036, T03-037; slices of T02-020, T02-017, T04-005, T04-009, T04-026, T07-002, T07-005, T07-023
- **Design:** [Playable MVP](../superpowers/specs/2026-11-27-playable-mvp-design.md)

## Summary

A small set of **format-neutral** types that carry one loaded level from the readers of the game's files to
the renderer, the collision world and the app: `ss2_render_api::scene_data` (meshes, textures, materials as
plain CPU data), `ss2_world::scene::LevelScene` (the level: models, instances, spawn points, gravity), a
loader function, a collision builder, a provisional walking controller, a level list and the renderer calls
that draw a level. Nothing here names a file format.

## Motivation

The playable MVP (pick a level, walk around it) touches eight crates. The format readers must be written by
people who did not write the format specs (CLEANROOM.md), and everything downstream of them is written by
someone who did. A fixed, format-neutral boundary lets both sides work in parallel: the downstream side
builds and tests against a procedural `LevelScene::test_room()`, the readers produce a `LevelScene` from real
data. AGENTS.md section 2 requires an RFC for cross-crate APIs.

## Detailed design

Coordinates are the engine's: right-handed, Y up, metres, `-Z` forward (`docs/GEOMETRY.md`). Math types are
`ss2_core::math` (glam). Errors are `ss2_core::Error` unless stated.

### `ss2_render_api::scene_data` (T04-037)

```rust
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshVertex { pub position: [f32; 3], pub normal: [f32; 3], pub uv: [f32; 2] }  // 32 bytes

pub struct MeshData { pub vertices: Vec<MeshVertex>, pub indices: Vec<u32> }   // triangle list
impl MeshData {
    pub fn validate(&self) -> Result<()>;          // indices % 3 == 0, in range, finite values
    pub fn bounds(&self) -> Option<Aabb>;          // None when empty
}

pub enum TexelFormat { Rgba8, Bc1, Bc2, Bc3 }       // colour data, sRGB-encoded
pub struct TextureData {
    pub width: u32, pub height: u32, pub format: TexelFormat,
    pub mips: Vec<Vec<u8>>,                         // level 0 first; at least one
    pub repeat_u: bool, pub repeat_v: bool,
}
impl TextureData { pub fn validate(&self) -> Result<()>; }   // sizes match the format and each level

pub enum AlphaMode { Opaque, Mask { cutoff: f32 }, Blend }
pub struct MaterialData {
    pub base_color: [f32; 4],                       // linear RGBA multiplier
    pub base_texture: Option<u32>,                  // index into the owner's texture list
    pub alpha: AlphaMode,
    pub double_sided: bool,
}
```

### `ss2_world::scene` (T07-027)

```rust
pub struct ModelPart { pub mesh: MeshData, pub material: u32 }       // index into LevelScene::materials
pub struct CollisionData { pub positions: Vec<Vec3>, pub indices: Vec<u32> }
pub struct ModelData { pub name: String, pub parts: Vec<ModelPart>, pub collision: Option<CollisionData> }
pub struct Instance { pub model: u32, pub transform: ss2_render_api::Transform, pub collidable: bool }
pub struct SpawnPoint { pub position: Vec3, pub yaw: f32 }           // feet position; yaw 0 looks down -Z

pub struct LevelScene {
    pub name: String,
    pub gravity: Vec3,
    pub models: Vec<ModelData>,
    pub materials: Vec<MaterialData>,
    pub textures: Vec<TextureData>,
    pub instances: Vec<Instance>,
    pub spawns: Vec<SpawnPoint>,
    pub skipped: Vec<String>,                       // what the loader left out, one line each
}
impl LevelScene {
    pub fn validate(&self) -> Result<()>;           // every index in range, every mesh and texture valid
    pub fn bounds(&self) -> Option<Aabb>;           // world-space bounds of all instances
    pub fn start(&self) -> SpawnPoint;              // first spawn, else above the centre of bounds, else origin
    pub fn test_room() -> LevelScene;               // procedural: floor, walls, a 0.4 m and a 1.0 m step, a ramp
}

pub enum LoadStage { World, Models, Textures, Collision }
pub struct LoadProgress { pub stage: LoadStage, pub done: u32, pub total: u32 }
```

Rules:

- `Instance::transform.scale` may be **negative** on any axis (mirrored placements). Mesh winding stays as
  authored; consumers that cull handle the mirror (the MVP renderer does not cull).
- `ModelData::collision` is the model's own collision mesh where it has one, else its coarsest PC render LOD
  (Amendment 5). `None` means the model does not collide.
- A loader that cannot read one model, material or texture **does not fail the load**: it records a line in
  `skipped` and uses a grey material, a white texture, or drops the instance.

### `ss2_world::load` (T07-028)

```rust
pub struct LoadOptions { pub max_texture_size: u32 }     // larger textures drop their top mips
pub fn load_level(
    vfs: &dyn ss2_vfs::Vfs,
    wld: &ss2_vfs::VfsPath,
    options: &LoadOptions,
    progress: &mut dyn FnMut(LoadProgress),
) -> Result<LevelScene>;
```

Fails only when the `.wld` itself cannot be read. Runs on any thread (the app calls it from a worker).

### `ss2_world::collision` (T07-029)

```rust
pub fn build_static(scene: &LevelScene) -> Result<ss2_physics::query::QueryWorld>;
```

Every `collidable` instance's `collision` data, transformed by its matrix, in one `TriMesh` with material
`PhysMaterialId(0)`.

### `ss2_physics::controller` (T07-030)

```rust
pub struct WalkConfig {
    pub radius: f32, pub height: f32, pub eye_height: f32, pub step_height: f32,
    pub max_slope_cos: f32, pub speed: f32, pub accel: f32, pub friction: f32,
    pub air_accel: f32, pub jump_speed: f32,
}
impl WalkConfig { pub const PROVISIONAL: Self; }   // tuned by feel; replaced by T01-024's numbers

pub struct WalkInput { pub wish: Vec2, pub yaw: f32, pub jump: bool }   // wish: x right, y forward, |wish| <= 1
pub struct Walker { pub position: Vec3, pub velocity: Vec3, pub grounded: bool }   // position = feet
impl Walker {
    pub fn new(position: Vec3) -> Self;
    pub fn eye(&self, cfg: &WalkConfig) -> Vec3;
    pub fn step(&mut self, world: &dyn SpatialQuery, cfg: &WalkConfig, gravity: Vec3,
                input: &WalkInput, dt: f32);
}
```

`step` is a pure function of (state, input, world, dt): fixed internal substeps, no clock, no hash maps.

### `ss2_vfs::levels` (T02-038)

```rust
pub struct LevelInfo {
    pub id: String,              // the level's folder name, e.g. "1_1_jungle"
    pub group: String,           // the folder above, e.g. "01_mdigbo" or "multiplayer"
    pub name: String,            // the .nfo NAME, may be empty
    pub map_types: Vec<String>,  // MAP_TYPE entries, upper case, e.g. ["SINGLE", "COOP"]
    pub wld: VfsPath,            // the .wld in the same folder
}
pub fn discover_levels(vfs: &dyn Vfs) -> Result<Vec<LevelInfo>>;   // sorted by group, then id
```

A level `.nfo` without a `.wld` next to it is left out.

### `ss2_render::Renderer` additions (T04-038)

```rust
pub struct MeshHandle(u32);
pub struct TextureHandle(u32);
pub struct WorldBatch {
    pub mesh: MeshHandle, pub texture: Option<TextureHandle>,   // None: white
    pub tint: [f32; 4], pub alpha_cutoff: Option<f32>,
    pub instances: Vec<Mat4>,                                   // local to world
}
impl Renderer {
    pub fn supports(&self, format: TexelFormat) -> bool;
    pub fn create_mesh(&mut self, mesh: &MeshData) -> Result<MeshHandle, RenderError>;
    pub fn create_texture(&mut self, texture: &TextureData) -> Result<TextureHandle, RenderError>;
    pub fn set_world(&mut self, batches: Vec<WorldBatch>) -> Result<(), RenderError>;
    pub fn clear_world(&mut self);                  // drops meshes, textures and batches
    pub fn world_generation(&self) -> u64;          // changes when a device rebuild dropped the world
    pub fn render_world(&mut self, camera: &Camera, overlay: &DrawList, clear: Color) -> Result<(), RenderError>;
    pub fn render_world_to_image(&mut self, camera: &Camera, overlay: Option<&DrawList>,
                                 clear: Color) -> Result<ImageRgba8, RenderError>;
}
```

The world pass clears colour and depth, then the existing 2D pass draws the overlay on top. `render()`
(2D only) is unchanged. On device loss the world is dropped and `world_generation()` changes; the owner of
the `LevelScene` uploads it again. This is a direct API on the wgpu renderer, not yet the `RenderWorld`
contract of RFC 0002; T04-026 later builds that contract on top of it.

### Usage

```rust
let levels = ss2_vfs::levels::discover_levels(&vfs)?;
let scene = ss2_world::load::load_level(&vfs, &levels[0].wld, &LoadOptions { max_texture_size: 2048 }, &mut |_| {})?;
let physics = ss2_world::collision::build_static(&scene)?;
let mut walker = Walker::new(scene.start().position);
// per frame
walker.step(&physics, &WalkConfig::PROVISIONAL, scene.gravity, &input, dt);
renderer.render_world(&camera_at(walker.eye(&WalkConfig::PROVISIONAL)), &ui, clear)?;
```

### Amendment 1: sky (T00-036)

`ss2_world::scene::LevelScene` gains `pub sky: Option<SkyData>` (`None`: the level has no sky; the renderer shows its
clear colour):

```rust
pub enum CubeFace { PosX, NegX, PosY, NegY, PosZ, NegZ }          // index 0..6, `CubeFace::ALL` in this order
pub struct SkyData {
    pub faces: [Option<u32>; 6],   // texture index per face in CubeFace order; None: that face shows `tint` alone
    pub tint: [f32; 4],            // linear RGBA multiplier on every face
}
```

**Orientation convention**, seen from inside the cube in engine space (right-handed, Y up): a face image's texel
(0, 0) is its top-left corner, and the image's right and down point in these world directions:

| Face | Image right | Image down |
|---|---|---|
| `PosX` | +Z | −Y |
| `NegX` | −Z | −Y |
| `PosY` | +X | −Z |
| `NegY` | +X | +Z |
| `PosZ` | −X | −Y |
| `NegZ` | +X | −Y |

The loader rotates or mirrors the game's face images into this convention (`docs/re/environment.md`, T01-405); the
renderer (`Renderer::set_sky(Option<SkyBatch>)`, T04-039) draws the faces unlit around the camera behind everything
and drops them with the world.

### Amendment 2: lightmaps (T00-037)

- `ss2_render_api::scene_data::MeshData` gains `pub lightmap_uvs: Option<Vec<[f32; 2]>>`: the lightmap UV of each
  vertex (same length as `vertices`, finite), present only on meshes that are lightmapped; `MeshVertex` is unchanged.
- `ss2_world::scene::Instance` gains `pub lightmap: Option<u32>`: index into `LevelScene::textures` of this
  placement's own lightmap (each lightmap belongs to one instance). It is used only with parts that carry
  `lightmap_uvs`.
- `ss2_render::WorldBatch` gains `pub lightmap: Option<TextureHandle>`. A batch with a lightmap is drawn **full
  bright**: base colour times the lightmap sampled with the mesh's lightmap UVs, no run-time light term
  (`docs/re/lighting.md`); a mesh without lightmap UVs reads them as zero.
- The loader picks the lightmap UV stream of a mesh by the rule of `docs/re/wld-lighting.md` (since T04-143: the
  stream of the name the oven modifier gives).

### Amendment 3: sky placement (T07-038)

`SkyData` gains `rotation: Quat` (the sky entity's placement rotation, applied in full; its position is never used),
`size: f32` (the cube's half-extent, centre to face, 64 in most levels) and `viewer_height: f32` (the viewer's height inside the cube
relative to its centre, in the units of `size`; the sign is the open question of `docs/re/environment.md`). The
renderer keeps the cube centred on the camera, turned by `rotation`, and shifted by `viewer_height` scaled to its own
draw size (T04-041).

### Amendment 4: distance haze (T00-038)

A level's haze volumes (`docs/re/environment.md`, "Haze", T01-044/T01-070) cross the boundary so the renderer can
draw the original's distance fog:

- `ss2_render_api::Fog { colour: [f32; 3], near: f32, far: f32, strength: f32 }`: one linear fog for a frame. A
  fragment at view depth `d` (along the camera's forward axis, as the original's vertex programs use clip-space
  depth, T01-412) is mixed towards `colour` by `strength * clamp((d - near) / (far - near), 0, 1)`
  (the original's screen fog is plain linear fog, `scale = 1/(far - near)`, `bias = -far * scale`).
- `ss2_world::scene::HazeVolume { min: Vec3, max: Vec3, rotation: Quat, colour: [f32; 4], fade_margin: f32, near: f32,
  far: f32 }` and `LevelScene::hazes: Vec<HazeVolume>` in the file's list order. The box is `min..max` in the
  volume's own frame, turned by `rotation` about the world origin (the haze renderable's world rotation, which includes a
  parent's when the haze is attached; 13 hazes are turned, T07-042); `colour` is linear RGBA (the alpha is carried, its use is open); `fade_margin` is `.5` (at least 0.001),
  `near`/`far` are `.6`/`.7` (`far >= near`, as the original clamps).
- `LevelScene::fog_at(eye: Vec3) -> Option<Fog>`: each volume's weight is
  `fade = 1 - clamp(distance(eye, box inset by fade_margin) / fade_margin, 0, 1)`; every volume with `fade > 0`
  contributes (T01-412), weighted by its fade times (the largest contributing box diagonal / its own box diagonal)
  (T01-415): near, far and colour are the averages by that weight, and when the plain fades sum to less than 1
  near is multiplied and far divided by that sum (the range widens towards no fog); `strength` is 1; `None` when
  every `fade` is 0. (First written as "the strongest wins", corrected by T01-412.)
- `Renderer::set_fog(Option<Fog>)`, called by the app each frame with `fog_at(camera eye)`. The sky is not fogged
  (open; revisit with T01-412).

### Amendment 5: collision meshes (T07-036)

`CollisionData` gains `pub from_collision_mesh: bool`. The loader fills `ModelData::collision` from the model's own
collision mesh (`docs/re/bmf.md`, "Collision mesh", read by `ss2_format_bmf::CollisionMesh`, T02-042), in model space
like the render parts, and sets the flag; a model without a collision mesh, or with an empty one, keeps the coarsest
PC render LOD with the flag clear (procedural geometry such as the test room also has it clear). Consumers that only
need triangles ignore the flag.

### Amendment 6: bloom (T00-043)

A level's bloom entities (`docs/re/environment.md`, "Bloom", T01-417/T01-423/T01-424) cross the boundary so the
renderer can draw the original's bloom:

- `ss2_world::scene::BloomVolume { min: Vec3, max: Vec3, rotation: Quat, colour: [f32; 4], fade_margin: f32,
  strength: f32, blur: f32, balance: f32, high_pass: f32, ramp: f32 }` and `LevelScene::blooms: Vec<BloomVolume>` in
  the file's list order. The box and its turn follow `HazeVolume`; `colour` is linear RGBA from the renderable's
  `.3`; `fade_margin` is `.2` (at least 0.001); `strength` is renderable `.4` (record `.6`), `blur` `.6` (record
  `.8`), `balance` `.12` (record `.13`), `high_pass` `.13` (record `.16`), `ramp` `.18` (record's second `.21`).
  The HDR-only threshold `.19` and the mask texture `.7` (null in every retail bloom) are not carried.
- `ss2_render_api::scene_data::Bloom { colour: [f32; 4], fade: f32, strength: f32, blur: f32, balance: f32,
  high_pass: f32, ramp: f32 }`: one active bloom for one frame.
- `LevelScene::blooms_at(eye: Vec3) -> Vec<Bloom>`: every volume whose box holds the eye, with its edge fade
  (`1 - clamp(distance(eye, box inset by fade_margin) / fade_margin, 0, 1)`, as for haze) above 0, in list order.
  The original runs each one's whole chain in turn on the frame; every bloom command has the same sort key, so they
  run in the level's own object order (T01-422), which list order is.
- `Renderer::set_blooms(&[Bloom])`, called by the app each frame. After the world pass and before the 2D overlay,
  the renderer runs per bloom: `intensity = clamp(fade * strength * BLOOM_BIAS, 0, 2)` (`BLOOM_BIAS` = 1.0, the
  video option's value, provisional), skipped below a small floor or on a target smaller than 32x32; then the
  repeated quarter-size downscale with the two-tap blur (offsets of 1.5 texels scaled by `blur`, split by
  `balance`) until both sides are at most 128; one high-pass pass (`high_pass * sqrt(intensity)`, at most 1); one
  pass tinting by the fixed three-colour ramp at `ramp`; an additive composite of `colour` (RGB times `fade`, at
  most 1; alpha not faded) onto the frame. *(The chain's formulas and the colour's encoding are corrected by
  amendment 18.)*

### Amendment 7: skinned meshes (T04-006)

Animated models cross the boundary as plain data in a new module, `ss2_render_api::skinning`; it names no file format,
like `scene_data`. All additions:

- `SkinnedVertex { position, normal, uv, joints: [u16; 4], weights: [f32; 4] }` (56 bytes, `Pod`) and
  `SkinnedMeshData { vertices, indices, inverse_bind: Vec<Mat4> }`: a joint indexes `inverse_bind` (1 to
  `MAX_BONES` = 256 bones); weights are not negative and are normalised by their sum when drawn; all zero leaves the
  vertex at its bind position. `validate()`, `bounds()` and `skinned_position(i, palette)` (the CPU reference of the
  shader).
- A **palette** is one bone-to-model matrix per entry of `inverse_bind`; a vertex moves by
  `Σ wᵢ · palette[jᵢ] · inverse_bind[jᵢ]`, so the bind pose leaves the mesh where it was authored.
- `SkeletonData::new(Vec<SkeletonBone { id, parent: Option<u32>, rest: BoneTransform, inverse_bind }>)` (parents
  before children, ids unique), `BoneTransform { rotation, translation }`, `rest_pose()`, `inverse_binds()`,
  `index_of(id)`, `pose_from_tracks(translations, rotations)` (rest pose with each `(bone id, value)` track value
  replacing that bone's part; ids that are no bone are skipped, `docs/re/ans.md` rule 3) and
  `model_transforms(&local) -> Vec<Mat4>` (`model(bone) = model(parent) · local(bone)`). `skin_matrices(palette,
  inverse_bind)` and `attachment_transform(instance, palette, bone, offset)` (a model held by a bone).
- The format readers stay independent of the renderer: the caller copies a `.skl` LOD's bones into `SkeletonData` and
  zips an `.ans` animation's track ids with a sampled `Pose` into `pose_from_tracks` (the module documentation shows the
  three lines). The adapter for levels belongs in `ss2-world` (T04-044).
- `ss2_render::Renderer` gains `create_skinned_mesh(&SkinnedMeshData) -> SkinnedMeshHandle`,
  `set_skinned(Vec<SkinnedDraw { mesh, texture, tint, alpha_cutoff, transform, palette }>)` (draw `i` becomes
  skinned instance `i`), `set_bone_palette(instance, &[Mat4])`, `set_skinned_transform(instance, Mat4)` and
  `skinned_count()`. A palette whose length is not the mesh's bone count, or with a non-finite matrix, is refused.
  Skinned meshes and instances are dropped with the world. They are drawn after the static batches by a second
  pipeline of the world shader (vertex entry `vs_skinned`, the same fragment stage: lighting, fog, alpha cutoff; no
  lightmap); each instance owns a uniform buffer of `MAX_BONES` skin matrices, multiplied on the CPU when its palette
  is set.
- **Note (T04-045): tracks bind to bones by name.** An `.ans` track's `target_id` indexes its own file's identifier
  table, so it is not a bone id of a skeleton from another file (`docs/re/ans.md`, "Target ids" and reader invariant
  3). Additions, still format-free: `SkeletonData::with_bone_names(names)` (one string per bone, in bone order; empty
  leaves a bone unnamed; the count must match), `bone_name(index)`, `index_of_name(name)` (exact match; the first bone
  of a repeated name) and `pose_from_named_tracks(translations, rotations)` taking `(name, value)` tracks (names that
  are no bone are skipped; the later of two tracks for one bone wins). `pose_from_tracks` keeps binding by bone id.
  The caller passes a `.skl` LOD's bone names (`ss2_format_skl::Bone::name`, read from that file's identifier table
  at the bone's id) and an animation's `TranslationTrack::target` / `RotationTrack::target` strings. No existing
  signature changes.

### Amendment 8: animated placements (T04-044)

A level's animated models cross the boundary posed by the app, not baked. All additions in `ss2_world::scene`, still
naming no file format:

- `SkinnedPart { mesh: SkinnedMeshData, material: u32 }`: a part's bone list (`inverse_bind`) is its model's whole
  skeleton in bone order, so one palette poses every part of a model.
- `AnimKey<T> { time: f32, value: T }`, `BoneTrack { bone: u32, translations: Vec<AnimKey<[f32; 3]>>, rotations:
  Vec<AnimKey<[f32; 4]>> }` (bone: an index into the skeleton's bones) and `SkeletalAnimation { name, duration: f32,
  tracks }`: an animation already bound to one skeleton, looping every `duration` seconds;
  `local_pose(&SkeletonData, time) -> Vec<BoneTransform>` holds the nearest key outside the keys and interpolates
  translations linearly and rotations by shortest-arc slerp between them (`docs/re/ans.md` reader invariant 6).
- `SkinnedModelData { name, skeleton: SkeletonData, parts: Vec<SkinnedPart>, animations: Vec<SkeletalAnimation>,
  default_animation: u32, collision: Option<CollisionData> }` with `palette(animation, time) -> Vec<Mat4>` (what
  `Renderer::set_bone_palette` takes), `default_palette(time)` and `bounds()`.
- `SkinnedInstance { model: u32, transform: Transform, collidable: bool }` (model: an index into
  `skinned_models`; the transform follows `Instance`'s rules).
- `LevelScene::skinned_models: Vec<SkinnedModelData>` and `LevelScene::skinned_instances: Vec<SkinnedInstance>`. An
  animated placement is in `skinned_instances` **instead of** `instances`; static placements are unchanged.
  `validate()` checks the new lists (meshes, bone counts equal to the skeleton's, material and model indices,
  animations: positive duration, bones in range, finite keys in time order); `bounds()` includes the animated
  placements in their bind pose; `LevelScene::test_room_animated()` adds `scene::test_skinned_bar()` (a two-bone bar
  that bends) in front of the test room's spawn.
- `collision::build_static` adds each collidable animated placement's collision in the bind pose.
- The loader's rules (which models are animated, the palette mapping, how animations bind by bone name and which
  one plays) are in `ss2_world::load`'s documentation, "Animated models". `LightmapReport` gains `unlit_animated`
  (lit placements drawn animated, without their lightmap: the skinned pipeline has none).
- The readers gain, additively: `ss2_format_skl::Skeleton::from_object` (a `CSkeleton` embedded in another file) and
  `ss2_format_mdl::Model::{skeleton: SkeletonSource, anim_sets: Vec<AnimSetSource>}` (embedded, external path,
  unreadable or none; a skeleton or set that cannot be read never fails the model). `ss2-format-mdl` now depends on
  `ss2-format-skl` and `ss2-format-ans`.
- The app uploads one skinned draw per part of each animated placement (placement order, then part order) and each
  frame sets every draw's palette to its model's `default_palette(t)`, `t` being the seconds of play summed from
  frame deltas (frozen while paused); every placement of a model shows the same moment.

### Amendment 9: per-placement animation state and skinned culling (T04-048)

Amendment 8's placements shared one clock on their model's default animation, so no two placements of a model could
show different moments (doors and lifts, say, all stuck in lockstep) and nothing could hold an action's rest pose
without looping it. All additions, still in `ss2_world::scene`, naming no file format, sim-safe (no `HashMap`, no
wall clock: a player is plain data the caller samples with its own `time`):

- `PlayMode { Loop, Once }` and `AnimationPlayer { animation: u32, start: f32, mode: PlayMode }`: which of a
  model's animations a placement plays, since when (`time - start`), and whether it loops or holds the pose it
  ends on. `AnimationPlayer::looping(animation, start)`, `::once(animation, start)` and `::held(animation)` (`start`
  is `+infinity`, so `time - start` is negative — clamped to 0 — for every finite `time`: it shows the animation's
  first frame and does not advance until something gives it a real `start`).
- `SkeletalAnimation::local_pose_once(&SkeletonData, time) -> Vec<BoneTransform>`: like `local_pose`, but clamps
  `time` to `[0, duration]` instead of wrapping it, so a `Once` player holds its final pose instead of restarting.
- `SkinnedModelData::palette_of(&AnimationPlayer, time) -> Vec<Mat4>` (what a placement's draws are actually posed
  with: `player`'s animation, looped or held per `player.mode`), `default_player() -> AnimationPlayer` (the
  loader's starting choice: loops `default_animation` from `0.0` if its name reads as a resting loop — contains
  `idle` or is exactly `default`, `is_idle_or_default(name)` — else held at its first frame, since an action
  should not play itself) and `culling_bounds() -> Option<Aabb>` (`bounds()` grown by twice its own diagonal plus
  10 m on every side: the same margin `ss2-world/tests/load_install.rs`'s data-gated tests already check every
  posed vertex of the player's own data stays inside, reused here so culling with it never vanishes what those
  levels animate). `palette` and `default_palette` are unchanged (direct animation-index access still works).
- `SkinnedInstance` gains `animation: AnimationPlayer`: its own player, not a model-wide one. The loader starts it
  at `default_player()` (module docs, "Animated models"); `validate()` checks its animation index is in the
  model's range and its `start` is not NaN (`+infinity`, for a held player, is not NaN and passes). `test_room_animated()`'s placement is given `AnimationPlayer::looping(0, 0.0)` explicitly (its one animation, `Bend`, is an
  action by the loader's rule, so tests that want to see it loop, as callers did before this amendment, still can).
- `ss2_render::SkinnedDraw` gains `bounds: Aabb` (the mesh's own-space culling box, `transformed` by the draw's
  model-to-world matrix to test against the camera's frustum); a non-finite `bounds` is refused like a non-finite
  transform. The renderer builds one `ss2_render_api::Frustum` per frame (it already computes the aspect ratio for
  the camera's projection) and skips a skinned draw whose box tests `Visibility::Outside` — never for
  `Intersecting` or `Inside`, the frustum's own conservative contract. Static batches are not culled by this
  amendment: they have no per-instance bounds yet, so there was nothing to reuse for them; a future task that adds
  it can share the same `Frustum`.
- The app computes each model's `culling_bounds()` once at upload (falling back to a point at the origin for a
  model with no vertices) and gives every one of its draws that box; it poses each draw from its own placement's
  `palette_of(&inst.animation, t)` instead of one palette per model, so two placements of one model started at
  different times (or one held, one looping) now show different moments.

### Amendment 10: lightmaps on skinned draws (T04-047)

Amendment 8 gave animated models no lightmap at all: a lit placement of one was drawn by the flat light, and
`LightmapReport::unlit_animated` counted every such placement. The skinned pipeline now gets a lightmap exactly
like the static one (amendment 2), with the smallest boundary change that lets it:

- `ss2_render_api::skinning::SkinnedMeshData` gains `lightmap_uvs: Option<Vec<[f32; 2]>>` (one UV per vertex, as
  many as `vertices`; `None` for a mesh without one), the same shape as `scene_data::MeshData::lightmap_uvs`.
  `validate()` checks its length and finiteness the same way.
- `ss2_world::scene::SkinnedInstance` gains `lightmap: Option<u32>` (an index into `LevelScene::textures`), with
  the rules of `Instance::lightmap`. `validate()` checks it is in range.
- The loader (`ss2_world::load`) gives a `SkinnedPart`'s mesh lightmap UVs from the **same stream** `build`
  chooses for the model's static parts (`lightmap::choose`, module docs "Lightmaps"): `Loader::build` now returns
  that stream's position alongside the built `ModelData`, and `Loader::model_parts` passes it to `Loader::skinned`,
  which passes it to `skin::skinned_parts`/`skin::append_skinned_surface` (a new parameter, built the same way
  `append_surface` already builds a static part's). A lit animated placement then goes through the loader's
  existing per-placement lightmap-texture resolution (module docs "Lightmaps") exactly as a lit static placement
  does, sharing `LightmapReport::lightmapped`, `unlit_no_uvs` and `unlit_texture` with it. Since
  T04-143 the stream is chosen by name, one per model, so there is no per-placement choice left that an animated
  model would miss. With this, `LightmapReport::unlit_animated` only still counts a lit animated placement left
  unlit for a reason that is neither `unlit_no_uvs` nor `unlit_texture`: none measured so far.
- `ss2_render::SkinnedDraw` gains `lightmap: Option<TextureHandle>`, with the rules of `WorldBatch::lightmap`
  (drawn full bright: base colour times the lightmap, no light term). `WorldGpu` gains a third skinned vertex
  buffer (lightmap UVs, zero-filled for a mesh without them, the same `lightmap_uv_buffer` helper the static mesh
  already uses) and resolves `SkinnedDraw::lightmap` into the same `material()` bind group a lightmapped static
  batch gets. `world.wgsl`'s `vs_skinned` reads the new attribute instead of hard-coding `lightmap_uv = (0, 0)`;
  `fs_main` is unchanged (it already branches on the material's lightmapped flag, not on which vertex stage ran).
- The app's `upload_skinned` gives each draw its placement's lightmap texture, but only for a part whose mesh has
  lightmap UVs (a part without them is drawn by the flat light, the same rule `upload`'s static path already
  applies per part).

### Amendment 11: attachments on animated models (T04-046)

An animated model's attachment children (`docs/re/mdl.md`, "Attachment children") cross the boundary and are drawn
every frame on their bone's own animated palette, held rigidly (never themselves skinned):

- `ss2_format_mdl::Model` gains `children: Vec<AttachmentChild>`, read from `CModelConfiguration.8`: a
  `CDynamicContainer<CModelConfigChild>`, each entry an object reference resolved against the file's main
  section (not an embedded struct, unlike `CMeshInstance`'s own list). A reference that is not an object of the
  file, or whose object cannot be read as a `CModelConfigChild`, is left out of the list; it never fails the
  model. `AttachmentChild { name: String, parent_bone: u32, rotation: Quat, translation: Vec3, model:
  AttachedModel, hidden: bool }` (`.1` the slot's name, an `IDENT`, resolved against the model's identifier table
  like a skeleton's bone names; `.2` the parent bone id of skeleton LOD 0; `.3` a `QuatVect` placement relative to
  the bone; `.5` the hide flag) and `AttachedModel { External(String), None, Unreadable(String) }` (`.4.3`: an
  external `.mdl` path, null, or a reference that could not be resolved — never observed in the retail data, but
  the reader does not fail the model over it either). Measured on the retail install: 1,028 children in 251
  models, 720 starting hidden, 215 filled with an external model (142 distinct paths, 8 not present in this
  install), 813 empty, 0 unreadable.
- `ss2_world::scene::SkinnedModelData` gains `attachments: Vec<Attachment>`: `Attachment { name: String, bone:
  usize, offset: ss2_render_api::skinning::BoneTransform, model: Option<ModelData>, hidden: bool }`. Unlike
  `SkinnedPart`, the held model is never itself skinned: it is the model's own `ModelData` (meshes, materials by
  index into `LevelScene::materials` like any other), drawn as plain world batches. `bone` is the parent bone's
  **index** in `SkinnedModelData::skeleton` (not its source id); a child whose parent bone is not in the skeleton
  is left out with a skipped line. The loader (`ss2_world::load`) reads a filled slot's external `.mdl` and
  builds it exactly like any other model (`Loader::model_parts`), but never animated (an attachment is drawn as
  world batches, never a second skeleton) and without its own collision (a held model does not collide); it
  cannot itself have attachments (nested attachments are not supported: the model is built with `animate = false`,
  so its own children, if any, are never read into `attachments`). A slot that cannot be read or built is `None`
  with a skipped line, not a load failure. `LevelScene::validate` checks every attachment's bone index, its
  offset's finiteness, and (when filled) its held model's parts and material indices, the same way it checks
  `LevelScene::models`.
- Drawing (`ss2-app`'s `level_session`): `prepare_attachments` creates the held model's meshes once per
  `SkinnedModelData` (shared by every placement of that model, like `upload_skinned`'s skinned meshes), skipping a
  hidden or empty slot. Each frame, `pose_attachments` (called alongside `pose_skinned`) recomputes every visible,
  filled attachment's placement with `ss2_render_api::skinning::attachment_transform(placement_transform,
  placement_palette, bone, offset)` — the same function T04-006 built for exactly this — and resends the whole
  static world (`Renderer::set_world` replaces the full draw list, so the static batches, which do not move, are
  included unchanged alongside the attachments' freshly placed ones). A level with no attachments pays nothing
  extra: `pose_attachments` returns immediately. A level with attachments pays one `set_world` call per frame (a
  CPU-side instance-buffer rebuild, no mesh re-upload) instead of a handful of per-draw updates; a future task
  that gives `WorldBatch` an incremental per-instance update (as `SkinnedDraw::palette` already has) could remove
  this, but no retail level measured so far has enough attachments for it to matter.
- **The player's view-model weapon** (the roadmap line's own "weapon held in a hand for the player's view model")
  is not built here: there is no player character model, hand bone or weapon-selection state anywhere in
  `ss2-world`/`ss2-app` yet for an attachment to be placed on. Split off to **T04-049** (`docs/roadmap/T04-renderer.md`).

### Amendment 12: the stretch of an attachment slot (T04-061)

A slot also stretches what fills it (`docs/re/mdl.md`, "Attachment children", `.4.1`; `AttachmentChild::scale`, 386
of the 1,028 slots other than 1). `ss2_world::scene::Attachment` gains `stretch: Vec3`, and
`Attachment::local_matrix()` (offset, then stretch) is what a held model is drawn with on its bone.
`LevelScene::validate` refuses a stretch that is not finite or has a zero axis; the loader replaces such a value with
1 and logs a skipped line (none in the retail data, and none negative). The same matrix is
`ss2_format_mdl::AttachmentChild::local_matrix`, which carries the stretch down to the slots of the held model.

### Amendment 13: substitute models of breakable placements (T09-027c)

`LevelScene::add_movable_model(vfs, path, options, transform, entity)` loads one more model with its collision, appends
it with its materials and textures to the scene's tables and places it in `LevelScene::movable.instances`. The game
adds in this way what a model a script destroys turns into, at the same place and for the same entity serial, and
draws and collides only the one of the two that is there (`ss2_game::play::add_destruction_substitutes`). Nothing
existing changes. (T02-049: the placements that turn into one model share it in the scene, `add_movable_substitute`;
the renderer has always drawn placements that share a model, so nothing changes there either.)

### Amendment 14: ground crumbs (T04-064)

The grass tufts and pebbles a crumbs entity scatters over a model (`docs/re/projectile-classes.md` section 7.2).

- `ss2_format_wld::World::crumbs: Vec<Crumbs>`, one per `SCrumbsEntity` in list order. A field holds its gap,
  random margin, draw distance and fade length, its bags of kinds, its baked layout, the placement of the target
  model and the directional light. A kind has its model path, size range, height offset and colour gradient. The
  layout is the box in the target's frame, the grid size and the packed cells. The light is its colour, ambient
  and rotation.
- `ss2_world::scene::LevelScene::crumbs: Vec<CrumbField>`: the scattered crumbs, built by the loader
  (`ss2_world::load`, module `crumbs`). A `CrumbField` has its draw distance, fade length, light
  (`CrumbLight`: colour and ambient as stored, direction of travel), world-space tiles (`Aabb`) and crumbs. A
  `Crumb` has its model index into `LevelScene::models`, tile, position, yaw, uniform scale and linear colour.
  `Crumb::matrix()` is its model-to-world matrix. The crumb models join `LevelScene::models` without
  instances, so the static batches skip them. `LevelScene::validate` checks every index and number.
- `ss2_render::Renderer::set_crumbs(Vec<CrumbField>)` replaces the drawn fields. A render `CrumbField` has its
  draw distance, fade, optional `CrumbLighting`, its models as lists of `CrumbPart`, its tiles, and every
  `CrumbInstance`. A `CrumbPart` is a mesh, texture, tint and cutoff. A `CrumbTile` is a box and its
  `CrumbRun`s, each a model and a range of instances. A `CrumbInstance` is a matrix and a colour.
- The world pass draws the fields after the static batches with their own instanced pipeline. It skips tiles
  outside the view or farther than the draw distance, drops crumbs past that distance and thins out the last
  fade length metres by raising the alpha cutoff. Each field is lit by its own light.
- `Renderer::clear_world` drops the fields with the rest of the world.

All additions; nothing existing changes.

### Amendment 15: layered ground (T04-065)

The game's terrain material paints a ground from up to five tiled layers through a blend mask (`mtr.md`,
`CTerrainShaderArgs`). Drawing only the first layer, untiled, made the ground a blur.

- `ss2_render_api::scene_data::MaterialData::layered: Option<LayeredMaterial>`. A `LayeredMaterial` has the mask
  texture and its tiling, up to five `MaterialLayer`s and up to two shade layers. A `MaterialLayer` has a texture
  index, the colour as stored (sRGB-encoded, doubled by the game) and a tiling (`uv * scale + offset`).
  `MaterialData::textures()` lists every texture a material names; `validate` checks the layered numbers.
  `base_texture` stays the first layer, so a consumer that draws one texture still draws something sensible.
- `ss2_world::scene::ModelPart::mask_uvs: Option<Vec<[f32; 2]>>`: the mask's coordinates, one per vertex, for a
  part whose material is layered (the mesh's own UVs are the layers'). `LevelScene::validate` checks the count and
  every texture index of every material.
- `ss2_render::Renderer::create_layered_mesh(&MeshData, &[[f32; 2]])` uploads a mesh with mask coordinates, and
  `Renderer::set_layered(Vec<LayeredBatch>)` replaces what the layered pass draws. A `LayeredBatch` has a mesh,
  the mask, the layers and the shades as `LayerTexture`s (texture handle, colour, tiling), instances and an
  optional lightmap.
- The world pass draws the layered batches after the static ones:
  - each layer is laid over the ones below by its alpha times one mask channel: alpha, blue, green, red for the
    second to the fifth;
  - the shades multiply the result, the lightmap standing in for the second shade;
  - all of it is worked in the stored values with the game's doubling, then made linear. There is no other light.
- `Renderer::clear_world` drops the batches.

The new members are additions; every `MaterialData` and `ModelPart` literal gains a `None`.

### Amendment 16: water (T04-066)

A material drawn by the game's water shader (`CWaterShaderArgs`, `mtr.md`) has no base colour texture, so it was
drawn as the grey stand-in: `1_2_ApproachingVillage`'s river was a flat grey sheet. It now becomes a see-through
surface.

- `ss2_render_api::scene_data::MaterialData::water: Option<WaterMaterial>`. A `WaterMaterial` has:
  - the reflection image (`.2`);
  - the bump map (`.20`, tiling `.22` to `.25`) and the shade mask (`.10`), each an optional `MaterialLayer`;
  - the colour (`.1`, stored RGBA) and the fresnel amount (`.3`).

  `MaterialData::textures()` lists its textures too, and `validate` checks its numbers. When a material has both a
  refraction and a water config, the water config is the one used.
- A part drawn with water carries the mask's coordinates (`.11`'s UV map) in `ModelPart::mask_uvs`, as a layered
  part does (amendment 15). The mesh's own UVs are the bump map's (`.21`).
- `ss2_render::Renderer::set_water(Vec<WaterBatch>)` replaces what the water pass draws. Its meshes come from
  `create_layered_mesh`. A `WaterBatch` has a mesh, the reflection, the optional bump map and mask with their
  tilings, the colour, the fresnel amount, a ripple strength and instances.
- The world pass draws the water after the opaque world and the skinned models, alpha-blended, depth-tested and
  not depth-written:
  - the reflection image is laid on the screen and moved by the bump map;
  - it is tinted by the mask and the colour (the program's factor 8, times a constant light standing in for the
    light probe);
  - the opacity is the colour's alpha times the mask's alpha, less when the surface is seen straight on.
- Not drawn: the animated waves, the scrolling of the bump map, and the refraction of what is under the surface.
- `Renderer::clear_world` drops the batches.

The new member is an addition; every `MaterialData` literal gains `water: None`.

### Amendment 17: shade materials (T04-067)

Most of the game's surfaces use the shade shader (`CShadeShaderArgs`, `mtr.md`, `shaders.md`). Only its base texture
was used, and a blended one was drawn as a cutout: the zap gun's additive fins came out as black spikes, its
full-bright orange nozzle as a grey logo, its plasma panels dull and its lightning arc missing.

- `ss2_format_mtr::Modifier` gains its `target` (the parameter it drives, `.2`), its `period` (`.4`) and a gradient
  modifier's colour keys (`gradient`), with `Modifier::gradient_colour(phase)`.
- `ss2_render_api::scene_data::MaterialData::shade: Option<ShadeMaterial>`, set for every shade config with a base
  texture. A `ShadeMaterial` has:
  - the constant colour (`.1`, or the first colour of a gradient modifier on it, stored RGBA, RGB doubled by the
    shader);
  - full bright (common `.8`) and the blend mode (common `.1`, as a `ParticleBlend`);
  - the base texture's mapping (`.12` to `.15`, turned by `.17` degrees about the texture's centre) as a 2x3 matrix,
    `ShadeMaterial::mapping`;
  - up to three shade textures (`.20`, `.30`, `.40`) and the add texture with the add colour (`.6` times its alpha,
    the last group when the add colour is set), each a `MaterialLayer`. A layer on another UV map than the base
    texture's is left out.

  `MaterialData::textures()` lists its textures too, and `validate` checks its numbers.
- `ss2_render::WorldBatch` and `SkinnedDraw` gain `shade: Option<ShadeLook>`, the same look with renderer texture
  handles. The world shader then draws the game's shade program in stored values: the base texel times twice the
  colour, times twice each shade texel, times the light unless full bright, plus the add texture times the add
  colour, capped at 1; the alpha is the texel's times the colour's.
- A look whose blend mode is not opaque is drawn with that mode's blending (the particle pass's table), depth-tested
  and not depth-written, after the opaque world and models, in the order given; fog fades it towards what leaves the
  frame unchanged. The view model does the same after its own opaque parts.
- The app draws additive, additive-alpha, modulate, multiply and darken shade surfaces blended. Alpha and
  premultiplied blending depend on the order of the surfaces, so they stay a cutout (blend opaque) until the
  renderer sorts transparent surfaces.
- Not drawn: the modifiers' animation (colours stay at the start of their gradient, scrolling and random offsets
  stay at rest), a material's other configs (the specular and reflection passes; drawn since amendment 26), and shade
  textures on another UV map.

The new members are additions; every `MaterialData` literal gains `shade: None`, every `WorldBatch` and
`SkinnedDraw` literal `shade: None`.

### Amendment 18: the original's bloom and lightmap brightness (T04-068)

The jungle start was duller than the original: clouds grey instead of white, lightmapped stones, huts and cliffs half
as bright, and no glow. Reading `efxBloom` with the shipped `BloomEffect` programs end to end (`docs/re/environment.md`,
"What `efxBloom` computes") corrected amendment 6's chain; the shade programs' doubling and a frame of the original
corrected the lightmap factor.

- `Bloom::colour` (and `BloomVolume::colour`) is the stored colour (`0xAARRGGBB` bytes / 255), not linear: the chain
  works in the frame's stored values. On an sRGB target the renderer reads and writes the bloom's scene texture through
  a view without the sRGB decoding.
- `Renderer::set_bloom_bias(f32)` sets the video option `efx_fBloomBias` (clamped to 0..=10; below 0.1 no bloom), and
  `ss2_render::DEFAULT_BLOOM_BIAS` is the engine's default, 1. The app reads the value from the install's own
  `Content/SeriousSam2/Sam2.ini` (`[ProcRender]`; the menu writes 0, 0.8, 1, 1.1 or 1.2 there), else 1.
- The chain per bloom, replacing amendment 6's: `intensity = clamp(fade * strength * bias, 0, 2)` (skipped below 0.01);
  quarter-size steps from the frame's size, a side never below 128, until both are 128, each a 4x4 average; a contrast
  pass `texel * clamp(f0 + (x^8 - f0) * k, 0, 1)` with `x = 0.35 r + 0.5 g + 0.25 b`, `f0 = 2x^2 - x^3` and
  `k = min(high_pass / sqrt(bias), 1)`; a horizontal then a vertical blur with the centre and taps at 1.5, 3.5 and 5.5
  times `blur / 128` (`balance` below 1 narrows the horizontal spacing, above 1 the vertical one), weighted by the
  fixed table at `ramp` (it is the blur's width, not a tint) times the intensity, each pass capped at 1; then added to
  the frame times `2 * min(colour.rgb * sqrt(bias), 1) * colour.a`. The fade no longer scales the colour.
- A lightmap is doubled in stored values (its grey 127 is full light), on static and skinned draws and on full-bright
  shade surfaces alike, as the terrain already did (amendment 15). This replaces T03-039b's x1.
- Not changed: models without a lightmap keep the flat light (the original lights them from the level's lights), and
  the view model is still drawn after the bloom (amendments 19 and 20 change both).

### Amendment 19: models lit by the level's own lights (T04-073)

Models without a lightmap (the palms, characters, items, the view model) were drawn by a flat light from the camera:
the palms at the jungle start came out dull and greener than the original's sunlit yellow. The original lights such a
model once per frame from the level's light sources and folds them into nine spherical-harmonic coefficients per
colour channel, which its shade vertex program evaluates at each normal (`docs/re/lighting.md`,
`docs/re/wld-lighting.md`).

- `ss2_format_wld::World::lights: Vec<Light>`: every `CPointLightSource` and `CDirectionalLightSource` with its
  colours, dark flag, dynamic intensity and world placement, a point light's hot spot, fall-off, cone and soft angle,
  and a directional light's box and baked `CShadowBuffer` (`ShadowBuffer`).
- `ss2_render_api::scene_data::SceneLight` (with `SceneLightKind` and `ShadowMap`, the depth map shared behind an
  `Arc`) carries one light to the renderer; `ss2_world::scene::LevelScene::lights` holds the level's, in the file's
  object order, and `validate` checks them.
- `ss2_render::Renderer::set_lights(Option<Vec<SceneLight>>)`: `None` (the default, and after `clear_world`) keeps the
  flat light; `Some` lights every model without a lightmap the original's way. Static batches take their light in
  `set_world`, so it is called first; skinned draws and the view model relight when they move. The app calls it at
  every level upload, before the static batches.
- Per model (a placement and the box around every part drawn with it, the bind pose for a skinned model): the ambient
  colours and each light turned into a distant light, by the original's rules: a directional light scaled by the
  shadow buffer at the model's centre and faded outside its box; a point or spot light faded from its hot spot to its
  fall-off, by its cone, and when it is small next to the model, with half its ambient; dark lights multiply after the
  additive ones; a level with no light at all gets the original's grey default. The colours keep the original's byte
  arithmetic, so the coefficients are in stored values.
- The world shader evaluates them per vertex. A lit shade surface is the base texel times four times the colour times
  that light, capped at 1, then the shades and the add texture as before; a lit surface without a shade look is drawn
  as one of the neutral colour (one half). Lightmapped, full-bright and unlit surfaces do not change.
- Left out: the light grid (every light is tested; the distance tests drop the same ones), the basis the original
  rebuilds from a directional light's direction for its box test (the light's own axes are used), and the clamp per
  vertex (the light is clamped per pixel). The crumbs keep their own light (amendment 14).

`World` and `LevelScene` gain a field; their literals gain `lights: Vec::new()`.

### Amendment 20: the view model before the bloom (T04-075)

The held weapon was drawn after the bloom, so its glowing parts (the zap gun's orange panels) did not glow. The
original queues the weapon's rendering command before its post-processing effects (the bloom), and after the haze, in
the one sorted command list of the view; the weapon's own projection and depth range are set when its command runs.

- `ss2_render::Renderer` draws the viewmodel pass right after the world pass into the same target, then runs the
  blooms on both. Without a bloom nothing changes.
- With a render scale below 1 the view model is now drawn with the world at the scaled size and upscaled with it,
  where it was drawn at the window's size after the upscale (T04-020b).
- The view model is still not fogged (the original's haze comes before the weapon).

No signature changes.

- **Feed the RFC 0002 `RenderWorld` contract directly.** It refers to models by `ModelId` through a resource
  registry that has no implementation behind it; building that first (T04-026) is more work than the MVP
  needs. The direct API here is what T04-026 will wrap.
- **Put `LevelScene` in `ss2-render-api`.** Rejected: it carries collision data and spawn points, which are
  not rendering concerns. `ss2-world` is the level-instance crate (T07-023).
- **Let format crates produce `LevelScene` themselves.** Rejected: format crates stay independent of the
  renderer and world crates; the adapter lives in `ss2-world`.

### Amendment 21: placements that break where they stand (T09-163)

Houses, palms and rocks can be shot to pieces. They are too many to take out of the batches and the static mesh (a village
level has some 250), so they stay where they are and the scene says what each turns into:

- `LevelScene::breakables: Vec<Breakable>`, empty as loaded. A `Breakable` names a placement (`PlacementRef::Static` or
  `Animated`) and the models of its later phases (`phases`, indices into `models`). `LevelScene::placement(PlacementRef)`
  gives the placement's transform, collision flag and entity serial.
- `LevelScene::add_models(vfs, paths, options)` loads models into the tables without placing them.
- `collision::build_static` puts the later phases' triangles into the static world and takes them out until their turn
  (RFC 0007 amendment 3); `collision::breakable_triangles(scene)` says which triangles each phase of each breakable is.
  Triangles without area are now left out before the mesh is built, so the materials stay in step with the triangles.

The game decides which phase is shown and collided; the app leaves the others out of the batches.

### Amendment 22: material modifiers (T04-070)

Amendment 17 drew a gradient's first colour and left every offset at rest, so the jungle's waterfalls stood still and
the zap gun's panels did not pulse. The original evaluates each animating modifier of a material every frame at the
animation clock and writes the result over the argument the modifier names by its display name (`docs/re/mtr.md`,
"Modifiers", which also gives the graphs' formulas).

- `ss2_format_mtr::Modifier` gains `source: String` (`.1`, the name a model may hand a value down under) and
  `graph: Option<Graph>` (a float graph's kind, stretch and points); `target` is `.2`, a display name.
- New module `ss2_render_api::material_animation`: `ShadeAnimation` (tracks of a `ShadeTarget`, a period and a
  `MaterialCurve`, a gradient or a `GraphCurve`, plus the base texture's stretch, offset and turn as given) with
  `apply(time, &mut ShadeFrame)`, and `phase`. A target is the constant colour, the add colour (`illumination`), or a
  texture's offset or stretch along `u` or `v` (the base texture, shade texture 0 to 2, the add texture), or the base
  texture's turn.
- `ShadeMaterial::animation: Option<Arc<ShadeAnimation>>`; `ShadeMaterial` and `MaterialData` are no longer `Copy`,
  and every `ShadeMaterial` literal gains `animation: None`. `validate` refuses an animation with a non-finite number
  or a graph without points; a track on a texture the look does not draw changes nothing. The look's numbers stay its look before any modifier runs (a
  gradient on the colour gives its first colour, as before).
- The loader reads a shade config's gradients and float graphs whose target it draws. A normal-mapped config
  (`CPixelightShaderArgs`) whose diffuse texture a modifier moves or recolours becomes a shade material of its
  diffuse texture (colour `.1`, the common blend and full-bright members, mapping `.12` to `.17`), so the waterfalls
  move; other normal-mapped configs are unchanged.
- `ss2_render::ShadeLook::animation` (no longer `Copy`) and `Renderer::set_animation_time(f64)`: the renderer keeps the
  uniform of every static batch, skinned draw and view-model draw whose look animates, and rewrites it before each
  frame at that clock. The app gives `animation_time` every frame (the clock the models' animations already run on);
  a level screenshot gives its `--script` time.
- Left out: the random graph draws from its own generator, not the engine's table (the same flicker, other numbers);
  constant modifiers and values handed down by a model (a modifier with a source name the frame holds); the
  modifiers of water, terrain, refraction, specular and other classes; argument targets other than the ones above
  (`fade start`, `bump strength`, ...).

### Amendment 23: water waves and the modifiers of water and layered ground (T04-076)

Amendment 16 drew water flat and still, and amendment 22 ran only the shade looks' modifiers, so the rivers of
`1_1_jungle` and `1_2_ApproachingVillage` did not move. The original's water shader (`CWaterShader` with the shipped
`WaterShader_*` programs, `docs/re/mtr.md`, "Water") lifts the surface by four waves and tilts its normal, which
moves the bump map and the reflection; its modifiers make the waves travel and the bump map scroll.

- `ss2_render_api::material_animation`: `MaterialTrack<T>` (a target, a period and a `MaterialCurve`, with `number`,
  `colour` and `is_valid`); `ShadeTrack` is now `MaterialTrack<ShadeTarget>` (its literals are unchanged).
  `WaterAnimation` (tracks of a `WaterTarget`: the colour, a wave's height, length, direction or offset, the bump
  map's stretch, offset or turn) with `apply(time, &mut WaterFrame)`; `LayeredAnimation` (tracks of a
  `LayeredTarget`: one of the stretch and offset numbers of a layer or a shade) with `apply(time, &mut [[f32; 4]; 7])`.
- `WaterMaterial` gains `bump_rotation` (`.27`), `scattering` (`.28`), `ripple` (the ripple bias `.8`), `waves`
  (height, length, direction in degrees and offset of the groups `.30` to `.60`), `wave_strength` (`.7`), `flatness`
  (`.6`) and `animation: Option<Arc<WaterAnimation>>`; `LayeredMaterial` gains `animation:
  Option<Arc<LayeredAnimation>>`. Neither is `Copy` any more. `validate` checks the new numbers.
- The loader reads them, and a water config's modifiers on `constant color`, `N wave height/length/direction/offset`,
  `bump stretch/offset U/V` and `bump rotation`, and a terrain config's on `N layer stretch/offset U/V` (layers 1 to 5)
  and `N shade ...` (shades 1, 2) whose texture is drawn.
- `ss2_render::WaterBatch` gains the same numbers and `animation`; `LayeredBatch` gains `animation`. The renderer
  rewrites an animated batch's uniform before each frame at the clock of `Renderer::set_animation_time`.
- The water pass now draws the original's program: each wave lifts the vertex along its normal by
  `height * strength * fade * sin(2 pi (x cos d + z sin d - offset) / length)` in the mesh's own space, `fade` falling
  from 1 at the eye to 0 at the flatness distance; the normal's `x` and `z` lose the summed `height * strength * fade *
  cos(...)` times the sum of the four directions; the bump map is mapped as a shade texture (stretch, offset, turn) and
  moved by minus a hundredth of the tilted normal's `x`, `z`; the reflection's screen position moves by minus 0.75 of
  them in clip space; the bump map is read again at its coordinates swapped and times 0.75, and the two are mixed by
  `1 - 0.75 * scattering`; the ripple is a tenth of the ripple bias (it was a fixed 0.02). Heights below 0 count as 0,
  lengths below 0.01 as 0.01.
- The wave weights the original reads from a skinned mesh's bone weights are not used: static water has none, so every
  wave is at full strength, as in the original.
- Left out: the refraction configs (the portal's `bump offset V`, the rivers' refraction of what is under them) are not
  drawn at all, so their modifiers do not run; the light probe stays a constant; a layer's turn (`N layer rotation`) is
  not drawn.

`WaterMaterial`, `LayeredMaterial`, `WaterBatch` and `LayeredBatch` literals gain the new fields.

### Amendment 24: constant modifiers and values a placement hands down (T04-077)

Amendment 22 left out constant modifiers and the values a model hands down, so the palms of `1_1_jungle` were drawn
with the colour their material stores (`0xFF787878`) where nearly every placement gives a darker one (`0xFF575757`),
and a tree's leaves ignored their `LeavesColor`. The original keeps a stack of modifier frames while it draws
(`docs/re/mtr.md`, "Modifiers"): a model instance pushes its own modifier list (`CModelInstance.4`), a material's
shader pushes a copy of the outer frame plus its config's modifiers, and an argument reads the first value of its
display name and kind. A modifier with a source name that the frame holds renames that value instead of adding its
own, so a placement's value reaches the material under the name the material asks for.

- `ss2_format_mtr::Modifier` gains `value: Option<Param>` (a constant modifier's `.3`) and `Modifier::from_object`.
- `ss2_format_wld::StaticModel` gains `modifiers: Vec<Modifier>`: the instance's whole list, an oven modifier listed by
  its class with the name it pushes the lightmap under as the target.
- `ss2_world::scene::Instance` and `SkinnedInstance` gain `materials: Option<u32>`, an index into the new
  `LevelScene::material_sets: Vec<Vec<u32>>` (one material per part of the placement's model); `None` draws each part
  with its own material. `LevelScene::part_material(materials, part, own)` picks one; `validate` checks every index
  and that a list has one entry per part. Placements of one model that hand down the same values share a list.
- The loader reads every config in its frame: a winning constant overwrites the stored argument; a winning gradient or
  float graph is the one modifier on that argument, named by it. A UV map is never overwritten (the mesh's
  coordinates were picked by the stored one), nor is an argument by a texture embedded in the world, nor the look's
  base texture by none. Common members (blend type, alpha test and threshold, double sided, full bright) take
  constants.
- The app groups a model's unlit placements by their list (one batch per list and part), draws a lightmapped,
  animated or carried placement's parts with its list, and makes each part's mesh once.
- Left out: a material that renames the placement's lightmap away (`3 texture` to `Ignore Texture` and the like)
  still gets it; modifier lists on mesh surfaces (one in the retail data) are not read.

### Amendment 25: refraction (T04-078)

Glass was a faint stand-in pane and the refraction configs (`CRefractionShaderArgs`, 38 in the retail data) were not
read, so a glass bottle showed nothing of what is behind it and the rivers' refraction (their bed, bent) was missing.
The original draws a refracting surface over a copy of the picture drawn so far (`docs/re/mtr.md`, "Refraction").

- `ss2_render_api::scene_data::MaterialData` gains `refraction: Option<RefractionMaterial>`: colour, distortion,
  ripple, bump map and shade mask (texture and tiling each), whether it is bent alike from both sides, and the
  modifiers on its colour and bump tiling (a `WaterAnimation`). `validate` and `textures` cover it. A glass part keeps
  the faint pane in the other fields for a renderer that does not draw refraction; a water material may carry one too
  (drawn under its surface).
- `ss2_render::RefractionBatch` (mesh made with `create_layered_mesh`, its model-space box, the look, the placements)
  and `Renderer::set_refraction`. The world pass is split when a placement is big enough on the screen to refract:
  after the opaque world, the picture is copied, the refracting surfaces are drawn over it, then the water and the
  blended surfaces. A target that cannot be copied shows mid grey through them (as the original with no picture).
  Window surfaces ask for `COPY_SRC` when the adapter allows it; the bloom and scaled targets have it.
- The app sends every static placement's refracting parts (lightmapped or not) as refraction batches; breakable
  glass switches with its phase like the rest.
- Skinned draws refract too (T04-080): `SkinnedDraw` gains `refraction: Option<RefractionLook>` (the look part of
  `RefractionBatch`, which now holds it as `look`). The refraction pass draws such a draw with its bone palette at
  its live transform, and its plain draws are not made, so a part a mover carries, a script shows or an animation
  poses is bent where it stands with no work per frame. The loader gives animated models' glass surfaces without a
  colour texture the same material as static ones. The view model is drawn without refraction.
- Held models (attachments) and the other parts drawn as `WorldBatch`es outside the level's placements (doors with a
  static body, items) still show the faint pane; no model of the game's data is one with glass (T04-087).

#### Per-placement refraction copy (T04-081)

When a refracting placement is visible, the renderer projects its bounds to find the crop
in the current viewport. It copies the target's crop and scales it into a reusable
power-of-two scratch texture. The draw uses normalized crop coordinates and clamps displaced
samples to the scratch texture edge. Intersecting the near plane can make the crop use the
whole viewport. Fully clipped placements skip the copy.

Every placement makes its copy before it draws into the color target, and after every earlier
refractor its crop shows. The opaque world and earlier refractors are visible to the copy.
Placements in a row that do not touch on the screen, and need scratch textures of different
sizes, make their copies first and then share a pass (T04-178); the last of them are drawn in
the pass of the water and the blended surfaces, before these. Targets without copy support retain the neutral gray sample.
The sizing and sampling rules are in [the material specification](../re/mtr.md#refraction-copy-and-its-edges-t04-081).

### Amendment 26: a material's later configs (T04-071)

Only one config of a preset was drawn, so the specular and reflection layers of the zap gun (its plasma panels' shine,
its body's reflection) and of many other models were missing. The original draws every PC config of a preset in turn,
each as its own pass with its own blend type, depth tested "less or equal" (`docs/re/mtr.md`, "Several configs",
"Specular", "Reflection").

- `ss2_render_api::scene_data::MaterialData` gains `passes: Vec<MaterialPass>`: the configs after the one its other
  fields draw, in order. A `MaterialPass` is its own base texture, its alpha test and a `PassProgram`: `Shade`
  (`ShadeMaterial`), `Specular` (`SpecularMaterial`: colour, highlight colour, exponent, gloss attenuation, full
  bright, blend, the diffuse mapping, detail and shade maps) or `Reflection` (`ReflectionMaterial`: colour, cube map,
  the opacity's two angle terms, bump map and power, shade map and strength, full bright, blend). The two new
  structs and `TiledTexture` (a texture and its tiling) take the texture's type as a parameter, `u32` by default, so
  the renderer uses them with its handles. `validate` and `textures` cover the passes.
- `TextureData` gains `cube: bool`: six square faces per level, in the order +X, −X, +Y, −Y, +Z, −Z; the loader reads
  cube maps (they were refused before) and the renderer uploads them as cube textures.
- `ss2_render::WorldBatch` and `SkinnedDraw` gain `passes: Vec<PassLook>` (`ss2_render::PassLook`: texture, alpha
  cutoff, `PassLookProgram::{Shade, Specular, Reflection}`). Each pass is drawn right after its draw, with the same
  vertices and placements, depth tested greater-or-equal (reverse-Z) so it lands on what the draw left in front; an
  unblended pass writes depth, a blended one does not. A shade pass uses the world shader; specular and reflection
  passes their own (`passes.wgsl`), with the same vertex stages. Pipelines are built the first time a level or weapon
  needs one.
- The specular program's light is the **average light** of the lights around the model (its direction and colour,
  computed with the light probe's coefficients and given per static instance and per skinned draw); the reflection
  needs the turn from a draw's space to the world (the view model's is the camera's), given with a skinned draw's
  lighting. A reflection's bump map is turned into the world by a tangent frame taken from the screen-space
  derivatives of the position and the texture coordinates, since meshes carry no tangents.
- The app builds the passes of every model it draws (`level_session::pass_looks`); a pass's blend type is drawn as
  it is, alpha blending included (it lands on its own first config's pixels, so the order of surfaces does not
  matter as it does for a first config).
- Left out: configs before the one drawn first (a preset whose first config has no base texture), configs of the
  other classes after the first (normal-mapped, terrain, blend), a pass whose own texture is on another UV map, the
  reflection's height-map (parallax) variant, and a first config that is itself specular or reflection (still drawn
  as its plain texture; drawn by its own program since amendment 27).

The new members are additions; every `MaterialData` literal gains `passes: Vec::new()`, every `TextureData` literal
`cube: false`, every `WorldBatch` and `SkinnedDraw` literal `passes: Vec::new()`.

### Amendment 27: a first config drawn by its own program (T04-082)

A preset whose first config is a specular one (746 presets: the tank's and many enemies' bodies, rocks, the basketball
hoop of the jungle) or a reflection one (148) was still drawn as a plain texture, and its later configs were not
drawn at all. The original draws the first config like any other, with its own program (`docs/re/mtr.md`, "Several
configs").

- `ss2_render_api::scene_data::MaterialPass` gains `replaces_base: bool`. The loader turns such a first config into
  the first pass with `replaces_base` set, followed by every PC config after it as amendment 26 has them. The mesh
  part is built on the coordinates of the first config's first texture (its diffuse, bump, detail or shade map), and
  a later pass whose texture is on other coordinates is left out. The other fields of the `MaterialData` stay a
  stand-in for a renderer without passes. `validate` refuses `replaces_base` on any pass but the first. The values a
  placement hands down reach the first config's modifiers too.
- `ss2_render::PassLook` gains `replaces_base: bool`. A draw whose first pass replaces it skips its own draw call
  (its vertices, placements and lighting stay bound for the passes) and the first pass is drawn in its place:
  unblended, with the opaque pass pipeline (depth tested greater-or-equal, reverse-Z, and depth written) among the
  opaque draws; blended, among the blended ones with its blend type. A later pass that replaces the draw is an error.
- The app hands the flag on (`level_session::pass_looks`). As for a draw, an order-dependent blend (alpha,
  premultiplied) on a replacing pass becomes an alpha-tested opaque one (cutoff 0.5) until the renderer sorts
  transparent surfaces.

The new members are additions; every `MaterialPass` and `PassLook` literal gains `replaces_base: false`.

### Amendment 28: a material that renames its placement's lightmap away (T04-079)

Amendment 24 left out one case of the modifier frame: an oven modifier hands a placement's lightmap down under a name
(`3 texture`, `LightMap`, `2 shade texture`), and a material's own constant modifier with that name as its source
renames it (`docs/re/mtr.md`, "Modifiers"). Renamed to an argument of the material (`LightMap` to `3 texture`) the
lightmap is still read; renamed to any other name (`Ignore Texture`, `Null`, or `3 texture` to `LightMap`) no
argument finds it, and the original draws that material without the lightmap: lit by the light around the model, or
full bright when the placement hands `full bright` down.

- `ss2_render_api::scene_data::MaterialData` gains `drops_lightmap: bool`: a part drawn with that material is drawn
  without its placement's lightmap. Only a lit placement's material list (`LevelScene::material_sets`, amendment 24)
  holds such a material; every other material has `false`.
- The loader reads it from the config the material's fields draw, in the placement's frame. A placement whose list
  holds nothing but an oven modifier now gets a material list too when one of its materials drops the lightmap (it
  shares the model's own materials otherwise, as before). A lightmap left under the oven's name is drawn as before,
  whether or not the material has an argument of that name.
- The app gives such a part no lightmap (`level_session::part_lightmap`), for static, animated and carried
  placements alike.

The new member is an addition; every `MaterialData` literal gains `drops_lightmap: false`.

### Amendment 29: shade textures on a second UV map, and alpha blending sorted (T04-072)

Each texture of a shade config names its own UV map, and the original binds each one's coordinates. In
`1_1_jungle` and `1_2_ApproachingVillage` the palms' darkening gradients, the branches', forest edges' and lianas'
stains and the rocks' detail maps are on another UV map than the base texture's, and were left out. Alpha and
premultiplied blending depend on the order of the surfaces, so such shade surfaces (the waterfalls' water, the goal's
net) were drawn as cutouts.

- `ss2_render_api::scene_data::ShadeMaterial` gains `second_uv: [bool; 4]`: which of the three shade textures and the
  add texture are laid on the mesh part's second coordinates. The loader takes as the second UV map that of the first
  shade or add texture on another map than the base texture's (an id of 0 names none); the parts drawn with such a
  material carry that map's coordinates in `ModelPart::mask_uvs`, as a layered ground's mask does, and an animated
  model's parts in the new `SkinnedPart::mask_uvs` (most of these plants sway). A texture on a third map is still
  left out, and so is every one of a later config drawn as a pass (amendment 26).
- `ss2_render::ShadeLook` gains `second_uv: [bool; 4]`. The world shader reads the flagged textures with the mesh's
  second coordinates: a static mesh made with `Renderer::create_layered_mesh` or a skinned one made with the new
  `Renderer::create_skinned_mesh_with_second_uvs` has them, bound as a fourth vertex buffer (location 15 static, 11
  skinned); a mesh without them binds its lightmap UVs there, never read. A batch or skinned draw whose look flags a
  texture on a mesh without second coordinates is an error.
- Blended surfaces: after the opaque world and models, the order-free modes are drawn as amendment 17 has them, then
  the alpha and premultiplied ones back to front: each instance of a static batch and each skinned draw by the
  distance from the eye to the centre of its placement's box (the boxes of every mesh drawn with the same matrix; the
  original sorts its objects by such a distance), the ones at the same distance in the order given. The view model
  does the same after its own order-free blended parts. Depth tested, not depth written, as before.
- The app draws every blended shade surface blended (`drawn_blended`) and keeps all its texels, and a first config
  drawn in place of a draw (amendment 27) the same way; a static level part whose material flags a second-map
  texture, and a level's animated part that has second coordinates, is made with them
  (`level_session::reads_second_uvs`). Doors, movers, items, attachments, characters and the view model still leave
  such textures out (`shade_look`'s `second_uvs` is false for them).

The new members are additions; every `ShadeMaterial` and `ShadeLook` literal gains `second_uv: [false; 4]`, every
`SkinnedPart` literal `mask_uvs: None`, and `skinned_parts`' material closure returns the second UV map too.

### Amendment 30: second-map shade textures on every model, and in shade passes (T04-084)

Amendment 29 drew shade textures on a second UV map for the level's own static and animated placements only. The
loader already gave every model it builds (`load_standalone_model`, a held model, a carried placement) its second
coordinates, but the app drew the rest without them: the Primitives' body stripes in `1_1_jungle` and
`1_2_ApproachingVillage` were left out, and so was every second-map texture of a shade config drawn as a pass.

- Every draw path of the app now makes a part's mesh with its second coordinates when its material reads a texture
  there, and tells `shade_look` so: characters and their held models and tools, the view model, doors, carried
  placements (movers), items and the level's animated placements' attachments (`level_session::create_part_mesh`,
  `level_session::create_skinned_part_mesh`).
- A later shade config drawn as a pass (amendment 26) reads its shade and add textures on the part's second
  coordinates as the first config does (`ShadeMaterial::second_uv` of `PassProgram::Shade` is now filled); when the
  config drawn first needs no second UV map, the first one a shade pass needs is taken. The passes after a config
  drawn by its own program (amendment 27) still read none. `level_session::pass_looks` takes the same `second_uvs`
  as `shade_look`; the renderer needs no change (a shade pass is drawn by the world shader with the draw's buffers).
- A texture on a third UV map is still left out: the static world pipeline already uses all 16 vertex attributes
  wgpu guarantees, so a third set of coordinates needs the second buffer widened (follow-up). In the two levels that
  is one stain texture, in three of the materials their models are built with.

No boundary type changes; `ModelPart::mask_uvs` and `SkinnedPart::mask_uvs` are now also given for a material whose
shade pass alone reads the second map.

### Amendment 31: the player's crumb settings, and the view's factor on draw distances (T04-090)

The original scales every crumb field by two console variables its video options write into the install's
`Content/SeriousSam2/Sam2.ini` (crumbs levels 0 to 4: distance and density biases 0.5 and 0.5, 0.75 and 0.666,
1 and 1, 2 and 1.1, 3 and 1.25; level 0 also turns crumbs off with `crm_bAllowRendering`), and scales the draw
distance by the view as well. Without them the grass ended at about a third of the original's distance.

- The loader (`ss2_world::load`) reads `crm_bAllowRendering`, `crm_fDistanceBias` and `crm_fDensityBias` from that
  file in its VFS, defaulting to the engine's own 1, 1 and on, with both biases kept in 0.2 to 5. A field's gap is
  divided by the density bias; `CrumbField::max_distance` and `fade_length` are multiplied by the distance bias;
  with rendering off no field is scattered.
- `ss2_world::load::ini_number(text, name)` is the reader of such a `name = value;` file (moved from the app).
- The renderer multiplies both lengths by the view's `1 / tan(horizontal fov / 2)` (1 for an orthographic view),
  for the tile cull and in the crumb shader, so `ss2_render::CrumbField`'s lengths are now those of a view 90
  degrees wide.
- The options file lies loose beside the archives, which alone `mount_install` mounts: the app serves that one file
  over them (`GameData::open`). This also makes amendment 18's bloom bias reach the renderer, which until now always
  got the default.

One addition (`ini_number`); no boundary type changes.

## Compatibility and migration

All additions; no existing signature changes. New dependencies: `ss2-render -> ss2-render-api` (already in
RFC 0002's diagram), `ss2-world -> ss2-render-api, ss2-physics, ss2-vfs`, and `ss2-app -> ss2-world,
ss2-physics, ss2-game, ss2-render-api`. New crates `ss2-format-wld` and `ss2-format-mdl` depend only on
`ss2-core`, `ss2-meta` and other `ss2-format-*` crates.

### Amendment 32: lens flares and lamp glows (T04-089)

`ss2_render_api::flares` adds `Flare<T>` and `FlarePart<T>` (the values of the original's flare entity and its
configuration, the texture as a generic key) with the CPU part of the drawing (`FlareView`, `part_color`).
`LevelScene::flares` holds them with scene texture indices; `Renderer::set_flares` takes them with texture handles once
per level, and they are dropped with the world. The renderer draws them after the world (before the view model) and
the screen glare after the bloom; nothing per frame is asked of the app. A flare within the sky viewer's reach is
marked `background`: its position is an offset from the camera and any world geometry hides it.

### Amendment 33: crumb parts that are full bright (T04-092)

`ss2_render::CrumbPart` gains `full_bright: bool`, the shade material's full-bright flag. A full-bright part is
drawn as `texture * colour * 2` whatever light its field has (the game's shade program for a material that is not
lit); a lit part is drawn as before. The grass tufts of `1_1_jungle` are full bright, the pebbles are lit. The app
fills the flag from the part's `ShadeMaterial::full_bright`; a part without a shade material is lit.

### Amendment 34: multisampled anti-aliasing of the world (T04-093)

`ss2_render::Renderer` gains `set_msaa(samples: u32) -> u32` and `msaa() -> u32`. The world, the view model, the
flares, the particles and the debug lines are drawn into multisampled colour and depth targets (the count lowered to the
nearest the device supports for the frame's format and the depth buffer, 1 always possible) which are resolved into
the frame after every pass; the UI, the render-scale upscale and the screen glare stay single-sampled. With more than
one sample, the opaque pipelines of the world, of the skinned models and of the ground crumbs write an alpha-tested
material's edge as alpha-to-coverage (the alpha sharpened to about a pixel around the material's reference) instead of
discarding below it; blended surfaces and the later passes of a material are unchanged. The pipelines depend on the
count, so a change of count drops the world (`world_generation` changes) and the owner uploads it again: set it before
the level is uploaded. The default is 1 sample, so nothing changes for a caller that does not set it.

The app reads the original's option `gfx_iAntiAliasing` from the install's `Sam2.ini` (a level 0 to 4, clamped as the
original clamps it; 2 when the file or the line is missing, the value the install ships) and asks for `1 << level`
samples before a level is uploaded; `SS2_ANTI_ALIASING` (a level) overrides it as a diagnostic. The device is asked for
the adapter-specific format features, where it has them, so counts of 2 and 8 can be used besides the guaranteed 4.

### Amendment 35: shade textures on a third UV map (T04-086)

Amendments 29 and 30 read a shade or add texture on the part's second UV map; a texture on a third one (the stain
`Stain06` over the `1_2_ApproachingVillage` bushes' gradient) was left out, because the static world pipeline already
used all 16 vertex attributes wgpu guarantees.

- The world pipelines' second-coordinates buffer is widened from two floats to four per vertex: the second map's
  coordinates in `xy` and the third map's in `zw`, in the same attribute slot, so the pipelines use no more
  attributes. A mesh without such a buffer is given a shared zeroed one (never read).
- `ShadeMaterial::third_uv` and `ShadeLook::third_uv` flag, as `second_uv` does, the layers read on the third
  coordinates (a layer is on one set at most). The loader names the third map as the first shade or add texture map that
  is neither the base texture's nor the second one; `ModelPart::third_uvs` and `SkinnedPart::third_uvs` carry its
  coordinates (only with `mask_uvs`), and the validation checks them like `mask_uvs`.
- `ss2_render::Renderer::create_shade_mesh(mesh, second, third)` replaces `create_layered_mesh` for static meshes
  read for shade textures on other UV maps (`create_layered_mesh` stays for the layered ground, water and
  refraction masks); `create_skinned_mesh_with_third_uvs(mesh, second, third)` is `create_skinned_mesh_with_second_uvs`
  with the third set. A draw that flags a layer on coordinates its mesh does not have is an error, as before.
- The app (`level_session::MeshUvs`, `model_part_uvs`, `skinned_part_uvs`) tells `shade_look` and `pass_looks` which
  sets a mesh was made with, and a layer on a set it lacks is left out.

### Amendment 36: the reflection's parallax variant and mesh tangents (T04-083)

The reflection program's variant with a height map (offset mapping) was left out, and the bump map was read as an sRGB
colour (its directions came out skewed on an sRGB target) and turned by a frame from screen-space derivatives only.

- `ss2_render_api::scene_data::HeightMap<T>` (texture, `scale`, `bias`) is new; `ReflectionMaterial` gains
  `height: Option<HeightMap<T>>`. The loader fills it when the config has a bump map, a height map (`.30`) and a
  bump power times coefficient (`.31`, default 1) above zero, with `scale` and `bias` that product times 0.04 and
  -0.02 (`mtr.md`, "Reflection"). `MaterialPass::textures` names the height texture; every `ReflectionMaterial`
  literal gains `height: None`. `ss2_render::PassLookProgram::Reflection` carries it (`level_session::pass_looks`).
- The pass shader reads the height map at the bump map's coordinates through the detail map's binding and moves the
  bump and shade maps' coordinates by `(height * scale + bias)` times the eye's direction in the surface's frame.
- `ss2_render_api::skinning::SkinnedVertex` gains `tangent: [f32; 4]` (last, 72 bytes now: the bind-pose tangent and
  the bitangent's sign; all zero for a mesh without tangents). The loader copies the surface's tangent stream; a
  literal that has none writes `[0.0; 4]`. The reflection pass reads it for skinned draws (a new vertex attribute
  location 10 of the pass pipelines only) and uses its smooth direction in place of the derivatives' when the two agree;
  static meshes (`MeshVertex`) still have none (follow-up).

### Amendment 37: the display gamma ramp (T04-107)

The original's only final-image step besides bloom is the display gamma ramp: after the picture is drawn, a table of
256 entries per colour made from its video options is handed to the display. `ss2_render::GammaRamp` (new, in the
crate root) holds those options: `gamma`, `brightness`, `contrast`, a `bias` per colour and `levels`, held to the
ranges the original clamps them to (gamma 0.1 to 10, brightness -0.9 to 0.9, contrast 0.1 to 10, biases 0 to 10, levels
2 to 256) by `GammaRamp::clamped`. For a stored value `c`: `x = c^(1/gamma)`, `v = (x - 0.5) * contrast + 0.5 +
brightness`, `v` rounded to one of `levels` steps, the step times the colour's bias, held to 0..=1 (`GammaRamp::map` is
the table's entry).

`ss2_render::Renderer` gains `set_gamma_ramp(GammaRamp)` and `gamma_ramp()`. The default ramp is the shipped one
(gamma 1, brightness 0, contrast 1, biases 1, 256 levels), the identity to within one step, and **draws no pass**, so a
caller that never sets one, and a player who never moves a slider, see exactly what they saw before. Any other ramp
draws the whole picture (world, bloom, interface) into an intermediate texture (the frame's own size, without sRGB
decoding, as the bloom's scene texture) and writes it to the frame through one full-screen pass, in the values the
frame stores; the same holds for the captured images (`render_*_to_image`, `capture_*`). The app reads
`gfx_fGamma`, `gfx_fBrightness`, `gfx_fContrast`, the three biases and `gfx_iLevels` from the install's `Sam2.ini`
(all the identity as shipped), takes the biases and levels from there, and lets the options screen's gamma, brightness
and contrast rows (`GameSettings::display`, the original's sliders: 0 to 100 in steps of 2, 50 the shipped value) replace
the other three once the player has chosen one. `SS2_GAMMA`, `SS2_BRIGHTNESS` and `SS2_CONTRAST` replace one value in the
`--shot` picture.

### Amendment 38: the light around a model and the target's colour space, for blob shadows (T05-100)

The original's default dynamic shadow (shadow quality 1) is a soft disc laid on the ground under a moving thing, along
the direction of the light around it and darkening by that light's colour. The app casts the ray (it owns the level's
collision) and draws the disc through the particle pass (blend type 506, `ParticleBlend::Darken`), so the renderer
only has to say what light is around a model and whether it blends in linear values:

- `ss2_render::Renderer::average_light(transform, bounds) -> Option<([f32; 3], [f32; 3])>`: the unit direction towards
  the one light the level's lights (`set_lights`) make around a model drawn with `transform` whose own box is
  `bounds`, and its colour in stored values 0 to 1; the same light the specular program shines with (amendment 26).
  `None` while the level has no lights set.
- `ss2_render::Renderer::target_is_srgb() -> bool`: whether the frame's format is sRGB. The original blended stored
  values; a darkening blend on a target that blends linear values has to be given a corrected colour.

Nothing is drawn by the renderer itself and no scene type changes. The quality setting `shadows` (`Off` draws none)
is read by the app.

### Amendment 39: outlines of skinned instances, for shadows with a shape (T04-011)

The original's best dynamic shadow draws the character from the light's side into a small picture and lays that on the
level's collision surfaces. The app has the light, the pose and the surfaces, and draws the result through the particle
pass as the disc of amendment 38; the renderer only draws the picture:

- `ss2_render::Outline` (`instances: Range<usize>` of `set_skinned`'s list, `view_projection: Mat4`) and
  `ss2_render::OutlineAtlas` (`texture`, `tiles`) are new.
- `ss2_render::Renderer::draw_outlines(side, &[Outline]) -> Result<Option<OutlineAtlas>, RenderError>` draws each outline
  in white on black, posed as its instances are now, into its own tile of `side` pixels of one texture (at most 64, fewer
  on a device with small textures), in a submission of its own. Blended and refracting parts are left out.
- `ss2_physics::query::QueryWorld::static_triangles(region, mask, visit)` gives the level's triangles in a box.

### Amendment 40: normal-mapped materials, and water lit by the level (T04-134)

- `PassProgram::NormalMapped(NormalMappedMaterial)` is new, and `ss2_render::PassLookProgram::NormalMapped` with it: the
  original's normal-mapped lighting (`docs/re/mtr.md`, "Normal-mapped"). A first config of the class replaces its draw as a
  specular one does (amendment 27); a later one is a pass (amendment 26). Its `animation`
  (T04-135) runs the modifiers of its colour, diffuse map and normal map (as the first shade texture's tiling), so a
  waterfall is no longer the shade look of amendment 22.
- `WaterMaterial::full_bright` and `ss2_render::WaterBatch::full_bright` are new. Water is lit by the level's lights around
  it (amendment 19) in place of a constant, or by a half light when full bright or without lights; without a mask texture
  the mask is mid grey.

### Amendment 41: glass that flies about (T04-087)

- `Renderer::set_moving_refraction` is new: the refraction batches of a projectile's body and of the shards of a broken
  glass, sent every frame and drawn after those of `set_refraction` (amendment 25), which they leave alone.

### Amendment 42: blend-layers materials (T04-133)

- `ShadeMaterial::layers: Option<BlendLayers>` is new, and `ss2_render::ShadeLook::layers` with it: the game's
  blend-layers class (`docs/re/mtr.md`, "Blend layers") is a shade material whose base and shade textures are combined by
  masks in place of being multiplied. `BlendLayers` says which of the first three textures are masks, which of those
  shade too, and which of the part's coordinates the base texture is read on (a pass's may be on the second or third ones;
  `ShadeMaterial::reads_second_uvs` and `reads_third_uvs` count it). A renderer that ignores it draws the base texture
  times the others.
- The later configs of a layered ground (amendment 15) are drawn now: the app sends them as a world batch of passes
  alone, the first with `replaces_base`. The part's second coordinates stay the ground's mask's.

### Amendment 43: particles with a repeating texture (T09-730)

- `ParticleBatch::tiled` is new: its texture repeats outside 0 to 1. Without it the edge is held, in the world's particles
  and, from now on, in the viewmodel pass's too (which repeated for every batch before). A beam sets it.

### Amendment 44: tangents of static meshes (T04-105)

- `MeshData::tangents: Option<Vec<[f32; 4]>>` is new: one tangent per vertex as in `SkinnedVertex::tangent` (amendment 36),
  zeros for a vertex without one. The loader gives them to the parts whose material has passes; the bump-mapped passes
  turn their maps by them as they do on a skinned mesh, and fall back to screen-space derivatives without.

### Amendment 45: opaque water surfaces, empty texture slots (T04-136)

- `WaterMaterial::opaque: bool` is new, and `ss2_render::WaterBatch::opaque` with it: the surface covers what is behind it
  and writes depth. The game's water class also draws the cloth of flags, flesh and painted windows that way.
- An empty base texture of a shade material, and an empty reflection image of a water one, is a mid-grey texel, as in the
  game, so that the material's colour shows as it is. No field changes: the loader adds the texel to the scene's textures.

### Amendment 46: textures with a border (T04-139)

- `TextureData::border: bool` is new: along an axis that does not repeat, the texture is transparent black past its edge
  instead of its edge's colour. A device without border samplers holds the edge.
- Every map of a material (shade, add, detail, height, bump) wraps as its own texture says; the shade, add, detail and
  height ones always repeated before.

### Amendment 47: the backs of one-sided surfaces (T04-141)

- The front of a mesh is its **counter-clockwise** side; a mirrored placement (a matrix with a negative determinant) turns
  it round. `MaterialData::double_sided` now says what the file says, `false` leaves the back undrawn.
- `MaterialPass::double_sided` and `WaterMaterial::one_sided` are new, and `ss2_render::ShadeLook::one_sided`,
  `PassLook::one_sided` and `WaterBatch::one_sided` with them. `RefractionMaterial::two_sided`, which was there, is obeyed.
- Not drawn as in the game: a blended surface with two sides has its backs drawn before its fronts there, and in the
  mesh's order here.

### Amendment 48: later configs with baked light (T04-142)

- `MaterialPass::lightmapped` is new, and `ss2_render::PassLook::lightmapped` with it: the placement's lightmap is one of
  the pass's shade maps. A shade pass is multiplied by it; a specular or reflection pass reads it, on the lightmap's own
  coordinates, in place of its shade map. The loader sets it when the name the lightmap is handed down under is one of the
  config's shade textures (`docs/re/mtr.md`); under any other name the pass is drawn without, as in the game.
- A bump-mapped static pass with a lightmap turns its map by screen-space derivatives, not by the mesh's tangents
  (amendment 44): the vertex inputs are all taken.

### Amendment 49: FXAA and the anti-aliasing row (T04-029b)

- `Renderer::set_fxaa(bool)` and `fxaa()` are new: with it on, the world (with the view model and the bloom, not the interface) is drawn into an
  intermediate texture at the window's size and one full-screen pass writes the smoothed picture to the frame before the interface is drawn. It
  needs no multisampling and works with it and with the render scale (the world is upscaled first, then smoothed). Off, nothing is built or drawn.
- `Renderer::msaa_counts()` lists the sample counts above 1 the device can draw the world with; 16 samples are now possible where the device has them.
- `ss2_game::settings::offer_anti_aliasing(counts)` tells the options screen's anti-aliasing row which counts to list, and `AA_FXAA_LEVEL` (5) is the
  level of its new FXAA word, saved as `msaa = "FXAA"`.
- Not done: TAA (not in the original; it needs motion vectors and a history buffer).

### Amendment 50: GPU time per pass (T04-019b)

- `Renderer::set_gpu_timing(bool) -> bool` (whether the device has timestamp queries) and `Renderer::gpu_pass_times()` are new: the GPU time of the passes of a recent
  frame, one `PassTiming` per pass name in the order they ran, read some frames late without waiting for the GPU. Off (the default) the passes carry no timestamps.
- `ss2_render_api::frame_timing::gpu_lines` is the GPU rows of `overlay_lines` on their own.
- The device is asked for `TIMESTAMP_QUERY` where it offers it.

### Amendment 51: levels of detail by distance (T04-024b)

The meshes of the install carry one to four levels with a switch distance each (`docs/re/bmf.md`), and the original
picks one by distance, not by screen coverage (`docs/LOD.md`). New:

- `ss2_render_api::model_lod`: `DistanceLods` (a model's ascending switch distances, `select(distance)` the level),
  `MeshLod` (one mesh as level `level` of such a model), `lod_distance` and `distance_factor`.
- `ss2_world::scene::Lods<P>` (`limits` and the coarser levels' parts) is `ModelData::lods` and `SkinnedModelData::lods`;
  `parts` stays the finest level, so everything that does not know levels keeps drawing it. The loader fills it for models
  with more than one PC level; a static model with a layered, water or refracting material, a skinned one with a refracting
  material or with a second mesh instance, gets none.
- `ss2_render::Renderer::set_mesh_lod`, `set_skinned_mesh_lod` (before the batches or draws that use the mesh are set),
  `set_lod_bias` and `lod_bias`. A mesh given no level is drawn everywhere, as before. The level is chosen per instance and
  frame from the eye's distance to the instance's origin; a skinned draw that is not of the chosen level is not drawn and
  not outlined. The app gives a static placement every level's batches and a puppet every level's draws, in this order: the
  finest level's parts, then each coarser level's.
- `QualitySettings::lod_bias` is read as 2 to its power times the distance: 0 is the original's own.

The view's zoom factor (`tan(horizontal fov / 2)`) is inferred from the reciprocal of the factor the crumbs' draw distance
takes (amendment 31); the cull distance and fade-out are amendment 53.

### Amendment 52: error scopes and the GPU report (T04-001b)

- `Renderer::checked(what, work)` and `Renderer::gpu_problems()` are new: `work` runs with out-of-memory and validation errors caught and logged
  (one clear line each) instead of reaching wgpu's panicking handler. The renderer's own start-up is inside such a scope.
- `ss2_render::gpu::gpu_report()` returns the lines of `ss2-app --gpu-report`: the adapters, the features each offers, the renderer's device and what it falls short of.

### Amendment 53: mesh cull distance and fade-out (T04-024c)

The original draws no mesh of a model past its cull distance and fades it out over the last metres (`docs/LOD.md`).
New:

- `ss2_render_api::model_cull`: `MeshCull` (a model's mesh cull distance, fade length, own cull distance and box),
  `PlacementCull` (the cull distance and fade length a placement carries of its own), `MeshCull::opacity` (1 whole, 0 gone,
  between while it fades), `cull_factor`, `box_distance`, `stretch_of`.
- `ss2_world::scene::ModelCull` is `ModelData::cull` and `SkinnedModelData::cull` (`None`: drawn at every distance), read
  from the mesh's and the model's files; `Instance::cull` is the placement's own (`ss2_format_wld::StaticModel::cull_distance`
  and `fade_length`). `ModelData::mesh_cull` and `SkinnedModelData::mesh_cull` give the renderer's value with the model's box.
- `ss2_render::Renderer::set_mesh_cull`, `set_skinned_mesh_cull` (before the batches or draws that use the mesh are set) and
  `set_placement_culls` (the placements with values of their own, by matrix, before `set_world`). A mesh given none is
  drawn everywhere, as before.
- The distance a placement is judged at, for its level of detail and its cull alike, is now the eye's distance to the **box**
  of its model (the original does this; amendment 51 took the origin) when the mesh has a `MeshCull`; a mesh with a level
  but no cull keeps the origin. The cull compares it, times the view's zoom and the square root of `2` to `lod_bias`, with
  the smaller of the mesh's and the placement's distance times the largest scale, times `view_distance`.
- A placement in its fade is drawn as a share of its pixels (a dither) equal to its opacity: a static instance carries the
  faded share in the unused last float of its lighting coefficients, a skinned draw in the same float of its lighting
  buffer; the renderer writes it only when it changes. The instance buffer of a world is now also a copy destination.

### Amendment 54: colour correction (T10-010b)

`ss2_render::Renderer::set_color_correction(Option<[[f32; 3]; 3]>)`: every colour of the finished picture (world, bloom
and interface) is multiplied by the matrix in linear light, in the pass of the display ramp (amendment 37) and before the
ramp. `None`, the default, needs no pass; a matrix with a number that is not finite counts as `None`. The app gives it
`ss2_ui::accessibility::correction` of the player's colour-blind mode.

### Amendment 55: waiting for the GPU (T03-046)

`ss2_render::Renderer::finish_gpu_work()`: returns when the GPU has done everything it was given so far. It is for a
loading screen; the app calls it once, after the last picture of a level that is drawn under it.

### Amendment 56: the fade distance that orders blended surfaces (T04-085)

- `ModelData` and `SkinnedModelData` gain `fade_distance` (`CModelConfiguration.6`, model space; 0 for none).
- `Renderer::set_mesh_fade_distance` and `set_skinned_mesh_fade_distance` give it to a mesh; 0 by default.
- Of the alpha and premultiplied surfaces (amendment 29), those whose placement is nearer than the fade distance times
  its largest stretch are now drawn first, nearest first; the rest follow farthest first, as before. None writes depth,
  as in the original, so two overlapping ones of the first group show the farther over the nearer.
- Only the level's own models and the puppets are given a distance; doors, movers, items, what flies and the view model
  keep 0.

### Amendment 57: vis groups (T04-145)

The original stops drawing the members of a vis box's group beyond the box's cull distance (`docs/re/wld-visibility.md`).
New:

- `ss2_render_api::model_cull`: `VisBox` (placement of the box, half size, cull distance, the box it is nested in) and
  `vis_groups_drawn` (which groups an eye sees).
- `ss2_world::scene::LevelScene::{vis_boxes, vis_members, vis_flares}`: the level's boxes, the box of each placement that
  is in a group (by entity) and of each flare (by position).
- `ss2_render::Renderer::set_vis_boxes`: the boxes, every placement by matrix with its group, and the grouped flares;
  before `set_world`. A group past its distance is not drawn (no fade); collision is unchanged.

### Amendment 58: effects and crumbs of a vis group (T04-145)

- `ss2_world::scene::LevelScene::vis_effects`: the box of each effect entity whose effect is in a group, by serial;
  `CrumbField::vis_box` (the scene's and the renderer's): the box of a field of crumbs.
- `ss2_render::Renderer::{set_vis_effects, hidden_vis_effects, vis_groups_drawn}`: what a caller that draws particles
  itself leaves out, asked before the frame.
- `ss2_particles::ParticleSystem::set_hidden`: leaves an effect out of the frames built; it is stepped as ever.

### Amendment 59: the pipeline cache kept on disk (T05-008)

- `ss2_render::gpu::set_pipeline_cache_dir(Option<PathBuf>)` and the new field `GpuConfig::pipeline_cache_dir` (with
  `GpuConfig::with_pipeline_cache_dir`): the folder where the renderer keeps a `wgpu::PipelineCache` between runs.
  `GpuConfig::from_env` takes the folder from the first; `None` (the default) keeps no cache and changes nothing. The app
  hands over `PlatformPaths::cache_dir/pipelines` once, before the window's renderer is made.
- Vulkan only (wgpu keeps no pipeline cache on DX12, Metal or GL): `Features::PIPELINE_CACHE` is asked for only when a
  folder is set and the adapter offers it. Everywhere else the renderer is as before.
- Every pipeline of such a device is made with the cache, in the one place where pipelines are made (`guarded.rs`); one
  that fails with it is made without. The cache is written when the renderer has started and when
  `Renderer::prepare_pipelines` has nothing left to build, on a thread of its own (a temporary file, then a rename;
  nothing is written when the cache holds what was loaded).
- The file has our own header (magic, format version, `pipeline_cache_key`, our version with the driver's, length,
  checksum) and is checked before a byte reaches wgpu, with a size limit of 64 MiB. A missing, damaged, foreign, old or
  oversized file is ignored and written anew; it never stops the game or changes the picture.
- A driver may crash over a file that passes every check. The file therefore has another name while pipelines are made with
  it, and one that still has that name at the next start is thrown away.
- `wgpu::Device::create_pipeline_cache` is `unsafe`: it requires that the data "must have previously been returned from
  a call to `PipelineCache::get_data`". The call is the only `unsafe` in the renderer and sits in one small module
  (`pipeline_cache_open`) that takes only bytes our check passed. The owner approved it on 2026-12-24, and on 2026-12-28
  asked for the task to be finished without the second maintainer whom `docs/CODING_STANDARDS.md` ("Unsafe") names.

### Amendment 60: items, props and doors in a vis group (T04-145)

- `ss2_format_wld::World::vis_things` and `ss2_world::scene::LevelScene::vis_things`: the box of each entity that is no
  static model and whose model is in a group (items, props, doors, portals, characters), by the entity's serial in the
  file.
- `ss2_render::Renderer::add_vis_placements`: more placements by matrix with their box, for what the app makes after
  the level was sent (items, props and doors); judged like those of `set_vis_boxes`, and a placement given two boxes is
  in none. Call it before the batches that hold them are set. Give only a placement that stays where it is: one that is
  not given is drawn wherever the eye is.

### Amendment 61: turned layers of a painted ground (T04-148)

- `ss2_render_api::scene_data::LayeredMaterial::turns` and `ss2_render::LayeredBatch::turns`: how far the second and the
  third layer are turned, in degrees. Their coordinates turn about (0.5, 0.5) before the tiling, as in the original; the
  other layers cannot be turned there either.

### Amendment 62: every map of a pass on its own coordinates, and its modifiers (T04-154)

- `ss2_render_api::scene_data::TiledTexture::second_uv`: the map is laid on the mesh part's second coordinates, as
  `ShadeMaterial::second_uv` says for a shade texture. It is asked of a specular pass's detail and shade map, a
  reflection's bump and shade map and a normal map; a pass's first map stays on the part's own coordinates. The frame a
  bump or normal map turns in then runs along the second coordinates, by the screen's derivatives (no tangents).
- `PassProgram::{reads_second_uvs, reads_third_uvs}` and `ss2_render::PassLookProgram::reads_second_uvs`: whether a
  part's mesh has to be made with them (`create_shade_mesh`, `create_skinned_mesh_with_second_uvs`). A draw whose mesh
  has no second coordinates is refused, and so is a lightmapped such pass on a static mesh with third coordinates: the
  lightmap's are in their place.
- `SpecularMaterial::animation`, `ReflectionMaterial::animation`: what the modifiers change over time, as
  `NormalMappedMaterial::animation`; the detail (bump) map counts as the first shade texture, the shade map as the
  second.
- No new pipeline: a static pass that reads the second coordinates gets them in the slot of the tangents.
- `Renderer::set_layered_transform(batch, instance, transform)`, as `set_water_transform`: a layered ground a mover
  carries is a batch of one instance that follows it.
- A model may hold a part that lies on another: the same triangles on other coordinates, in a material with
  `base_color` `[1, 1, 1, 0]`, `AlphaMode::Blend`, no texture and no look of its own, whose first pass has
  `replaces_base`. It is drawn by its passes alone, after the part it lies on, which comes before it in the model. No new
  field: a consumer that draws no passes draws nothing of it.

### Amendment 63: what stays is not sent again, and the frames of an offscreen renderer (T03-104)

- `ss2_render::Renderer::set_world_after(known, rest)`: `set_world` with the first `known` batches that are drawn now and
  `rest` after them, for what is given in every frame (what characters hold and wear, items) behind the level's own
  batches. `Renderer::world_serial` is another number after every `set_world` and every new world, so its caller can tell
  whether the list in front is still the one it means.
- `Renderer::set_skinned_after(known, draws)`: the same of `set_skinned`. The first `known` draws stay where they were
  moved to and as they were posed last; `draws[i]` becomes instance `known + i`. An error when fewer are drawn.
- `SkinnedDraw::palette` is an `Arc<[Mat4]>`: the parts of a model share one pose, as `set_bone_palette_shared` has it.
- `Renderer::draw_outlines` (amendment 39) no longer submits by itself: the next picture's commands begin with the
  outlines, which are posed as that picture shows their draws. Asked for again before a picture, the earlier ones are
  submitted first.
- No change of the contract: the uniforms, instances and palettes of all draws are in one buffer that is written in runs,
  and a bind or draw that repeats the one before it is left out or joined to it.
- `ss2_render::Renderer::set_offscreen_frames`: the calls that draw a window's frame (`render_world_with_frame` and the
  others) draw into an offscreen renderer's texture as they do into a window's picture, and submit it, instead of being
  refused. Off at first. For a tool that measures what a frame costs the processor without a window. Nothing waits for
  the GPU, so such a tool calls `finish_gpu_work` between its frames.

### Amendment 64: what a frame makes on the graphics card (T03-109)

- `ss2_render::made`: `take()` gives what the calling thread has made on the graphics card since it last asked (`Made`:
  textures, meshes, buffers of 1 MiB or more, pipelines and shaders, and the bytes of all buffers and of the textures that
  came with their picture), and `Made::and`, `Made::count` and its text add up and tell it. For the frame statistics and the
  tool of `docs/PROFILING.md`: a level makes what it needs behind its loading screen, and a frame of play that makes
  something is one that somebody can see.
- No change of the contract. A picture is still sent to the graphics card once, however often `create_texture` is asked
  for it; what it is known by is worked out faster.

### Amendment 66: a card with little memory (T04-157)

- `RenderError::OutOfMemory(String)` (and the prefix `ss2_render::NO_ROOM`): a mesh, a model's placements or a lightmap
  buffer the card refused (an allocation that failed, or one over the room set below). Nothing of it is left behind. The
  owner answers it by going back to its list of levels with a plain sentence; it is not a reason to close the program
  (`stop_for_graphics` stays for a lost device). A texture does not give this error: it is sent with fewer of its top
  levels, then as the grey placeholder, and the count is in `TextureMemory` (`left_out_levels`, `shrunk`).
- `Renderer::set_texture_room(Option<u64>)`, `Renderer::fit_textures_to_card()`, `Renderer::size()`: the bytes the level's
  textures may take on the card. The owner calls `fit_textures_to_card()` before it sends a level; it reads
  `DeviceReport::video_memory` (new, `Option<u64>`: the dedicated memory, from the registry on Windows and the driver's
  files on Linux, `None` for a chip that shares the main memory or when the system does not say) and leaves the room as it
  is when the memory is not known.
- `Renderer::take_memory_notes()`: sentences for the player, each once, for what the renderer gave up when a render target
  did not fit after a resize (fewer samples, then a smaller scale, then the interface alone). The owner shows them as it
  shows other messages. A render target that cannot be made never stops a frame.
- **The texture detail option now sends fewer levels.** `QualitySettings::texture_detail` used to be a clamp in the
  sampler: the card held every level and Half or Quarter saved nothing. The top levels are not sent (`ss2-render`
  `trim.rs`), and a block-compressed texture whose sides would stop being multiples of four is cut as far as it can be and
  read from the level asked for. The picture is what the clamp gave for the world's textures (to the byte at Low, High
  and Ultra; at Medium, with the anisotropic filter on, a few steps of 255 on some pixels). Textures the clamp never touched
  are not cut: `Renderer::create_texture_whole` (new; for the lens flares, glows, particles and beams, which are read through
  samplers of their own) and every cube map, whatever call makes it. `SS2_KEEP_TOP_LEVELS=1` brings the old behaviour back for
  a comparison (and keeps the weapon's own depth target, below).
- `DeviceReport::video_memory` is `None` for every adapter the library does not call a discrete GPU, whatever the system
  writes for it, and no program is started for it; `SS2_VIDEO_MEMORY_MIB` still pretends for all.
- The render targets of the world (depth, the weapon's depth, multisampled colour, bloom, refraction crops, the
  render-scale target) are given back by `clear_world`, so the menu after a level holds what the menu held before it. The
  weapon pass draws into the world's depth (clearing it first) when the level has no lens flares, which read that depth
  after the weapon: 32 MiB less at 1920 x 1080 with four samples.
- `ss2_render::{VIDEO_MEMORY_ENV, highest_tier_for, targets_estimate, texture_room}`: the rules above, public so the owner
  and the tool can print them (`SS2_VIDEO_MEMORY_MIB=<n>` pretends a card of `n` MiB). `ss2_render::pretend_small_card(bytes)`
  (`SmallCard`, dropped to end it) is a test aid: every object over `bytes` is refused for as long as the guard lives, in the
  thread that made it, so an owner's test can drive the frame loop through a refusal without filling anything.
- `SS2_GPU_REFUSE_OVER_MIB=<n>` (diagnostic): the renderer refuses every object over `n` MiB as if the card had no room, so a
  person can see on a big card what a small one would do.

### Amendment 67: a placement's material list reaches every level of detail (T04-158)

A house or a tower that a placement tints (amendment 24) changed colour, in one frame, where its model changes to its
next level of detail: the list covered the finest level's parts alone, and a coarser part that names a material no
finest part has (the files give the levels materials of their own, often equal but for a byte of a colour) was drawn
with the model's own. In `1_4_approachingcity` the pylon of `reflector_01` went from light grey to dark at 30 m; 98 of
the 134 placements with a list and levels of detail in `3_1_chifang_suburbs` were open to it.

- `LevelScene::material_sets`: the list of a static model's placement has one entry for every part of every level of
  detail of the model, the finest level's parts first and then each coarser level's, each in the order of the parts
  (`ModelData::materials_in_all_levels`, `ModelData::parts_in_all_levels`, `ModelData::list_index(level, part)`).
  `LevelScene::validate` asks for that length. A list of an animated model's placement is as before: the finest level's
  parts (the app draws no coarser level of a placed animated model).
- `LevelScene::part_material` is unchanged, and so is every consumer that draws the finest level (`list_index(0, p)` is
  `p`). A consumer that draws a coarser level looks its part up by `list_index`, not by the material it has in common
  with a finest part.
- No renderer change.

### Amendment 68: pictures that are read again, not kept (T03-110)

The renderer kept the pixels of every image it was given, to fill a new device after a loss: 91 MiB of interface pictures
at any tier. A picture that the install can give again need not be kept.

- `Renderer::set_image_reloader(Option<ImageReloader>)`: how a picture is read again by name (`ImageReloader =
  Arc<dyn Fn(&str) -> Option<ImageRgba8> + Send + Sync>`). A rebuilt device has the same one.
- `Renderer::create_image_named(&ImageRgba8, name)`: as `create_image`, but only the name is kept; the pixels are asked
  for when a device is filled again (and by `read_image`). Without a reloader it is `create_image`. A name that gives
  nothing, or a picture of another size, is a transparent picture of the made size. `update_image` refuses a named
  picture (a movie's frames are made the old way).
- `Renderer::image_pixel_bytes()`: what the renderer keeps of the pictures' pixels.
- The app's menus, fonts, HUD pictures and loading pictures are made by name (`tex:<path>`, `font:<path>`); the reloader
  reads them from the mounted install. `SS2_KEEP_IMAGE_PIXELS=1` keeps the pixels as before.

### Amendment 69: a looping animation goes from its last key to its first (T09-881)

Every walk and run of the game's characters, and every looping animation of a placement, held its last key for one frame
of the file and then jumped to its first: the data has a frame more than keys (4,467 of the 4,725 clips of the character
files are one frame, 1/30 s, longer than their last key), the next frame after the last key being the first one again, so
that a body that ran at the pace of its legs stood for a thirtieth of a second at the end of every stride and then
stepped, in one frame, as far as it moves in any one (up to 66 degrees on one bone, `cerberus` walking). The original
wraps from the last key to the first as it does between any two keys, with the frame after the last as the distance.

- `SkeletalAnimation::local_pose` (the looping pose): at a time after its last key, or before its first, a track goes
  from its last key to its first over the rest of the loop (translations linearly, rotations along the shorter arc),
  where it held the nearest key. A track of one key is as before.
- `SkeletalAnimation::local_pose_once` is unchanged: a pass that plays once holds the pose it ends on.
- Every caller that loops (`SkinnedModelData::palette`, placements, the characters' clips, the weapons' idle loops) gets
  it from `local_pose`; none needs a change. No renderer change.

### Amendment 70: the shapes of a skinned mesh (T04-166)

A mesh of the game can carry shapes some of its vertices go towards: closed eyes, a mouth, a hand closed around a weapon
(`docs/re/mdl.md`, "Morph shapes in models"). An animation says how far, with a number that is blended between clips by
the rules of a bone's translation. The game showed none of them.

- `SkeletonData::with_channels(names)`: a skeleton can have **channels** after its bones, numbers that are animated with
  them and move none. A pose has a transform for every bone and then one for every channel, whose translation along x is
  the number (0 at rest); a palette has its matrix at the same place (`channel_value`), and `inverse_binds` one that does
  nothing. `bones()`, the names and the indices of the bones are as before; `pose_len()` is the length of a pose, and
  `channel_of_name` the place of a channel in it. Bones and channels together are at most `MAX_BONES`. So everything
  that samples, blends, keeps or hands on a pose carries the numbers without knowing of them; a skeleton without channels
  is what it was.
- `SkinnedMeshData::shapes: Vec<MeshShape>`: which entry of a palette says how far, the vertices, and what is added to the
  position and the normal of each for the whole way. `validate` refuses a shape of a vertex or an entry that is not
  there. `SkinnedMeshData::shaped(palette)` gives the vertices with the shapes added, for who skins on the processor.
- The renderer blends them on the processor: when a draw that is seen is given a palette whose weights show a shape
  (0.001 or more of it), it gets the vertices of its mesh once in its own piece of the pooled buffer, and the vertices its
  shapes move are written there when a weight changes. No pipeline, no shader, no vertex layout, no binding and no limit
  of the device is concerned: shapes in the shader need a storage buffer or three more vertex attributes per shape and a
  second set of pipelines, for a few dozen to a thousand vertices of one or two characters on the screen.
- A mesh without shapes is drawn exactly as before (the same vertex layout, buffers and pipelines, and nothing is
  computed for it); so is a mesh with shapes while no weight shows one, from the mesh's own buffer, after a look at its
  weights when it is given a new pose.
- The shapes show in the main pass, the later configs of a material, the refraction pass and the shadows' outlines: they
  all draw from the same vertices. The box a draw is culled and lit by is that of the mesh as it was made.
- `ss2_world::load` gives a model a channel for each relative shape that some animation of it moves (`bind_animation`
  puts the scalar track there), and its parts the shapes. A broken shape in a file is left out with a line among the
  skipped ones; the mesh stays (`Surface::broken_morphs`).
- The renderer keeps the vertices of a mesh with shapes in memory, the only world data it does.

### Amendment 71: what a broken thing does while it stands there (T09-906)

The original has the shape a tree or a cage turns into play two clips from the moment it takes its place: one once and,
under it, one for ever. The scene knew the later shapes of a breakable placement (amendment 21) as still models only.

- `Breakable::moving: Vec<Option<PhaseClips>>`, in the order of `phases`; `None`, or no entry, for a phase that stands still.
  `PhaseClips` has the animated build of the shape (`model`, a place in `LevelScene::skinned_models`) and the
  animations of it to play once (`shake`) and for ever (`sway`). `validate` refuses a phase, a model or an animation that is
  not there.
- `LevelScene::skinned_models` may now hold models that no placement uses. They have the materials and textures of the still
  build and no collision (that of the still one counts). Who draws the placements does not upload them.
- `LevelScene::add_moving_models` is `add_models` that keeps the animated build of the models it is asked to. The loader made
  these all along and dropped them, so it reads and decodes nothing more. Every model has one, however many placements turn
  into it. A model that holds other models is left out (no shipped one that breaks does).
- The still build stays: it is what is drawn of a phase that does not move at the moment.

### Amendment 72: textures that are repacked (T04-176)

- `ss2_render::TextureMemory::repacked`: how many textures were sent as ASTC because the device has none of the game's
  compressed formats. They are not among the `decoded`. Nothing else changes for the app: `create_texture` takes the same
  `TextureData`, and `Renderer::native_block_compression` says whether the game's own formats are read, as before.

### Amendment 73: the haze's far clip (T04-145)

In the original the haze's `.10`, averaged like its colour, pulls the main view's far clip plane in (`environment.md`, T01-415):
nothing past it is drawn. The scene carried `.10` nowhere and the projection has an infinite far plane.

- `HazeVolume::clip: f32`: the haze's `.10` (below 0 counts as 0, which means none); `validate` refuses a clip that is not
  finite or is below 0. `LevelScene::fog_at` averages it with the weights of near and far and divides it by the sum of the
  fades when that is below 1, as for far.
- `ss2_render_api::Fog::clip: Option<f32>`: that average when it is above 0, else `None`; `validate` refuses one that is
  not finite or not above 0. `None` leaves every frame exactly as it was.
- `Camera::view_projection_clipped(aspect, far)` is `view_projection` with a perspective projection's far plane at `far`
  (still reverse-Z); an orthographic camera, or a `far` that is not finite or not beyond the near plane, gives
  `view_projection`. `Frustum::from_camera_clipped(camera, aspect, far)` is the matching frustum with six planes.
- `Renderer` takes the clip from the fog it was given (`set_fog`) and uses the clipped projection and frustum for the
  world pass, its particles and its debug lines, so the static and animated instances, the crumbs, the water and the
  refraction are cut by the plane and skipped by the cull. The sky is not cut (in the original it is a view of its own, with
  the clip distances of the frame before the haze pulled the plane in, `environment.md`), and the weapon pass has its own
  camera. No wire or save format changes.

### Amendment 74: the sky's own scene (T04-186)

A level keeps the scene of its sky somewhere out of the way: the sky entity, its suns and, in 15 campaign levels, moving
clouds. The original draws what stands there as a second view behind the world (`environment.md`, "The background view").
Of it only the suns were drawn, as background flares.

- `ss2_world::scene::SkyViewer { position, reach }` and `LevelScene::sky_viewer: Option<SkyViewer>`: where that view is
  seen from (the sky entity raised by its viewer height) and how far it sees; `SkyViewer::sees(place)`. The background
  flares are found with it, as before.
- `Renderer::set_sky_particles(frame, viewer)`: a second list of particles, drawn right after the sky through the frame's
  camera moved to `viewer`. They lie on the far plane, so everything opaque hides them however near the viewer they are;
  no fog reaches them, and nothing of them shows while the sky is drawn as the flat fog colour. Same pipelines, textures
  and rules as `set_particles`; a frame without them is exactly what it was.
- `ss2_particles`: `ParticleSystem::set_in_sky(handle, viewer)` and `build_sky_frame`; `Emitter::shafts`.

Not covered: static models that stand in that scene (a handful of levels) and its scripts' changes of place. No wire or
save format changes.

### Amendment 75: models in the sky's own scene (T04-187)

Some levels place models in the scene amendment 74 speaks of: a far skyline, a whirl of clouds, a dome of haze, light
cones. They were drawn where they stand, where nobody sees them.

- `Renderer::set_sky_placements(viewer, placements)`: the static instances placed by exactly these matrices are drawn
  right after the sky, through the frame's camera moved to `viewer`, without fog and at every distance, and no longer in
  the world. Call it before `set_world`. Layered grounds, water and refracting surfaces are not covered.
- The sky's scene has a depth of its own: the whole of it, the particles of amendment 74 included, lies in the slice of
  the depth buffer behind 1e-6 (reverse-Z), which nothing of the world reaches. Its solid models hide what is behind them
  there, as in the original, whose background view has the far end of the depth range to itself. Background suns are
  tested at the front of that slice, so the world hides them and the sky's models do not.

No wire or save format changes.

## Open questions

- How single-player and co-op choose their start (T01-210). Until then `start()` uses the first spawn point.
