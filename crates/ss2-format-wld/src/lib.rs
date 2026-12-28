//! ss2-format-wld â€” a minimal `.wld` world reader (roadmap T02-035, a slice of T02-020; specs
//! `docs/re/wld-root.md`, `wld-geometry.md`, `wld-entities.md`, `wld-entity-schema.md`).
//!
//! A world is a CTSEMETA object graph with one `CWorld` root. Its entity list (`CWorld.1`) holds
//! every entity; the level architecture is not a brush or terrain format but **placed models**:
//! `CStaticModelEntity` objects, each owning a model renderable whose instance names an `.mdl`
//! file and a per-axis scale. [`World::from_bytes`] reads just enough to put a level on screen and
//! walk in it:
//!
//! - the gravity vector (`CWorld.10`; `(0, -30, 0)` in every retail world),
//! - every static model: the model, its **world** placement (taken as stored from its renderable,
//!   `CAspect.7`, so child entities need no recomputation), the instance scale (which may be
//!   negative on an axis: a mirrored model) and whether it has a collision hull,
//! - the spawn markers (`CSpawnMarkerEntity`) and the chapter info entities
//!   (`CChapterInfoEntity`) with their placements and editor names, and the chapter chain: the
//!   first chapter the world info entity names (`CWorldInfoEntity.2`) and each chapter's next
//!   chapter (`CChapterInfoEntity.2`; `mechanism-classes-world-info.md`, the single-player start
//!   of `chapter-restore-players.md` section 2.8),
//! - the sky (`CCubeBackgroundEntity`, T02-039; spec `docs/re/environment.md`, section "Sky"):
//!   its face textures by face member, colour, size and viewer height ([`Sky`]),
//! - each static model's **baked lightmap** (T02-040; spec `docs/re/wld-lighting.md`, section
//!   "Baked lightmaps"): the `CTextureOvenShaderModifier` in its model instance's modifier list
//!   and the `CStaticTexture` stored in the world that it names, decoded with `ss2-format-tex`
//!   ([`Lightmap`]); and, over every model instance of the world, how many are lit
//!   ([`LightmapCounts`]),
//! - the **models embedded in the world** (T07-043; spec `docs/re/wld-geometry.md`, "Embedded
//!   models"): each `CModelConfiguration` object a static model names instead of an external
//!   `.mdl`, read once with `ss2-format-mdl`'s [`Model::from_object`] ([`EmbeddedModel`]),
//! - the **haze volumes** (`CHazeEntity`, T07-042; spec `docs/re/environment.md`, section
//!   "Haze"): colour, box size and the `.5`/`.6`/`.7`/`.10` numbers from the property record,
//!   the world placement of the haze renderable and the optional parent entity ([`Haze`]),
//! - the **bloom volumes** (`CBloomEntity`, T07-049; spec `docs/re/environment.md`, section
//!   "Bloom"): colour, box size, edge fade and the bloom chain's numbers from the property
//!   record, read by position where the record declares a member named `21` twice, and the world
//!   placement of the bloom renderable ([`Bloom`]).
//! - the **authored navigation mesh** (`CNavMesh`, T07-050; spec `docs/re/wld-navigation.md`,
//!   `wld-navigation-leftovers.md`): every node's rectangle, height plane and own outgoing
//!   links, each with its direction, height and shared-edge centre point ([`NavMesh`]).
//! - the **ground crumbs** (`SCrumbsEntity`, T04-064; `docs/re/projectile-classes.md` section 7.2):
//!   each field's grid spacing, draw distance and fade, its bags of kinds (model, size range,
//!   colour gradient), the baked layout of heights, shades and bags, and the placement of the
//!   model it lies on and the light it is lit by ([`Crumbs`]).
//! - the **light sources** (`CPointLightSource`, `CDirectionalLightSource`, T04-073; spec
//!   `docs/re/wld-lighting.md`, `lighting.md`): colours, dark flag, dynamic intensity, world
//!   placement, a point light's hot spot, fall-off and cone, a directional light's box and its
//!   baked shadow buffer ([`Light`]).
//!
//! Everything else (the grids, the physics bodies, scripts, the other entity classes) is left
//! out; [`World::entity_count`] says how many entities the file has in all.
//!
//! Coordinates are the file's: right-handed, y up. A rotation is stored as a quaternion
//! `(x, y, z, w)`; the matrix of a placement is the rotation matrix with the translation as a
//! column, and a model's matrix is `translation Ã— rotation Ã— scale` ([`StaticModel::transform`]).
//!
//! ```
//! # #[allow(dead_code)]
//! # mod fixture { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../ss2-fuzzkit/src/builders/wld.rs")); }
//! # fn main() -> ss2_core::Result<()> {
//! // `bytes` is the content of a `.wld` file, from the VFS or `std::fs::read`.
//! # let bytes = fixture::world_file(fixture::NORMAL);
//! let world = ss2_format_wld::World::from_bytes(&bytes)?;
//! # assert!(!world.static_models.is_empty());
//! println!("{} entities, gravity {:?}", world.entity_count, world.gravity);
//! for model in &world.static_models {
//!     println!("{}: {:?}", model.serial, model.model);
//! }
//! # Ok(())
//! # }
//! ```

use std::collections::HashMap;

use ss2_assets::{AssetLoader, LoadContext};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_core::{Error, Result};
pub use ss2_format_fx::lfx::{FlareConfiguration, FlarePart};
use ss2_format_mdl::Model;
pub use ss2_format_mtr::Modifier;
use ss2_format_tex::Texture;
use ss2_meta::{
    Container, Decoded, FromValue, MetaDeserialize, Object, ObjectRef, Struct, TypeSystem, Value,
};

const WHAT: &str = ".wld world";

fn bad(detail: impl Into<String>) -> Error {
    Error::invalid(WHAT, detail)
}

/// Where the model of a static model comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelRef {
    /// An external `.mdl` file: the path as the world's file table stores it (for example
    /// `Content/SeriousSam2/Levels/Multiplayer/DM_DockingBay/DockingBay.mdl`).
    External(String),
    /// A `CModelConfiguration` object stored in the world itself (the object id). 109 of the
    /// 25,383 retail static models do this; the model is in [`World::embedded_models`]
    /// ([`World::embedded_model`]).
    Embedded(u32),
}

impl ModelRef {
    /// The path of an external model, `None` for an embedded one.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::External(p) => Some(p),
            Self::Embedded(_) => None,
        }
    }
}

/// The shape of a [`PrimitiveHull`] (`PrimitiveType`, `wld-geometry.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HullShape {
    /// The first size is the diameter.
    Sphere,
    /// The sizes are the full width, height and depth.
    Box,
    /// The diameter and the full length, caps included, along the hull's own y axis.
    Capsule,
    /// The diameter and the full height along the hull's own y axis.
    Cylinder,
}

/// One `CPrimitiveHull` of a static model, in world space. The sizes are those of the placed object: the
/// placement's scale is already in them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrimitiveHull {
    /// What it is.
    pub shape: HullShape,
    /// The three stored sizes, in metres ([`HullShape`] says what each is).
    pub size: Vec3,
    /// Its turn.
    pub rotation: Quat,
    /// Its middle.
    pub translation: Vec3,
}

/// One `CStaticModelEntity`: a model placed in the world.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticModel {
    /// The entity's serial (`CEntity.1`), unique in the world.
    pub serial: u32,
    /// The editor name from the property record (`CEntityProperties.4`), empty without a record.
    pub name: String,
    /// The model (`CModelInstance.3` of the renderable's instance).
    pub model: ModelRef,
    /// World rotation of the model renderable (`CAspect.7`).
    pub rotation: Quat,
    /// World translation of the model renderable (`CAspect.7`).
    pub translation: Vec3,
    /// Per-axis scale of the instance (`CModelInstance.1`); a negative axis mirrors the model,
    /// which flips its triangle winding.
    pub scale: Vec3,
    /// Whether the entity has a mechanism and so at least one collision hull (`.10` not null).
    /// The hull is the model's own collision mesh for static level geometry.
    pub has_hull: bool,
    /// The primitive hulls of the entity's mechanism, in world space, when it has no model hull: what the original
    /// collides in place of the model's collision mesh (T09-139). Empty for a model hull, and when one of the hulls
    /// cannot be read.
    pub hulls: Vec<PrimitiveHull>,
    /// The baked lightmap of this placement, `None` when its model instance has no oven
    /// modifier, or when the chain to it is broken (no modifier list, a reference to an object
    /// that is not in the file, a modifier of the wrong shape).
    pub lightmap: Option<Lightmap>,
    /// Every modifier of its model instance's list (`CModelInstance.4` â†’ `CShaderModifierList.1`), in list order:
    /// the values this placement hands down to its model's materials (`mtr.md`, "Modifiers"; `wld-geometry.md`).
    /// An oven modifier is listed by its class with the name it pushes the lightmap under (its `.1`) as the target
    /// and nothing else ([`StaticModel::lightmap`] has the rest). Empty without a list or when it cannot be read.
    pub modifiers: Vec<Modifier>,
    /// The animation the entity is configured to loop (`CStaticModelEntity.20`), empty without one. The original
    /// starts it over whatever the queue holds.
    pub configured_animation: String,
    /// What the instance's animation queue holds as the level is stored.
    pub animation: QueuedAnimation,
    /// Whether its property record's shadow setting (`CStaticModelProperties.9`, `EntityShadowType`) is 1: the engine
    /// gives the model a dynamic shadow then (0 is the shadow baked into the lightmaps, 2 none). `false` without a
    /// record.
    pub casts_shadow: bool,
    /// The placement's own cull distance in metres (`CStaticModelProperties.5`), `None` when the record has none
    /// (the stored value is negative): the model draws nothing past it, and it can only shorten the model's own
    /// distance (T04-024c).
    pub cull_distance: Option<f32>,
    /// The placement's own fade length in metres (`CStaticModelProperties.6`), `None` when the record has none: over
    /// this many metres before the cull distance the model fades out instead of the mesh's own ten (T04-024c).
    pub fade_length: Option<f32>,
    /// The vis box whose group the model's renderable is in (`CRenderable.2`), an index into [`World::vis_boxes`];
    /// `None` for a renderable in no group (`wld-visibility.md`).
    pub vis_box: Option<usize>,
}

/// One vis box (`CVisBoxRenderable`): a hand-placed box that names a group of renderables, which the original stops
/// drawing beyond the box's cull distance (`wld-visibility.md`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisBox {
    /// World rotation of the box (`CAspect.7`).
    pub rotation: Quat,
    /// World translation of the box's centre (`CAspect.7`).
    pub translation: Vec3,
    /// The box's edge lengths (`CVisBoxRenderable.1`).
    pub size: Vec3,
    /// The distance in metres from the eye to the box beyond which its group is not drawn (`.2`), `None` without a
    /// limit (the files store a very large number).
    pub cull_distance: Option<f32>,
    /// The box this box is itself a member of, an index into [`World::vis_boxes`]. Following it never comes back:
    /// a file with such a cycle is not read.
    pub parent: Option<usize>,
}

/// What a placement's animation queue holds as the level is stored (`CModelInstance.2` → `CAnimQueue.1` →
/// `CAnimQueueImp.6`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum QueuedAnimation {
    /// No queue is stored, or it cannot be read.
    #[default]
    Unknown,
    /// The queue is empty: nothing plays.
    Nothing,
    /// The newest animation of the newest list of the queue.
    Clip {
        /// The animation's name, empty when its identifier is not in the table.
        name: String,
        /// Whether it repeats (the lowest bit of its flags).
        looping: bool,
    },
}

/// An identifier as stored (`IDENT`): its index in the file's identifier table and its text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ident {
    /// The index in the identifier table (0 is the empty identifier).
    pub id: u32,
    /// The text, empty when the index is not in the table.
    pub name: String,
}

/// A placement's baked lightmap: the first `CTextureOvenShaderModifier` of its model instance's
/// modifier list (`CModelInstance.4` â†’ `CShaderModifierList.1`) and the texture it names
/// (`wld-lighting.md`, "Baked lightmaps").
///
/// The stream of a mesh the lightmap is sampled through is the one whose UV map name is [`Lightmap::uv_map`]'s
/// (`wld-lighting.md`, reader invariant 3). The mesh's stream ids are indices of the mesh file's own identifier
/// table, so the two are matched by name, by the code that has the mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct Lightmap {
    /// The object id of the oven modifier.
    pub modifier: u32,
    /// The shader parameter overridden with the texture (`.1`; "3 texture" in the test vector).
    pub texture_param: Ident,
    /// The shader parameter overridden with the UV map (`.2`; "3 uvmap").
    pub uv_param: Ident,
    /// The UV map (`.3` to `CShaderArgValUVMap.1`): an identifier of the world's table, whose name (`Shadow` in
    /// most retail placements) is the name of the mesh's lightmap stream.
    pub uv_map: Ident,
    /// The object id of the lightmap texture (`.4` â†’ `CShaderArgValTexture.1`) when it is a
    /// `CStaticTexture` object of the file, `None` otherwise.
    pub texture_object: Option<u32>,
    /// The decoded lightmap ([`Texture::from_object`]), or why it cannot be read (the texture
    /// is null, not in the file, not a `CStaticTexture`, or breaks a rule of `tex.md`).
    pub texture: std::result::Result<Texture, String>,
    /// How many more oven modifiers the list has after this one. The spec counts instances
    /// with two or more but does not say how the engine combines them; only the first is read.
    pub other_oven_modifiers: usize,
}

/// Lightmap counts over **every** `CModelInstance` of the main section, whichever entity uses
/// it (static models, but also doors and props): the numbers `wld-lighting.md` gives per world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightmapCounts {
    /// Model instances with at least one oven modifier in their list.
    pub lit_instances: usize,
    /// Oven modifiers in the lists of all model instances.
    pub oven_modifiers: usize,
    /// Model instances with more than one oven modifier.
    pub several: usize,
}

impl StaticModel {
    /// The model-to-world matrix: scale first, then rotate, then translate.
    pub fn transform(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

/// A placed marker entity (a spawn marker or a chapter info entity).
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    /// The entity's serial (`CEntity.1`).
    pub serial: u32,
    /// The editor name from the property record, empty without a record.
    pub name: String,
    /// World rotation.
    pub rotation: Quat,
    /// World position.
    pub translation: Vec3,
    /// For a chapter info entity, the next chapter of the chain (`CChapterInfoEntity.2`) as an
    /// index into [`World::chapters`]; `None` at the end of the chain, when the handle names no
    /// chapter of the entity list, and always for a spawn marker.
    pub next: Option<usize>,
}

/// A model stored in the world itself (`wld-geometry.md`, "Embedded models": a complete
/// `CModelConfiguration` of the format in `mdl.md`), which a static model names in place of an
/// external `.mdl`.
#[derive(Clone, Debug, PartialEq)]
pub struct EmbeddedModel {
    /// The object id of the `CModelConfiguration` ([`ModelRef::Embedded`]).
    pub object: u32,
    /// The model ([`Model::from_object`]; its external references resolve through the world's
    /// file table), or why it cannot be read.
    pub model: std::result::Result<Model, String>,
}

/// One haze volume (`CHazeEntity`, `docs/re/environment.md`, section "Haze"): a box with a
/// colour and four numbers.
///
/// The numbers are read from the property record (`CHazeProperties`), as the spec's reader
/// invariant 1 asks; a haze without a record takes them from its renderable
/// (`CHazeEffectRenderable`) instead, which holds the same values (65 of 65 retail hazes).
#[derive(Clone, Debug, PartialEq)]
pub struct Haze {
    /// The entity's serial (`CEntity.1`).
    pub serial: u32,
    /// The editor name from the property record, empty without a record.
    pub name: String,
    /// The colour as the stored 32-bit value, `0xAARRGGBB` (`.1`, else the renderable's `.3`);
    /// the engine reads the alpha byte too, its use is open.
    pub color: u32,
    /// The box's size along x, y and z (`.2`, `.3`, `.4`, else the size of the renderable's
    /// box).
    pub size: Vec3,
    /// The edge fade distance (`.5`, else the renderable's `.2`), as stored (the engine clamps
    /// it to at least 0.001).
    pub fade: f32,
    /// `.6` (else the renderable's `.4`): the near value of the near/far pair, may be negative.
    pub near: f32,
    /// `.7` (else the renderable's `.5`): the far value, as stored (the engine raises it to
    /// `max(.6, 0.01, .7)`).
    pub far: f32,
    /// `.10` (else the renderable's `.7`): passed to the renderer unchanged, role not
    /// established.
    pub value_10: f32,
    /// The renderable's own box (`CHazeEffectRenderable.1`, `Box3f`) in its local frame: minimum
    /// and maximum corner.
    pub local_box: (Vec3, Vec3),
    /// World rotation of the haze renderable (`CAspect.7`).
    pub rotation: Quat,
    /// World translation of the haze renderable (`CAspect.7`).
    pub translation: Vec3,
    /// The parent entity (`CHazeEntity.en_henParent`, 5 of 65 retail hazes) as its serial;
    /// `None` without a parent or when the handle names no entity of the file. The renderable's
    /// world placement is stored as such, the parent's included.
    pub parent: Option<u32>,
}

/// One bloom volume (`CBloomEntity`, `docs/re/environment.md`, section "Bloom", T01-417,
/// T01-423, T01-424): a box like a haze's, with a colour and the numbers of the bloom chain.
///
/// The numbers are read from the property record (`CBloomProperties`), as the spec's reader
/// invariant 1 asks; a bloom without a record takes them from its renderable
/// (`CBloomRenderable`) instead. The record declares a member named `21` **twice**: the first is
/// the HDR threshold (renderable `.19`), the second the colour-ramp selector (renderable `.18`);
/// they are told apart by their position in the record's member list, never by name. Every value
/// is as stored: the engine's own clamps (applied when it copies the record into the renderable)
/// are the loader's job.
#[derive(Clone, Debug, PartialEq)]
pub struct Bloom {
    /// The entity's serial (`CEntity.1`).
    pub serial: u32,
    /// The editor name from the property record, empty without a record.
    pub name: String,
    /// The colour as the stored 32-bit value, `0xAARRGGBB` (`.1`, else the renderable's `.3`).
    pub color: u32,
    /// The box's size along x, y and z (`.2`, `.3`, `.4`, else the size of the renderable's
    /// box).
    pub size: Vec3,
    /// The edge fade distance (`.5`, else the renderable's `.2`; 0 to 100 in the retail data).
    pub fade: f32,
    /// The HDR-only high-pass threshold (the record's **first** `.21`, else the renderable's
    /// `.19`; always 3 in the retail data, never read under standard rendering).
    pub threshold: f32,
    /// The high-pass amount (`.16`, else the renderable's `.13`; 0 to 1).
    pub high_pass: f32,
    /// The strength multiplier (`.6`, else the renderable's `.4`; 0.3 to 1.535).
    pub strength: f32,
    /// The colour-ramp selector (the record's **second** `.21`, else the renderable's `.18`;
    /// 0.5, 0.846, 1.5 or 2).
    pub ramp: f32,
    /// The blur spread (`.8`, else the renderable's `.6`; 0.5 to 6).
    pub blur: f32,
    /// The balance of the two blur taps (`.13`, else the renderable's `.12`; 0.657, 1 or 1.5).
    pub balance: f32,
    /// The renderable's own box (`CBloomRenderable.1`, `Box3f`) in its local frame: minimum
    /// and maximum corner.
    pub local_box: (Vec3, Vec3),
    /// World rotation of the bloom renderable (`CAspect.7`).
    pub rotation: Quat,
    /// World translation of the bloom renderable (`CAspect.7`).
    pub translation: Vec3,
}

/// One field of ground crumbs (`SCrumbsEntity`, T04-064; `docs/re/projectile-classes.md` section 7.2): grass
/// tufts, pebbles and other small pieces the engine scatters over a target model by a baked layout, read from
/// the entity's renderable (`CCrumbsRenderable.1`, a `CCrumbInstance`) as the engine uses it.
#[derive(Clone, Debug, PartialEq)]
pub struct Crumbs {
    /// The entity's serial (`CEntity.1`).
    pub serial: u32,
    /// The editor name from the property record, empty without a record.
    pub name: String,
    /// The spacing of the scatter grid in metres (`CCrumbInstance.1`, 0.45 to 10).
    pub gap: f32,
    /// How much of a grid step the random offset of a crumb keeps away from the next step (`.2`, 0 or 0.1).
    pub random_margin: f32,
    /// The draw distance in metres (`.3`, 25 to 400).
    pub max_distance: f32,
    /// Over how many metres before the draw distance the crumbs fade out (`.10`, 0 to 20).
    pub fade_length: f32,
    /// The bags of the configuration (`CCrumbConfig.1`), indexed by a layout cell's bag byte.
    pub bags: Vec<CrumbBag>,
    /// The baked layout (`CCrumbsLayout`); `None` when the reference is null.
    pub layout: Option<CrumbLayout>,
    /// The model the layout lies on (`.8`, a model renderable): its world placement and stretch; `None` when
    /// the handle is null or names no model renderable.
    pub target: Option<CrumbTarget>,
    /// The directional light the crumbs are lit by (`.9`); `None` when the handle is null or names no light.
    pub light: Option<CrumbLight>,
    /// The vis box whose group the crumbs' renderable is in, as [`StaticModel::vis_box`].
    pub vis_box: Option<usize>,
}

/// One bag of a crumb configuration (`CCrumbBag`): what may grow where a layout cell names this bag.
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbBag {
    /// `CCrumbBag.1`, an editor value (4 in the retail data); not used to scatter.
    pub value_1: i32,
    /// The share of grid points that get a crumb at all (`.2`): the kinds' probabilities sum to it.
    pub density: f32,
    /// The kinds (`.3`), in order: a crumb is the first kind whose running sum of probabilities passes a
    /// random number.
    pub kinds: Vec<CrumbKind>,
}

/// One kind of crumb (`CCrumbKind`).
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbKind {
    /// The weight the editor was given (`.1`).
    pub weight: f32,
    /// The probability of this kind at a grid point (`.2`: the weight scaled so the bag's kinds sum to the
    /// bag's density).
    pub probability: f32,
    /// Raised above the layout's height by this much, metres (`.6`).
    pub height_offset: f32,
    /// A colour as the stored `0xAARRGGBB` (`.5`); not used to scatter.
    pub color: u32,
    /// The smallest and largest stretch of a crumb (`.3`, a `Vector2f`).
    pub size: (f32, f32),
    /// The colour gradient (`.7`, `CGradient.2`): `(position, 0xAARRGGBB)` keys in stored order.
    pub gradient: Vec<(f32, u32)>,
    /// The `.mdl` (`.4`): the path as the world's file table stores it; `None` when null or not external.
    pub model: Option<String>,
}

/// The baked layout of a crumb field (`CCrumbsLayout`), in the target model's own frame.
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbLayout {
    /// The box the grid covers (`.1`), low corner.
    pub min: Vec3,
    /// The box's high corner.
    pub max: Vec3,
    /// Cells along x (`.2`).
    pub width: u32,
    /// Cells along z (`.3`).
    pub height: u32,
    /// The engine's caching tiles along x and z (`.4`, `.5`).
    pub tiles: (u32, u32),
    /// `width Ã— height` cells, row by row along x (`.6`): the high 16 bits are the ground height as a share
    /// of the box's height above its floor (0: no ground), bits 8 to 15 the baked shade, the low byte the bag
    /// (255: none).
    pub cells: Vec<u32>,
}

/// Where a crumb field's target model stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrumbTarget {
    /// World rotation of the model renderable (`CAspect.7`).
    pub rotation: Quat,
    /// World translation of the model renderable (`CAspect.7`).
    pub translation: Vec3,
    /// The model instance's stretch (`CModelInstance.1`).
    pub stretch: Vec3,
}

/// The directional light of a crumb field (`CDirectionalLightSource`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrumbLight {
    /// The light's colour, `0x00RRGGBB` (`CLightSource.1`).
    pub color: u32,
    /// The ambient colour, `0x00RRGGBB` (`CLightSource.2`).
    pub ambient: u32,
    /// World rotation of the light (`CAspect.7`); the light travels along its -Z axis.
    pub rotation: Quat,
}

/// One light source of the world (T04-073; `docs/re/wld-lighting.md`, "Source and property
/// record", and `lighting.md`): the runtime source's own members, placed where its aspect is.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    /// The diffuse colour, `0xAARRGGBB` as stored (`CLightSource.1`; the alpha is not used).
    pub color: u32,
    /// The ambient colour, as `color` (`CLightSource.2`).
    pub ambient: u32,
    /// A dark light, which multiplies instead of adding (`CLightSource.3`).
    pub dark: bool,
    /// The dynamic lighting intensity (`CLightSource.6`).
    pub intensity: f32,
    /// World rotation of the source (`CAspect.7`); the light travels along its -Z axis.
    pub rotation: Quat,
    /// World translation of the source (`CAspect.7`).
    pub translation: Vec3,
    /// The class's own members.
    pub kind: LightKind,
}

/// What kind of [`Light`] a source is.
#[derive(Clone, Debug, PartialEq)]
pub enum LightKind {
    /// `CDirectionalLightSource`.
    Directional {
        /// The box the light acts in, in its own frame (`.1`).
        min: Vec3,
        /// See `min`.
        max: Vec3,
        /// The baked depth map for objects that move (`.15`), when the world has one.
        shadow: Option<ShadowBuffer>,
    },
    /// `CPointLightSource` (a spot when the cone is below 2 pi).
    Point {
        /// Metres at full strength (`.1`).
        hot_spot: f32,
        /// Metres where the light ends (`.2`).
        fall_off: f32,
        /// Full cone angle at full strength, radians (`.6`).
        cone: f32,
        /// Full angle where it has faded out, radians (`.7`).
        soft: f32,
    },
}

/// A `CShadowBuffer` (`docs/re/lighting.md`, "Shadows").
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowBuffer {
    /// Cells across (`.1`).
    pub width: u32,
    /// Cells down (`.2`).
    pub height: u32,
    /// World to the buffer, row by row (`.3`).
    pub matrix: [f32; 16],
    /// The depths, row by row (`.4`).
    pub depths: Vec<u16>,
}

/// One face of the sky cube: the `CCubeRenderable` face members `.10` to `.15`, in that order
/// (`docs/re/environment.md`, "Which face member is which direction").
///
/// The engine axis of each face is the spec's convention (**medium** confidence: the compass names
/// come from the engine, the axes follow the right-handed, y-up, -Z-forward frame): North -Z,
/// West -X, South +Z, East +X, Floor -Y, Ceiling +Y. How each face image is turned is the spec's
/// orientation rule and is left to the code that draws the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkyFace {
    /// `.10`, towards -Z.
    North,
    /// `.11`, towards -X.
    West,
    /// `.12`, towards +Z.
    South,
    /// `.13`, towards +X.
    East,
    /// `.14`, towards -Y (below); present in only 11 retail skies.
    Floor,
    /// `.15`, towards +Y (above).
    Ceiling,
}

impl SkyFace {
    /// Every face, in member order (`.10` to `.15`): the order of [`Sky::faces`].
    pub const ALL: [Self; 6] = [
        Self::North,
        Self::West,
        Self::South,
        Self::East,
        Self::Floor,
        Self::Ceiling,
    ];

    /// The position of this face in [`SkyFace::ALL`] and [`Sky::faces`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The name of its `CCubeRenderable` member (`"10"` to `"15"`).
    pub fn member(self) -> &'static str {
        ["10", "11", "12", "13", "14", "15"][self.index()]
    }
}

/// The sky of a world: its `CCubeBackgroundEntity`, the entity's property record
/// (`CCubeBackgroundProperties`) and its renderables (`CCubeRenderable`,
/// `CSimpleBackgroundViewerRenderable`).
///
/// The values the record and the renderable share (colour, size, the `.4` flag) and the viewer
/// height are taken from the record, as the spec's reader invariant 1 asks; a sky without a record
/// takes them from the renderable and the entity instead (in the retail data they agree, 58 of 58).
#[derive(Clone, Debug, PartialEq)]
pub struct Sky {
    /// The entity's serial (`CEntity.1`).
    pub serial: u32,
    /// The editor name from the property record, empty without a record.
    pub name: String,
    /// The face textures in [`SkyFace::ALL`] order (members `.10` to `.15`): the path as the
    /// world's file table stores it (an external `.tex`; two retail skies name pre-format-8
    /// "legacy" textures), `None` where the member is null. Retail skies have five faces (no
    /// floor), six, or none at all (3 worlds). A member that points at an object stored in the
    /// world itself rather than an external file is also `None` (no retail sky does that).
    pub faces: [Option<String>; 6],
    /// The record's own texture (`CCubeBackgroundProperties.1`): in the retail data always the
    /// same file as one of the faces, so drawing the sky does not need it. `None` when null, when
    /// the sky has no record, or when it is not an external file.
    pub texture: Option<String>,
    /// The colour tint (`CCubeBackgroundProperties.6`, else `CCubeRenderable.3`) as the stored
    /// 32-bit value, which the spec reads as ARGB (`0xFFFFFF` in most skies, where the top byte
    /// is 0).
    pub color: u32,
    /// The cube's half-extent in world units (`.2`, else `CCubeRenderable.1`; 64 in 56 skies).
    pub size: f32,
    /// The viewer's vertical offset in the cube (`.3`, else `en_fViewerY`; -6.66 to 4.52).
    pub viewer_y: f32,
    /// The record's `.4` (else `CCubeRenderable.2`): 0 or 1, meaning not established.
    pub flag_4: f32,
    /// The record's `.5` (`None` without a record): meaning not established.
    pub flag_5: Option<bool>,
    /// The viewer renderable's `.1` (5.22 or 55.68 in the retail data; meaning not
    /// established), `None` when the entity has no viewer renderable.
    pub viewer_value: Option<f32>,
    /// The entity's rotation (`en_qvPlacement`): the renderer turns the whole cube by it, in
    /// full (`environment.md`, T01-409; 44 of the 58 retail skies are turned, all about +y).
    pub rotation: Quat,
    /// The entity's position (`en_qvPlacement`); never used by the renderer: the cube is drawn
    /// around the viewer, not here (T01-409).
    pub translation: Vec3,
}

impl Sky {
    /// The texture path of one face, `None` when the face is absent.
    pub fn face(&self, face: SkyFace) -> Option<&str> {
        self.faces[face.index()].as_deref()
    }

    /// How many faces name a texture.
    pub fn face_count(&self) -> usize {
        self.faces.iter().filter(|f| f.is_some()).count()
    }
}

/// A `CNMLink`'s direction (`.4`): which side of the owner node's rectangle the link crosses, and
/// so the direction of travel from the owner to the target (`wld-navigation.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NavDirection {
    /// `+z`.
    PlusZ,
    /// `+x`.
    PlusX,
    /// `-z`.
    MinusZ,
    /// `-x`.
    MinusX,
}

impl NavDirection {
    fn from_stored(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::PlusZ),
            1 => Ok(Self::PlusX),
            2 => Ok(Self::MinusZ),
            3 => Ok(Self::MinusX),
            other => Err(bad(format!(
                "a nav link direction of {other}, not 0..3 (wld-navigation.md)"
            ))),
        }
    }

    /// The waypoint push for this direction of travel: 0.01 m across the crossing, into the node
    /// nearer the end point (`behavior-navigation-mover.md` section 3.4).
    #[must_use]
    pub fn push(self) -> Vec3 {
        match self {
            Self::PlusZ => Vec3::new(0.0, 0.0, 0.01),
            Self::PlusX => Vec3::new(0.01, 0.0, 0.0),
            Self::MinusZ => Vec3::new(0.0, 0.0, -0.01),
            Self::MinusX => Vec3::new(-0.01, 0.0, 0.0),
        }
    }
}

/// One outgoing link of a [`NavNode`] (`CNMLink`/`CNMLinkSearch`): a directed edge to a
/// neighbouring node across their shared rectangle edge.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NavLink {
    /// The neighbour this link leads to, an index into [`NavMesh::nodes`].
    pub target: u32,
    /// The direction of travel (`.4`).
    pub direction: NavDirection,
    /// The height at the crossing (`.6`; always the `y` of [`NavLink::point`]).
    pub height: f32,
    /// The centre of the shared edge segment (`.10`).
    pub point: Vec3,
}

/// One node of the authored navigation mesh (`CNMNode`): an axis-aligned rectangle of the ground
/// plane, in integer world units, with a height plane and its own outgoing links.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NavNode {
    /// The rectangle's minimum corner, x (`.5`).
    pub x: i32,
    /// The rectangle's minimum corner, z (`.6`).
    pub z: i32,
    /// The rectangle's width along x (`.7`, 1 or more).
    pub width: u16,
    /// The rectangle's depth along z (`.8`, 1 or more).
    pub depth: u16,
    /// The height plane `height = plane[0] + plane[1] * x + plane[2] * z` in world coordinates
    /// (`.4`, `wld-navigation.md`: "medium", `behavior-navigation-mover.md` section 3.2).
    pub plane: [f32; 3],
    /// This node's own outgoing links, in `CNMLinkSearch` chain order (the chain from `.1`
    /// through `CNMLinkSearch.2`; `wld-navigation.md` reader invariant 1).
    pub links: Vec<NavLink>,
}

impl NavNode {
    /// Whether the point `(x, z)` lies in this node's rectangle (`[x, x + width) Ã— [z, z +
    /// depth)`, `behavior-navigation-mover.md` section 3.2).
    #[must_use]
    pub fn contains_xz(&self, x: f32, z: f32) -> bool {
        let (x0, z0) = (self.x as f32, self.z as f32);
        let (x1, z1) = (x0 + self.width as f32, z0 + self.depth as f32);
        x >= x0 && x < x1 && z >= z0 && z < z1
    }

    /// The rectangle's centre, x and z.
    #[must_use]
    pub fn center_xz(&self) -> (f32, f32) {
        (
            self.x as f32 + self.width as f32 / 2.0,
            self.z as f32 + self.depth as f32 / 2.0,
        )
    }

    /// The height plane at `(x, z)` (`behavior-navigation-mover.md` section 3.2).
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        self.plane[0] + self.plane[1] * x + self.plane[2] * z
    }

    /// The rectangle's centre, at its own plane height.
    #[must_use]
    pub fn center(&self) -> Vec3 {
        let (x, z) = self.center_xz();
        Vec3::new(x, self.height_at(x, z), z)
    }
}

/// The authored navigation mesh of a world (`CNavMesh`, `wld-navigation.md`): a set of ground
/// rectangles joined by directed links on their shared edges.
///
/// The quadtree node-lookup grid (`CNavigationGrid`, `.30`) is not read: [`NavMesh::node_at`]
/// scans every node instead (`wld-navigation.md` reader invariant 2 already forbids assuming a
/// faster index lines up one to one with the nodes, so a linear scan is always correct, just not
/// the fast path the real engine takes. No level needed it so far.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NavMesh {
    /// Every node, in file order; a link's `target` indexes this list.
    pub nodes: Vec<NavNode>,
}

impl NavMesh {
    /// The node under the point `(x, z)` (`behavior-navigation-mover.md` section 3.2): no
    /// containing node is `None`; one is that node; several (stacked levels) is the one whose
    /// plane height at `(x, z)` is nearest `y`, the first of equal distance winning.
    #[must_use]
    pub fn node_at(&self, x: f32, y: f32, z: f32) -> Option<u32> {
        let mut best: Option<(u32, f32)> = None;
        for (i, node) in self.nodes.iter().enumerate() {
            if !node.contains_xz(x, z) {
                continue;
            }
            let dy = (node.height_at(x, z) - y).abs();
            if best.is_none_or(|(_, best_dy)| dy < best_dy) {
                best = Some((i as u32, dy));
            }
        }
        best.map(|(i, _)| i)
    }
}

/// The parts of a `.wld` world this crate reads.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    /// Gravity in m/sÂ², y up (`CWorld.10`).
    pub gravity: Vec3,
    /// The number of entities of the world (`CWorld.1`), of every class.
    pub entity_count: usize,
    /// Every `CStaticModelEntity`, in entity-list order.
    pub static_models: Vec<StaticModel>,
    /// Every vis box that can be read, in object order.
    pub vis_boxes: Vec<VisBox>,
    /// Every `CSpawnMarkerEntity`, in entity-list order. Only deathmatch worlds have them, and
    /// only deathmatch places players at them (`helper-classes-iterators.md` section 2.5,
    /// `chapter-restore-players.md` section 2.9).
    pub spawn_markers: Vec<Marker>,
    /// Every `CChapterInfoEntity` (what the player starts a chapter with), in entity-list order.
    /// That order is not the order of the chain: follow [`World::first_chapter`] and
    /// [`Marker::next`], or use [`World::chapter_chain`].
    pub chapters: Vec<Marker>,
    /// The world's first chapter (`CWorldInfoEntity.2`, the handle a new game starts at) as an
    /// index into [`World::chapters`]; `None` when the world has no world info entity, its
    /// handle is null (8 retail worlds) or names no chapter of the entity list. With several
    /// world info entities (none in the retail data) the first in entity-list order counts.
    pub first_chapter: Option<usize>,
    /// The sky (`CCubeBackgroundEntity`), `None` when the world has none (one retail world,
    /// `dockingbay`). Retail worlds have at most one; if a world had several, this is the first
    /// in entity-list order.
    pub sky: Option<Sky>,
    /// How many model instances of the world are lit, and by how many oven modifiers.
    pub lightmap_counts: LightmapCounts,
    /// The models embedded in the world that a static model names, each once, sorted by object
    /// id ([`World::embedded_model`]).
    pub embedded_models: Vec<EmbeddedModel>,
    /// Every `CHazeEntity`, in entity-list order.
    pub hazes: Vec<Haze>,
    /// Every `CBloomEntity`, in entity-list order.
    pub blooms: Vec<Bloom>,
    /// The authored navigation mesh (`CNavMesh`, T07-050; `docs/re/wld-navigation.md`), `None`
    /// when the world has no `CNavMesh` object or its node list is empty (6 and 5 of the 59
    /// retail worlds respectively; `CanUseNavigation`'s own rule, `behavior-navigation-mover.md`
    /// section 3.1: "true when ... its mesh has at least one node").
    pub nav_mesh: Option<NavMesh>,
    /// Every `SCrumbsEntity` (ground crumbs: grass and pebbles, T04-064), in entity-list order.
    pub crumbs: Vec<Crumbs>,
    /// Every light source that can be read (T04-073), in object order; one that cannot is left
    /// out.
    pub lights: Vec<Light>,
    /// Every `SFlareEntity` that can be read (T04-089), in entity-list order; one that cannot is left out.
    pub flares: Vec<Flare>,
    /// The entities whose effect renderable (`CEffectRenderable`) is in a vis box's group: the entity's serial and the
    /// box, an index into [`World::vis_boxes`].
    pub vis_effects: Vec<(u32, usize)>,
    /// The entities that are not static models and whose model renderable (`CModelRenderable`) is in a vis box's
    /// group (items, props, doors, portals and characters): the entity's serial and the box, an index into
    /// [`World::vis_boxes`] (T04-145).
    pub vis_things: Vec<(u32, usize)>,
}

/// A lens flare or lamp glow: its `SFlareEntity` and the `CFlareRenderable` that carries the values.
#[derive(Clone, Debug, PartialEq)]
pub struct Flare {
    /// The entity's serial (`CEntity.1`).
    pub serial: u32,
    /// The serial of the entity it hangs on (`SFlareEntity.2`, a static model): it goes with it.
    pub parent: Option<u32>,
    /// The renderable's place in the world.
    pub translation: Vec3,
    /// `.2`: the flare's colour, ARGB.
    pub color: u32,
    /// `.4`: distance up to which it is at full strength.
    pub near: f32,
    /// `.5`: distance from which it is gone.
    pub far: f32,
    /// `.6`: half-size of the source.
    pub radius: f32,
    /// `.7`: strength of the screen glare.
    pub glare: f32,
    /// `.1`: the parts, stored in the world or in a `.lfx` file.
    pub configuration: FlareSource,
    /// The vis box whose group the flare's renderable is in, as [`StaticModel::vis_box`].
    pub vis_box: Option<usize>,
}

/// Where a flare's parts are.
#[derive(Clone, Debug, PartialEq)]
pub enum FlareSource {
    /// A `CFlareConfiguration` stored in the world.
    Embedded(Vec<FlarePart>),
    /// An external `.lfx` file.
    File(String),
}

// ---------------------------------------------------------------------------------------------
// The typed views of the classes read (member names from `wld-entity-schema.md`).
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, MetaDeserialize)]
struct Vector3f {
    #[meta(owner = "Vector3f", name = "1")]
    x: f32,
    #[meta(owner = "Vector3f", name = "2")]
    y: f32,
    #[meta(owner = "Vector3f", name = "3")]
    z: f32,
}

impl From<Vector3f> for Vec3 {
    fn from(v: Vector3f) -> Self {
        Self::new(v.x, v.y, v.z)
    }
}

#[derive(MetaDeserialize)]
struct Quaternion4f {
    #[meta(owner = "Quaternion4f", name = "1")]
    x: f32,
    #[meta(owner = "Quaternion4f", name = "2")]
    y: f32,
    #[meta(owner = "Quaternion4f", name = "3")]
    z: f32,
    #[meta(owner = "Quaternion4f", name = "4")]
    w: f32,
}

#[derive(MetaDeserialize)]
struct QuatVect {
    #[meta(owner = "QuatVect", name = "1")]
    rotation: Quaternion4f,
    #[meta(owner = "QuatVect", name = "2")]
    translation: Vector3f,
}

impl QuatVect {
    fn split(self) -> (Quat, Vec3) {
        let q = self.rotation;
        (Quat::from_xyzw(q.x, q.y, q.z, q.w), self.translation.into())
    }
}

#[derive(MetaDeserialize)]
struct WorldRoot {
    #[meta(owner = "CWorld", name = "1")]
    entities: Vec<ObjectRef>,
    #[meta(owner = "CWorld", name = "5")]
    records: Vec<ObjectRef>,
    #[meta(owner = "CWorld", name = "10")]
    gravity: Vector3f,
}

#[derive(MetaDeserialize)]
struct Record {
    #[meta(owner = "CEntityProperties", name = "2")]
    entity: ObjectRef,
    #[meta(owner = "CEntityProperties", name = "4")]
    name: String,
}

#[derive(MetaDeserialize)]
struct FlareEntity {
    #[meta(owner = "SFlareEntity", name = "1")]
    renderable: ObjectRef,
    #[meta(owner = "SFlareEntity", name = "2", default)]
    parent: ObjectRef,
}

#[derive(MetaDeserialize)]
struct FlareRenderable {
    #[meta(owner = "CFlareRenderable", name = "1")]
    configuration: ObjectRef,
    #[meta(owner = "CFlareRenderable", name = "2")]
    color: u32,
    #[meta(owner = "CFlareRenderable", name = "4")]
    near: f32,
    #[meta(owner = "CFlareRenderable", name = "5")]
    far: f32,
    #[meta(owner = "CFlareRenderable", name = "6")]
    radius: f32,
    #[meta(owner = "CFlareRenderable", name = "7")]
    glare: f32,
}

#[derive(MetaDeserialize)]
struct EmbeddedFlare {
    #[meta(owner = "CFlareConfiguration", name = "1")]
    parts: Vec<EmbeddedFlarePart>,
}

#[derive(MetaDeserialize)]
struct EmbeddedFlarePart {
    #[meta(owner = "CFlarePart", name = "1")]
    texture: ObjectRef,
    #[meta(owner = "CFlarePart", name = "10")]
    color: u32,
    #[meta(owner = "CFlarePart", name = "2")]
    offset: f32,
    #[meta(owner = "CFlarePart", name = "3")]
    size: f32,
    #[meta(owner = "CFlarePart", name = "4")]
    aspect: f32,
    #[meta(owner = "CFlarePart", name = "5")]
    amplification: f32,
    #[meta(owner = "CFlarePart", name = "6")]
    desaturation: f32,
    #[meta(owner = "CFlarePart", name = "7")]
    falloff: f32,
    #[meta(owner = "CFlarePart", name = "8")]
    rotation: f32,
    #[meta(owner = "CFlarePart", name = "9")]
    flags: u32,
}

#[derive(MetaDeserialize)]
struct Entity {
    #[meta(owner = "CEntity", name = "1")]
    serial: u32,
}

/// Read on its own: a chapter that lacks the member just has no next chapter.
#[derive(MetaDeserialize)]
struct ChapterLink {
    #[meta(owner = "CChapterInfoEntity", name = "2")]
    next: ObjectRef,
}

/// Read on its own: a world info that lacks the member just names no first chapter.
#[derive(MetaDeserialize)]
struct WorldInfoLink {
    #[meta(owner = "CWorldInfoEntity", name = "2")]
    first_chapter: ObjectRef,
}

#[derive(MetaDeserialize)]
struct StaticModelEntity {
    #[meta(owner = "CStaticModelEntity", name = "1")]
    renderable: ObjectRef,
    #[meta(owner = "CStaticModelEntity", name = "10")]
    mechanism: ObjectRef,
}

#[derive(MetaDeserialize)]
struct SkyEntity {
    #[meta(owner = "CCubeBackgroundEntity", name = "1")]
    cube: ObjectRef,
    #[meta(owner = "CCubeBackgroundEntity", name = "3")]
    viewer: ObjectRef,
    #[meta(owner = "CCubeBackgroundEntity", name = "en_qvPlacement")]
    placement: QuatVect,
    #[meta(owner = "CCubeBackgroundEntity", name = "en_fViewerY")]
    viewer_y: f32,
}

#[derive(MetaDeserialize)]
struct CubeRenderable {
    #[meta(owner = "CCubeRenderable", name = "1")]
    size: f32,
    #[meta(owner = "CCubeRenderable", name = "2")]
    flag: f32,
    #[meta(owner = "CCubeRenderable", name = "3")]
    color: u32,
    #[meta(owner = "CCubeRenderable", name = "10")]
    north: ObjectRef,
    #[meta(owner = "CCubeRenderable", name = "11")]
    west: ObjectRef,
    #[meta(owner = "CCubeRenderable", name = "12")]
    south: ObjectRef,
    #[meta(owner = "CCubeRenderable", name = "13")]
    east: ObjectRef,
    #[meta(owner = "CCubeRenderable", name = "14")]
    floor: ObjectRef,
    #[meta(owner = "CCubeRenderable", name = "15")]
    ceiling: ObjectRef,
}

#[derive(MetaDeserialize)]
struct ViewerRenderable {
    #[meta(owner = "CSimpleBackgroundViewerRenderable", name = "1")]
    value: f32,
}

#[derive(MetaDeserialize)]
struct SkyRecord {
    #[meta(owner = "CCubeBackgroundProperties", name = "1")]
    texture: ObjectRef,
    #[meta(owner = "CCubeBackgroundProperties", name = "2")]
    size: f32,
    #[meta(owner = "CCubeBackgroundProperties", name = "3")]
    viewer_y: f32,
    #[meta(owner = "CCubeBackgroundProperties", name = "4")]
    flag_4: f32,
    #[meta(owner = "CCubeBackgroundProperties", name = "5")]
    flag_5: bool,
    #[meta(owner = "CCubeBackgroundProperties", name = "6")]
    color: u32,
}

#[derive(MetaDeserialize)]
struct Box3f {
    #[meta(owner = "Box3f", name = "1")]
    x0: f32,
    #[meta(owner = "Box3f", name = "2")]
    y0: f32,
    #[meta(owner = "Box3f", name = "3")]
    z0: f32,
    #[meta(owner = "Box3f", name = "4")]
    x1: f32,
    #[meta(owner = "Box3f", name = "5")]
    y1: f32,
    #[meta(owner = "Box3f", name = "6")]
    z1: f32,
}

#[derive(MetaDeserialize)]
struct HazeEntity {
    #[meta(owner = "CHazeEntity", name = "1")]
    renderable: ObjectRef,
}

/// Read on its own: a haze that lacks the member just has no parent.
#[derive(MetaDeserialize)]
struct HazeParent {
    #[meta(owner = "CHazeEntity", name = "en_henParent")]
    parent: ObjectRef,
}

#[derive(MetaDeserialize)]
struct HazeRenderable {
    #[meta(owner = "CHazeEffectRenderable", name = "1")]
    bounds: Box3f,
    #[meta(owner = "CHazeEffectRenderable", name = "2")]
    fade: f32,
    #[meta(owner = "CHazeEffectRenderable", name = "3")]
    color: u32,
    #[meta(owner = "CHazeEffectRenderable", name = "4")]
    near: f32,
    #[meta(owner = "CHazeEffectRenderable", name = "5")]
    far: f32,
    #[meta(owner = "CHazeEffectRenderable", name = "7")]
    value_10: f32,
}

#[derive(MetaDeserialize)]
struct HazeRecord {
    #[meta(owner = "CHazeProperties", name = "1")]
    color: u32,
    #[meta(owner = "CHazeProperties", name = "2")]
    x: f32,
    #[meta(owner = "CHazeProperties", name = "3")]
    y: f32,
    #[meta(owner = "CHazeProperties", name = "4")]
    z: f32,
    #[meta(owner = "CHazeProperties", name = "5")]
    fade: f32,
    #[meta(owner = "CHazeProperties", name = "6")]
    near: f32,
    #[meta(owner = "CHazeProperties", name = "7")]
    far: f32,
    #[meta(owner = "CHazeProperties", name = "10")]
    value_10: f32,
}

#[derive(MetaDeserialize)]
struct BloomEntity {
    #[meta(owner = "CBloomEntity", name = "1")]
    renderable: ObjectRef,
}

#[derive(MetaDeserialize)]
struct BloomRenderable {
    #[meta(owner = "CBloomRenderable", name = "1")]
    bounds: Box3f,
    #[meta(owner = "CBloomRenderable", name = "2")]
    fade: f32,
    #[meta(owner = "CBloomRenderable", name = "3")]
    color: u32,
    #[meta(owner = "CBloomRenderable", name = "4")]
    strength: f32,
    #[meta(owner = "CBloomRenderable", name = "6")]
    blur: f32,
    #[meta(owner = "CBloomRenderable", name = "12")]
    balance: f32,
    #[meta(owner = "CBloomRenderable", name = "13")]
    high_pass: f32,
    #[meta(owner = "CBloomRenderable", name = "18")]
    ramp: f32,
    #[meta(owner = "CBloomRenderable", name = "19")]
    threshold: f32,
}

/// The record's members with unique names; the two named `21` are read by position
/// ([`bloom_record_21`]).
#[derive(MetaDeserialize)]
struct BloomRecord {
    #[meta(owner = "CBloomProperties", name = "1")]
    color: u32,
    #[meta(owner = "CBloomProperties", name = "2")]
    x: f32,
    #[meta(owner = "CBloomProperties", name = "3")]
    y: f32,
    #[meta(owner = "CBloomProperties", name = "4")]
    z: f32,
    #[meta(owner = "CBloomProperties", name = "5")]
    fade: f32,
    #[meta(owner = "CBloomProperties", name = "6")]
    strength: f32,
    #[meta(owner = "CBloomProperties", name = "8")]
    blur: f32,
    #[meta(owner = "CBloomProperties", name = "13")]
    balance: f32,
    #[meta(owner = "CBloomProperties", name = "16")]
    high_pass: f32,
}

#[derive(MetaDeserialize)]
struct CrumbsEntity {
    #[meta(owner = "SCrumbsEntity", name = "1")]
    renderable: ObjectRef,
}

#[derive(MetaDeserialize)]
struct CrumbsRenderable {
    #[meta(owner = "CCrumbsRenderable", name = "1")]
    instance: ObjectRef,
}

#[derive(MetaDeserialize)]
struct CrumbInstance {
    #[meta(owner = "CCrumbInstance", name = "1")]
    gap: f32,
    #[meta(owner = "CCrumbInstance", name = "2")]
    random_margin: f32,
    #[meta(owner = "CCrumbInstance", name = "3")]
    max_distance: f32,
    #[meta(owner = "CCrumbInstance", name = "10")]
    fade_length: f32,
    #[meta(owner = "CCrumbInstance", name = "4")]
    config: ObjectRef,
    #[meta(owner = "CCrumbInstance", name = "5")]
    layout: ObjectRef,
    #[meta(owner = "CCrumbInstance", name = "8")]
    target: ObjectRef,
    #[meta(owner = "CCrumbInstance", name = "9")]
    light: ObjectRef,
}

#[derive(MetaDeserialize)]
struct CrumbConfigRoot {
    #[meta(owner = "CCrumbConfig", name = "1")]
    bags: Vec<CrumbBagRecord>,
}

#[derive(MetaDeserialize)]
struct CrumbBagRecord {
    #[meta(owner = "CCrumbBag", name = "1")]
    value_1: i32,
    #[meta(owner = "CCrumbBag", name = "2")]
    density: f32,
    #[meta(owner = "CCrumbBag", name = "3")]
    kinds: Vec<CrumbKindRecord>,
}

#[derive(MetaDeserialize)]
struct Vector2f {
    #[meta(owner = "Vector2f", name = "1")]
    x: f32,
    #[meta(owner = "Vector2f", name = "2")]
    y: f32,
}

#[derive(MetaDeserialize)]
struct ColorKeyFrame {
    #[meta(owner = "CColorKeyFrame", name = "1")]
    position: f32,
    #[meta(owner = "CColorKeyFrame", name = "2")]
    color: u32,
}

#[derive(MetaDeserialize)]
struct Gradient {
    #[meta(owner = "CGradient", name = "2")]
    keys: Vec<ColorKeyFrame>,
}

#[derive(MetaDeserialize)]
struct CrumbKindRecord {
    #[meta(owner = "CCrumbKind", name = "1")]
    weight: f32,
    #[meta(owner = "CCrumbKind", name = "2")]
    probability: f32,
    #[meta(owner = "CCrumbKind", name = "6")]
    height_offset: f32,
    #[meta(owner = "CCrumbKind", name = "5")]
    color: u32,
    #[meta(owner = "CCrumbKind", name = "3")]
    size: Vector2f,
    #[meta(owner = "CCrumbKind", name = "7")]
    gradient: Gradient,
    #[meta(owner = "CCrumbKind", name = "4")]
    model: ObjectRef,
}

#[derive(MetaDeserialize)]
struct CrumbsLayoutRecord {
    #[meta(owner = "CCrumbsLayout", name = "1")]
    bounds: Box3f,
    #[meta(owner = "CCrumbsLayout", name = "2")]
    width: u32,
    #[meta(owner = "CCrumbsLayout", name = "3")]
    height: u32,
    #[meta(owner = "CCrumbsLayout", name = "4")]
    tiles_x: u32,
    #[meta(owner = "CCrumbsLayout", name = "5")]
    tiles_z: u32,
    #[meta(owner = "CCrumbsLayout", name = "6")]
    cells: Vec<u32>,
}

#[derive(MetaDeserialize)]
struct LightSource {
    #[meta(owner = "CLightSource", name = "1")]
    color: u32,
    #[meta(owner = "CLightSource", name = "2")]
    ambient: u32,
}

#[derive(MetaDeserialize)]
struct LightSourceRest {
    #[meta(owner = "CLightSource", name = "3", default)]
    dark: bool,
}

/// Read apart from [`LightSourceRest`]: a source without it has the full intensity.
#[derive(MetaDeserialize)]
struct LightIntensity {
    #[meta(owner = "CLightSource", name = "6")]
    intensity: f32,
}

#[derive(MetaDeserialize)]
struct PointLightSource {
    #[meta(owner = "CPointLightSource", name = "1")]
    hot_spot: f32,
    #[meta(owner = "CPointLightSource", name = "2")]
    fall_off: f32,
    #[meta(owner = "CPointLightSource", name = "6")]
    cone: f32,
    #[meta(owner = "CPointLightSource", name = "7")]
    soft: f32,
}

#[derive(MetaDeserialize)]
struct DirectionalLightSource {
    #[meta(owner = "CDirectionalLightSource", name = "1")]
    bounds: Box3f,
    #[meta(owner = "CDirectionalLightSource", name = "15", default)]
    shadow: ObjectRef,
}

#[derive(MetaDeserialize)]
struct ShadowBufferRecord {
    #[meta(owner = "CShadowBuffer", name = "1")]
    width: u32,
    #[meta(owner = "CShadowBuffer", name = "2")]
    height: u32,
    #[meta(owner = "CShadowBuffer", name = "3")]
    matrix: Value,
    #[meta(owner = "CShadowBuffer", name = "4")]
    depths: Vec<u16>,
}

#[derive(MetaDeserialize)]
struct Aspect {
    #[meta(owner = "CAspect", name = "1")]
    parent: ObjectRef,
    #[meta(owner = "CAspect", name = "5")]
    owner: ObjectRef,
    #[meta(owner = "CAspect", name = "7")]
    world: QuatVect,
}

#[derive(MetaDeserialize)]
struct ModelRenderable {
    #[meta(owner = "CModelRenderable", name = "1")]
    instance: ObjectRef,
}

#[derive(MetaDeserialize)]
struct ModelInstance {
    #[meta(owner = "CModelInstance", name = "1")]
    scale: Vector3f,
    #[meta(owner = "CModelInstance", name = "3")]
    model: ObjectRef,
}

/// A vis box's own members, read apart from [`Aspect`].
#[derive(MetaDeserialize)]
struct VisBoxMembers {
    #[meta(owner = "CVisBoxRenderable", name = "1")]
    size: Vector3f,
    #[meta(owner = "CVisBoxRenderable", name = "2")]
    cull: f32,
}

/// The group a renderable is in, read apart: a renderable without it is in none.
#[derive(MetaDeserialize)]
struct Grouped {
    #[meta(owner = "CRenderable", name = "2")]
    group: ObjectRef,
}

/// A distance at or above this is the files' "no limit" (3.0e38 is stored).
const NO_CULL_LIMIT: f32 = 1.0e30;

/// Every vis box that can be read, and each one's place in the list by object id. A box that cannot be read is left
/// out, so that its members are drawn as if in no group.
fn vis_boxes(g: &Graph<'_>) -> Result<(Vec<VisBox>, HashMap<u32, usize>)> {
    let mut boxes = Vec::new();
    let mut by_id = HashMap::new();
    let mut parents = Vec::new();
    for o in &g.decoded.objects {
        if g.class_of(o) != "CVisBoxRenderable" {
            continue;
        }
        let (Ok(aspect), Ok(members)) = (
            g.typed::<Aspect>(o, "a vis box"),
            g.typed::<VisBoxMembers>(o, "a vis box"),
        ) else {
            continue;
        };
        let (rotation, translation) = aspect.world.split();
        let size: Vec3 = members.size.into();
        let length = rotation.length();
        if !(length.is_finite() && length > 1e-6 && translation.is_finite() && size.is_finite()) {
            continue;
        }
        by_id.insert(o.id, boxes.len());
        parents.push(g.typed::<Grouped>(o, "").ok().and_then(|p| p.group.0));
        boxes.push(VisBox {
            rotation: rotation / length,
            translation,
            size: size.abs(),
            cull_distance: (members.cull >= 0.0 && members.cull < NO_CULL_LIMIT)
                .then_some(members.cull),
            parent: None,
        });
    }
    for (vis, parent) in boxes.iter_mut().zip(parents) {
        vis.parent = parent.and_then(|id| by_id.get(&id).copied());
    }
    // A chain longer than the list has come back to a box of itself.
    for start in 0..boxes.len() {
        let mut at = boxes[start].parent;
        for _ in 0..boxes.len() {
            at = at.and_then(|i| boxes[i].parent);
        }
        if at.is_some() {
            return Err(bad("the vis boxes are members of one another in a circle"));
        }
    }
    Ok((boxes, by_id))
}

/// Read apart from [`ModelInstance`]: a broken modifier list costs the lightmap, not the model.
#[derive(MetaDeserialize)]
struct InstanceModifiers {
    #[meta(owner = "CModelInstance", name = "4")]
    list: ObjectRef,
}

/// A static model's property record, read apart: a missing shadow setting costs the shadow, not the model.
#[derive(MetaDeserialize)]
struct StaticModelShadow {
    #[meta(owner = "CStaticModelProperties", name = "9")]
    setting: i32,
}

/// A static model's cull distance and fade length, read apart: a record without them costs the cull, not the model.
#[derive(MetaDeserialize)]
struct StaticModelDistances {
    #[meta(owner = "CStaticModelProperties", name = "5")]
    cull: f32,
    #[meta(owner = "CStaticModelProperties", name = "6")]
    fade: f32,
}

/// Read apart from [`StaticModelEntity`]: a missing name costs the animation, not the model.
#[derive(MetaDeserialize)]
struct ConfiguredAnimation {
    #[meta(owner = "CStaticModelEntity", name = "20")]
    name: u32,
}

/// Read apart from [`ModelInstance`], as [`InstanceModifiers`] is.
#[derive(MetaDeserialize)]
struct InstanceAnimQueue {
    #[meta(owner = "CModelInstance", name = "2")]
    queue: AnimQueueHandle,
}

#[derive(MetaDeserialize)]
struct AnimQueueHandle {
    #[meta(owner = "CAnimQueue", name = "1")]
    queue: ObjectRef,
}

#[derive(MetaDeserialize)]
struct AnimQueue {
    #[meta(owner = "CAnimQueueImp", name = "6")]
    lists: Vec<PlayedList>,
}

#[derive(MetaDeserialize)]
struct PlayedList {
    #[meta(owner = "PlayedListImp", name = "5")]
    anims: Vec<PlayedAnim>,
}

#[derive(MetaDeserialize)]
struct PlayedAnim {
    #[meta(owner = "PlayedAnimImp", name = "7")]
    name: u32,
    #[meta(owner = "PlayedAnimImp", name = "8")]
    flags: u32,
}

#[derive(MetaDeserialize)]
struct ModifierList {
    #[meta(owner = "CShaderModifierList", name = "1")]
    modifiers: Vec<ObjectRef>,
}

#[derive(MetaDeserialize)]
struct OvenModifier {
    #[meta(owner = "CTextureOvenShaderModifier", name = "1")]
    texture_param: u32,
    #[meta(owner = "CTextureOvenShaderModifier", name = "2")]
    uv_param: u32,
    #[meta(owner = "CTextureOvenShaderModifier", name = "3")]
    uv_map: UvMapArg,
    #[meta(owner = "CTextureOvenShaderModifier", name = "4")]
    texture: TextureArg,
}

#[derive(MetaDeserialize)]
struct UvMapArg {
    #[meta(owner = "CShaderArgValUVMap", name = "1")]
    id: u32,
}

#[derive(MetaDeserialize)]
struct TextureArg {
    #[meta(owner = "CShaderArgValTexture", name = "1")]
    texture: ObjectRef,
}

#[derive(MetaDeserialize)]
struct NMNode {
    #[meta(owner = "CNMNode", name = "1")]
    first_link: i32,
    #[meta(owner = "CNMNode", name = "4")]
    plane: [f32; 3],
    #[meta(owner = "CNMNode", name = "5")]
    x: i16,
    #[meta(owner = "CNMNode", name = "6")]
    z: i16,
    #[meta(owner = "CNMNode", name = "7")]
    width: u16,
    #[meta(owner = "CNMNode", name = "8")]
    depth: u16,
}

#[derive(MetaDeserialize)]
struct NMLinkSearch {
    #[meta(owner = "CNMLinkSearch", name = "1")]
    target: i32,
    #[meta(owner = "CNMLinkSearch", name = "2")]
    next: i32,
}

#[derive(MetaDeserialize)]
struct NMLink {
    #[meta(owner = "CNMLink", name = "4")]
    direction: i32,
    #[meta(owner = "CNMLink", name = "6")]
    height: f32,
    #[meta(owner = "CNMLink", name = "10")]
    point: Vector3f,
}

#[derive(MetaDeserialize)]
struct NavMeshRoot {
    #[meta(owner = "CNavMesh", name = "26")]
    nodes: Vec<NMNode>,
    #[meta(owner = "CNavMesh", name = "28")]
    link_search: Vec<NMLinkSearch>,
    #[meta(owner = "CNavMesh", name = "29")]
    links: Vec<NMLink>,
}

/// Read a `CNavMesh` object: every node's own link chain, walked from `CNMNode.1` through
/// `CNMLinkSearch.2` (`wld-navigation.md` reader invariant 1), each link's target node
/// (`CNMLinkSearch.1`) and its own direction/height/centre point.
///
/// # Errors
/// [`Error::Invalid`] if the link and link-search lists have different lengths, a node's own
/// chain does not end (cycles back through links already walked: a corrupt mesh,
/// `wld-navigation.md` reader invariant 3), a link's own direction is not 0..3, or a link or
/// link-search index is out of range.
fn nav_mesh(g: &Graph<'_>, o: &Object) -> Result<NavMesh> {
    let what = format!("the nav mesh {}", o.id);
    let root: NavMeshRoot = g.typed(o, &what)?;
    let link_count = root.links.len();
    if root.link_search.len() != link_count {
        return Err(bad(format!(
            "{what}: {} links but {} link-search entries",
            link_count,
            root.link_search.len()
        )));
    }
    let node_count = root.nodes.len();
    let mut nodes = Vec::with_capacity(node_count);
    for (ni, n) in root.nodes.iter().enumerate() {
        let mut links = Vec::new();
        let mut cur = n.first_link;
        let mut steps = 0usize;
        while cur != -1 {
            if steps > link_count {
                return Err(bad(format!("{what}: node {ni}'s own link chain cycles")));
            }
            steps += 1;
            let idx = usize::try_from(cur).map_err(|_| {
                bad(format!(
                    "{what}: node {ni} names a negative link index {cur}"
                ))
            })?;
            let link = root.links.get(idx).ok_or_else(|| {
                bad(format!(
                    "{what}: node {ni} names link {idx}, out of range ({link_count} links)"
                ))
            })?;
            let search = &root.link_search[idx];
            let direction = NavDirection::from_stored(link.direction)?;
            let target = u32::try_from(search.target).map_err(|_| {
                bad(format!(
                    "{what}: link {idx} targets a negative node index {}",
                    search.target
                ))
            })?;
            if target as usize >= node_count {
                return Err(bad(format!(
                    "{what}: link {idx} targets node {target}, out of range ({node_count} nodes)"
                )));
            }
            links.push(NavLink {
                target,
                direction,
                height: link.height,
                point: link.point.into(),
            });
            cur = search.next;
        }
        nodes.push(NavNode {
            x: i32::from(n.x),
            z: i32::from(n.z),
            width: n.width,
            depth: n.depth,
            plane: n.plane,
            links,
        });
    }
    Ok(NavMesh { nodes })
}

const OVEN_MODIFIER: &str = "CTextureOvenShaderModifier";

/// The decoded file with an id index over the main objects and the extra records.
struct Graph<'a> {
    container: &'a Container<'a>,
    decoded: &'a Decoded,
    by_id: HashMap<u32, &'a Object>,
}

impl<'a> Graph<'a> {
    fn new(container: &'a Container<'a>, decoded: &'a Decoded) -> Result<Self> {
        let mut by_id = HashMap::with_capacity(decoded.objects.len() + decoded.extra.len());
        for o in decoded.objects.iter().chain(&decoded.extra) {
            if by_id.insert(o.id, o).is_some() {
                return Err(bad(format!("object id {} is used twice", o.id)));
            }
        }
        Ok(Self {
            container,
            decoded,
            by_id,
        })
    }

    fn types(&self) -> &'a TypeSystem {
        &self.decoded.types
    }

    fn class_of(&self, o: &Object) -> &'a str {
        self.types().type_name(o.type_id).unwrap_or("?")
    }

    /// The object `id` (an object of the file, main or extra), or an error naming `what`.
    fn object(&self, id: Option<u32>, what: &str) -> Result<&'a Object> {
        let id = id.ok_or_else(|| bad(format!("{what} is null")))?;
        self.by_id.get(&id).copied().ok_or_else(|| {
            bad(format!(
                "{what} refers to object {id}, which is not in the file"
            ))
        })
    }

    fn ident(&self, id: u32) -> Ident {
        Ident {
            id,
            name: self.container.ident(id).unwrap_or_default().to_string(),
        }
    }

    /// The modifier objects of a model instance's modifier list, in list order; empty when the
    /// instance has no list or the list cannot be read.
    fn listed_modifiers(&self, instance: &Object) -> Vec<&'a Object> {
        let Ok(InstanceModifiers {
            list: ObjectRef(Some(list)),
        }) = self.typed(instance, "")
        else {
            return Vec::new();
        };
        let Some(list) = self.by_id.get(&list) else {
            return Vec::new();
        };
        let Ok(list) = self.typed::<ModifierList>(list, "") else {
            return Vec::new();
        };
        list.modifiers
            .iter()
            .filter_map(|r| r.0.and_then(|id| self.by_id.get(&id)).copied())
            .collect()
    }

    /// The oven modifiers of a model instance's modifier list, in list order; empty when the
    /// instance has no list or the list cannot be read.
    fn oven_modifiers(&self, instance: &Object) -> Vec<&'a Object> {
        self.listed_modifiers(instance)
            .into_iter()
            .filter(|o| self.class_of(o) == OVEN_MODIFIER)
            .collect()
    }

    /// What a model instance's animation queue plays ([`StaticModel::animation`]).
    fn queued_animation(&self, instance: &Object) -> QueuedAnimation {
        let Ok(InstanceAnimQueue {
            queue: AnimQueueHandle {
                queue: ObjectRef(Some(id)),
            },
        }) = self.typed(instance, "")
        else {
            return QueuedAnimation::Unknown;
        };
        let Some(queue) = self.by_id.get(&id) else {
            return QueuedAnimation::Unknown;
        };
        let Ok(queue) = self.typed::<AnimQueue>(queue, "") else {
            return QueuedAnimation::Unknown;
        };
        queue
            .lists
            .last()
            .and_then(|l| l.anims.last())
            .map_or(QueuedAnimation::Nothing, |a| QueuedAnimation::Clip {
                name: self.ident(a.name).name,
                looping: a.flags & 1 != 0,
            })
    }

    /// Every modifier of a model instance's list ([`StaticModel::modifiers`]).
    fn instance_modifiers(&self, instance: &Object) -> Vec<Modifier> {
        self.listed_modifiers(instance)
            .into_iter()
            .map(|o| {
                if self.class_of(o) == OVEN_MODIFIER {
                    let pushed = self
                        .typed::<OvenModifier>(o, "")
                        .map(|oven| self.ident(oven.texture_param).name)
                        .unwrap_or_default();
                    Modifier {
                        class: OVEN_MODIFIER.to_string(),
                        target: pushed,
                        source: String::new(),
                        period: None,
                        gradient: Vec::new(),
                        graph: None,
                        value: None,
                    }
                } else {
                    Modifier::from_object(self.container, self.decoded, o.id)
                }
            })
            .collect()
    }

    /// The lightmap of a model instance: its first oven modifier and the texture it names.
    fn lightmap(&self, instance: &Object) -> Option<Lightmap> {
        let ovens = self.oven_modifiers(instance);
        let first = *ovens.first()?;
        let oven: OvenModifier = self.typed(first, "").ok()?;
        let (texture_object, texture) = match oven.texture.texture.0 {
            None => (None, Err("the lightmap texture is null".to_string())),
            Some(id) => match self.by_id.get(&id) {
                None => (
                    None,
                    Err(format!(
                        "the lightmap texture refers to object {id}, which is not stored in the file{}",
                        self.external_path(id)
                            .map(|p| format!(" (the external file `{p}`)"))
                            .unwrap_or_default()
                    )),
                ),
                Some(o) if self.class_of(o) != "CStaticTexture" => (
                    None,
                    Err(format!(
                        "the lightmap texture is object {id}, a `{}`, not a CStaticTexture",
                        self.class_of(o)
                    )),
                ),
                Some(o) => (
                    Some(id),
                    Texture::from_object(&o.value, self.types()).map_err(|e| e.to_string()),
                ),
            },
        };
        Some(Lightmap {
            modifier: first.id,
            texture_param: self.ident(oven.texture_param),
            uv_param: self.ident(oven.uv_param),
            uv_map: self.ident(oven.uv_map.id),
            texture_object,
            texture,
            other_oven_modifiers: ovens.len() - 1,
        })
    }

    fn typed<T: FromValue>(&self, o: &Object, what: &str) -> Result<T> {
        T::from_value(&o.value, self.types()).map_err(|e| {
            bad(format!(
                "{what} (object {}, `{}`): {e}",
                o.id,
                self.class_of(o)
            ))
        })
    }

    fn external_path(&self, id: u32) -> Option<&'a str> {
        let e = self
            .container
            .external_objects
            .iter()
            .find(|e| e.object_id == id)?;
        self.container
            .files
            .get(e.file_ref as usize)
            .map(|f| f.path.as_ref())
    }

    fn model_ref(&self, id: Option<u32>) -> Result<ModelRef> {
        let id = id.ok_or_else(|| bad("a model instance names no model"))?;
        if let Some(path) = self.external_path(id) {
            if !path.to_ascii_lowercase().ends_with(".mdl") {
                return Err(bad(format!("a model instance names `{path}`, not an .mdl")));
            }
            return Ok(ModelRef::External(path.to_string()));
        }
        let o = self.object(Some(id), "a model instance's model")?;
        match self.class_of(o) {
            "CModelConfiguration" => Ok(ModelRef::Embedded(id)),
            other => Err(bad(format!(
                "a model instance names object {id}, a `{other}`, not a model"
            ))),
        }
    }
}

impl World {
    /// Read a `.wld` file.
    ///
    /// # Errors
    /// [`Error::Invalid`] if the file is not a format-8 CTSEMETA container, does not have
    /// exactly one `CWorld` or more than one `CNavMesh`, a reference the reader follows is null
    /// where it must not be or names an object that is not in the file, a member it reads is
    /// missing or has the wrong shape, a static model names an external file that is not an
    /// `.mdl`, or the navigation mesh's own link data is corrupt (invariant 1/3 of
    /// `wld-navigation.md`).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ss2_meta::read_file(bytes, Self::read_bytes)
    }

    fn read_bytes(bytes: &[u8]) -> Result<Self> {
        let container = Container::parse(bytes)?;
        let decoded = container.decode_objects()?;
        Self::from_decoded(&container, &decoded)
    }

    /// [`Self::from_bytes`] of a file whose container and objects are already decoded, so that a caller
    /// that reads other things from the same file decodes it once.
    ///
    /// # Errors
    /// As [`Self::from_bytes`].
    pub fn from_decoded(container: &Container<'_>, decoded: &Decoded) -> Result<Self> {
        if container.header.format_version != 8 {
            return Err(bad(format!(
                "format version {}",
                container.header.format_version
            )));
        }
        let g = Graph::new(container, decoded)?;

        let mut roots = decoded.objects.iter().filter(|o| g.class_of(o) == "CWorld");
        let root = match (roots.next(), roots.next()) {
            (Some(root), None) => root,
            (None, _) => return Err(bad("the file has no CWorld")),
            (Some(_), Some(_)) => return Err(bad("the file has more than one CWorld")),
        };
        let root: WorldRoot = g.typed(root, "the CWorld")?;

        let mut nav_roots = decoded
            .objects
            .iter()
            .filter(|o| g.class_of(o) == "CNavMesh");
        let nav_mesh = match (nav_roots.next(), nav_roots.next()) {
            (Some(root), None) => {
                let mesh = nav_mesh(&g, root)?;
                (!mesh.nodes.is_empty()).then_some(mesh)
            }
            (None, _) => None,
            (Some(_), Some(_)) => return Err(bad("the file has more than one CNavMesh")),
        };

        // Editor names and the records themselves, by entity id, from the property records
        // (`CWorld.5`).
        let mut names: HashMap<u32, String> = HashMap::with_capacity(root.records.len());
        let mut records: HashMap<u32, &Object> = HashMap::with_capacity(root.records.len());
        for r in &root.records {
            let o = g.object(r.0, "a property record of CWorld.5")?;
            let record: Record = g.typed(o, "a property record")?;
            if let Some(entity) = record.entity.0 {
                names.insert(entity, record.name);
                records.insert(entity, o);
            }
        }

        let markers_wanted = root.entities.iter().any(|e| {
            e.0.and_then(|id| g.by_id.get(&id)).is_some_and(|o| {
                matches!(g.class_of(o), "CSpawnMarkerEntity" | "CChapterInfoEntity")
            })
        });
        let aspects = if markers_wanted {
            AspectIndex::new(&g)?
        } else {
            AspectIndex::default()
        };

        let (vis_boxes, vis_box_ids) = vis_boxes(&g)?;
        let mut world = Self {
            gravity: root.gravity.into(),
            entity_count: root.entities.len(),
            static_models: Vec::new(),
            vis_boxes,
            spawn_markers: Vec::new(),
            chapters: Vec::new(),
            first_chapter: None,
            sky: None,
            lightmap_counts: LightmapCounts::default(),
            embedded_models: Vec::new(),
            hazes: Vec::new(),
            blooms: Vec::new(),
            nav_mesh,
            crumbs: Vec::new(),
            lights: lights(&g),
            flares: Vec::new(),
            vis_effects: vis_effects(&g, &vis_box_ids),
            vis_things: vis_things(&g, &vis_box_ids),
        };
        for o in &decoded.objects {
            if g.class_of(o) != "CModelInstance" {
                continue;
            }
            let n = g.oven_modifiers(o).len();
            let c = &mut world.lightmap_counts;
            c.oven_modifiers += n;
            c.lit_instances += usize::from(n > 0);
            c.several += usize::from(n > 1);
        }
        let own_hulls = own_hulls(&g);
        // The chain's handles (entity object ids), resolved to chapter indices at the end.
        let mut first_chapter: Option<Option<u32>> = None;
        let mut chapter_ids: Vec<u32> = Vec::new();
        let mut next_ids: Vec<Option<u32>> = Vec::new();
        for e in &root.entities {
            let o = g.object(e.0, "an entity of CWorld.1")?;
            let class = g.class_of(o);
            if class == "CWorldInfoEntity" {
                if first_chapter.is_none() {
                    first_chapter = Some(
                        g.typed::<WorldInfoLink>(o, "")
                            .ok()
                            .and_then(|w| w.first_chapter.0),
                    );
                }
                continue;
            }
            if !matches!(
                class,
                "CStaticModelEntity"
                    | "CSpawnMarkerEntity"
                    | "CChapterInfoEntity"
                    | "CCubeBackgroundEntity"
                    | "CHazeEntity"
                    | "CBloomEntity"
                    | "SCrumbsEntity"
                    | "SFlareEntity"
            ) {
                continue;
            }
            if class == "CCubeBackgroundEntity" && world.sky.is_some() {
                continue;
            }
            let serial = g.typed::<Entity>(o, "an entity")?.serial;
            let name = names.get(&o.id).cloned().unwrap_or_default();
            match class {
                "CStaticModelEntity" => {
                    let record = records.get(&o.id).copied();
                    let (mut model, group) = static_model(&g, o, record, serial, name, &own_hulls)?;
                    model.vis_box = group.and_then(|id| vis_box_ids.get(&id).copied());
                    world.static_models.push(model);
                }
                "CCubeBackgroundEntity" => {
                    let record = records.get(&o.id).copied();
                    world.sky = Some(sky(&g, o, record, serial, name)?);
                }
                "CHazeEntity" => {
                    let record = records.get(&o.id).copied();
                    world.hazes.push(haze(&g, o, record, serial, name)?);
                }
                "CBloomEntity" => {
                    let record = records.get(&o.id).copied();
                    world.blooms.push(bloom(&g, o, record, serial, name)?);
                }
                "SFlareEntity" => {
                    // A flare that cannot be read is left out: it is only for show.
                    world.flares.extend(flare(&g, o, serial, &vis_box_ids).ok());
                }
                "SCrumbsEntity" => {
                    world
                        .crumbs
                        .push(crumbs(&g, o, serial, name, &vis_box_ids)?);
                }
                _ => {
                    let (rotation, translation) = aspects.placement(o.id).ok_or_else(|| {
                        bad(format!(
                            "the {class} object {} owns no aspect to place it",
                            o.id
                        ))
                    })?;
                    let marker = Marker {
                        serial,
                        name,
                        rotation,
                        translation,
                        next: None,
                    };
                    if class == "CSpawnMarkerEntity" {
                        world.spawn_markers.push(marker);
                    } else {
                        world.chapters.push(marker);
                        chapter_ids.push(o.id);
                        next_ids.push(g.typed::<ChapterLink>(o, "").ok().and_then(|c| c.next.0));
                    }
                }
            }
        }
        let chapter_index =
            |id: Option<u32>| id.and_then(|id| chapter_ids.iter().position(|c| *c == id));
        for (chapter, next) in world.chapters.iter_mut().zip(next_ids) {
            chapter.next = chapter_index(next);
        }
        world.first_chapter = chapter_index(first_chapter.flatten());

        let mut embedded: Vec<u32> = world
            .static_models
            .iter()
            .filter_map(|m| match m.model {
                ModelRef::Embedded(id) => Some(id),
                ModelRef::External(_) => None,
            })
            .collect();
        embedded.sort_unstable();
        embedded.dedup();
        world.embedded_models = embedded
            .into_iter()
            .map(|object| EmbeddedModel {
                object,
                model: Model::from_object(container, decoded, object).map_err(|e| e.to_string()),
            })
            .collect();
        Ok(world)
    }

    /// The embedded model with object id `object` ([`ModelRef::Embedded`]); `None` when no
    /// static model names it.
    pub fn embedded_model(&self, object: u32) -> Option<&EmbeddedModel> {
        self.embedded_models
            .binary_search_by_key(&object, |m| m.object)
            .ok()
            .map(|i| &self.embedded_models[i])
    }

    /// The chapter chain as indices into [`World::chapters`]: [`World::first_chapter`], then each
    /// chapter's [`Marker::next`], until a chapter has none or the chain would come back to a
    /// chapter it already holds (the engine forbids such a link). Empty without a first chapter.
    pub fn chapter_chain(&self) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut at = self.first_chapter;
        while let Some(i) = at {
            if i >= self.chapters.len() || chain.contains(&i) {
                break;
            }
            chain.push(i);
            at = self.chapters[i].next;
        }
        chain
    }
}

fn static_model(
    g: &Graph<'_>,
    o: &Object,
    record: Option<&Object>,
    serial: u32,
    name: String,
    own_hulls: &HashMap<u32, Vec<PrimitiveHull>>,
) -> Result<(StaticModel, Option<u32>)> {
    let entity: StaticModelEntity = g.typed(o, "a static model entity")?;
    let what = format!("the renderable of static model {}", o.id);
    let renderable = g.object(entity.renderable.0, &what)?;
    let aspect: Aspect = g.typed(renderable, &what)?;
    let model: ModelRenderable = g.typed(renderable, &what)?;
    let what = format!("the model instance of static model {}", o.id);
    let instance_object = g.object(model.instance.0, &what)?;
    let instance: ModelInstance = g.typed(instance_object, &what)?;
    let (rotation, translation) = aspect.world.split();
    let distances = record.and_then(|r| g.typed::<StaticModelDistances>(r, "").ok());
    // A negative value is the original's "not set".
    let own = |v: f32| (v.is_finite() && v >= 0.0).then_some(v);
    let group = g
        .typed::<Grouped>(renderable, "")
        .ok()
        .and_then(|r| r.group.0);
    let model = StaticModel {
        serial,
        name,
        model: g.model_ref(instance.model.0)?,
        rotation,
        translation,
        scale: instance.scale.into(),
        has_hull: entity.mechanism.0.is_some(),
        hulls: entity
            .mechanism
            .0
            .and_then(|m| own_hulls.get(&m))
            .cloned()
            .unwrap_or_default(),
        lightmap: g.lightmap(instance_object),
        modifiers: g.instance_modifiers(instance_object),
        configured_animation: g
            .typed::<ConfiguredAnimation>(o, "")
            .map_or_else(|_| String::new(), |c| g.ident(c.name).name),
        animation: g.queued_animation(instance_object),
        casts_shadow: record
            .and_then(|r| g.typed::<StaticModelShadow>(r, "").ok())
            .is_some_and(|s| s.setting == 1),
        cull_distance: distances.as_ref().and_then(|d| own(d.cull)),
        fade_length: distances.as_ref().and_then(|d| own(d.fade)),
        vis_box: None,
    };
    Ok((model, group))
}

/// The primitive hulls of every mechanism that has no model hull, by the mechanism's object id. A mechanism with a
/// hull that cannot be read is left out, so that its placement collides as before.
fn own_hulls(g: &Graph<'_>) -> HashMap<u32, Vec<PrimitiveHull>> {
    let mut hulls: HashMap<u32, Vec<PrimitiveHull>> = HashMap::new();
    let mut not_wanted: Vec<u32> = Vec::new();
    for o in g.decoded.objects.iter().chain(&g.decoded.extra) {
        let class = g.class_of(o);
        if !matches!(class, "CModelHull" | "CPrimitiveHull") {
            continue;
        }
        let Some(hull) = o.value.as_struct() else {
            continue;
        };
        let Some(mechanism) = g
            .types()
            .member(hull, "CHull", "9")
            .and_then(Value::as_ref_id)
        else {
            continue;
        };
        match (class, primitive_hull(g, o, hull)) {
            ("CPrimitiveHull", Some(read)) => hulls.entry(mechanism).or_default().push(read),
            _ => not_wanted.push(mechanism),
        }
    }
    for mechanism in not_wanted {
        hulls.remove(&mechanism);
    }
    hulls
}

fn primitive_hull(g: &Graph<'_>, o: &Object, hull: &Struct) -> Option<PrimitiveHull> {
    let desc = g.types().member(hull, "CPrimitiveHull", "1")?.as_struct()?;
    let shape = match g.types().member(desc, "CPrimitiveDesc", "1")? {
        Value::Enum { value, .. } => i64::from(*value),
        other => other.as_i64()?,
    };
    let shape = match shape {
        0 => HullShape::Sphere,
        1 => HullShape::Box,
        2 => HullShape::Capsule,
        3 => HullShape::Cylinder,
        _ => return None,
    };
    let size = |name: &str| {
        g.types()
            .member(desc, "CPrimitiveDesc", name)
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    let aspect: Aspect = g.typed(o, "a hull").ok()?;
    let (rotation, translation) = aspect.world.split();
    let length = rotation.length();
    (length.is_finite() && length > 1e-6 && translation.is_finite()).then_some(PrimitiveHull {
        shape,
        size: Vec3::new(
            size("2")?,
            size("3").unwrap_or(0.0),
            size("4").unwrap_or(0.0),
        ),
        rotation: rotation / length,
        translation,
    })
}

fn sky(
    g: &Graph<'_>,
    o: &Object,
    record: Option<&Object>,
    serial: u32,
    name: String,
) -> Result<Sky> {
    let entity: SkyEntity = g.typed(o, "a sky entity")?;
    let what = format!("the cube renderable of sky {}", o.id);
    let cube: CubeRenderable = g.typed(g.object(entity.cube.0, &what)?, &what)?;
    let viewer_value = match entity.viewer.0 {
        Some(id) => {
            let what = format!("the viewer renderable of sky {}", o.id);
            let viewer: ViewerRenderable = g.typed(g.object(Some(id), &what)?, &what)?;
            Some(viewer.value)
        }
        None => None,
    };
    let record: Option<SkyRecord> = record
        .map(|r| g.typed(r, &format!("the property record of sky {}", o.id)))
        .transpose()?;
    let texture = |r: &ObjectRef| r.0.and_then(|id| g.external_path(id)).map(str::to_string);
    let faces = [
        &cube.north,
        &cube.west,
        &cube.south,
        &cube.east,
        &cube.floor,
        &cube.ceiling,
    ]
    .map(texture);
    let (rotation, translation) = entity.placement.split();
    Ok(match record {
        Some(r) => Sky {
            serial,
            name,
            faces,
            texture: texture(&r.texture),
            color: r.color,
            size: r.size,
            viewer_y: r.viewer_y,
            flag_4: r.flag_4,
            flag_5: Some(r.flag_5),
            viewer_value,
            rotation,
            translation,
        },
        None => Sky {
            serial,
            name,
            faces,
            texture: None,
            color: cube.color,
            size: cube.size,
            viewer_y: entity.viewer_y,
            flag_4: cube.flag,
            flag_5: None,
            viewer_value,
            rotation,
            translation,
        },
    })
}

/// The serial of every entity whose effect renderable is in a vis group, with the group's box.
fn vis_effects(g: &Graph<'_>, vis_box_ids: &HashMap<u32, usize>) -> Vec<(u32, usize)> {
    if vis_box_ids.is_empty() {
        return Vec::new();
    }
    g.decoded
        .objects
        .iter()
        .filter(|o| g.class_of(o) == "CEffectRenderable")
        .filter_map(|o| {
            let group = g.typed::<Grouped>(o, "").ok()?.group.0?;
            let vis_box = *vis_box_ids.get(&group)?;
            let owner = g.typed::<Aspect>(o, "").ok()?.owner.0?;
            let owner = g.object(Some(owner), "an effect's owner").ok()?;
            Some((g.typed::<Entity>(owner, "").ok()?.serial, vis_box))
        })
        .collect()
}

/// The serial of every entity that is no static model (those carry their box themselves, [`StaticModel::vis_box`]) and
/// whose model renderable is in a vis group, with the group's box.
fn vis_things(g: &Graph<'_>, vis_box_ids: &HashMap<u32, usize>) -> Vec<(u32, usize)> {
    if vis_box_ids.is_empty() {
        return Vec::new();
    }
    g.decoded
        .objects
        .iter()
        .filter(|o| g.class_of(o) == "CModelRenderable")
        .filter_map(|o| {
            let group = g.typed::<Grouped>(o, "").ok()?.group.0?;
            let vis_box = *vis_box_ids.get(&group)?;
            let owner = g.typed::<Aspect>(o, "").ok()?.owner.0?;
            let owner = g.object(Some(owner), "a model's owner").ok()?;
            (g.class_of(owner) != "CStaticModelEntity").then_some(())?;
            Some((g.typed::<Entity>(owner, "").ok()?.serial, vis_box))
        })
        .collect()
}

fn flare(
    g: &Graph<'_>,
    o: &Object,
    serial: u32,
    vis_box_ids: &HashMap<u32, usize>,
) -> Result<Flare> {
    let entity: FlareEntity = g.typed(o, "a flare entity")?;
    let what = format!("the renderable of flare {}", o.id);
    let renderable = g.object(entity.renderable.0, &what)?;
    let aspect: Aspect = g.typed(renderable, &what)?;
    let r: FlareRenderable = g.typed(renderable, &what)?;
    let what = format!("the configuration of flare {}", o.id);
    let file = r.configuration.0.and_then(|id| g.external_path(id));
    let configuration = if let Some(path) = file {
        FlareSource::File(path.to_string())
    } else {
        let embedded: EmbeddedFlare = g.typed(g.object(r.configuration.0, &what)?, &what)?;
        let parts = embedded
            .parts
            .into_iter()
            .map(|p| {
                let texture = p.texture.0.and_then(|id| g.external_path(id));
                Ok(FlarePart {
                    texture: texture
                        .ok_or_else(|| bad(format!("{what} has a part without a texture")))?
                        .to_string(),
                    color: p.color,
                    offset: p.offset,
                    size: p.size,
                    aspect: p.aspect,
                    amplification: p.amplification,
                    desaturation: p.desaturation,
                    falloff: p.falloff,
                    rotation: p.rotation,
                    flags: p.flags,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        FlareSource::Embedded(parts)
    };
    let (_, translation) = aspect.world.split();
    let parent = entity
        .parent
        .0
        .filter(|&id| id != 0)
        .and_then(|_| g.object(entity.parent.0, &what).ok())
        .and_then(|o| g.typed::<Entity>(o, "a flare's parent").ok())
        .map(|e| e.serial);
    Ok(Flare {
        serial,
        parent,
        translation,
        color: r.color,
        near: r.near,
        far: r.far,
        radius: r.radius,
        glare: r.glare,
        configuration,
        vis_box: g
            .typed::<Grouped>(renderable, "")
            .ok()
            .and_then(|r| r.group.0)
            .and_then(|id| vis_box_ids.get(&id).copied()),
    })
}

fn haze(
    g: &Graph<'_>,
    o: &Object,
    record: Option<&Object>,
    serial: u32,
    name: String,
) -> Result<Haze> {
    let entity: HazeEntity = g.typed(o, "a haze entity")?;
    let what = format!("the renderable of haze {}", o.id);
    let renderable = g.object(entity.renderable.0, &what)?;
    let aspect: Aspect = g.typed(renderable, &what)?;
    let r: HazeRenderable = g.typed(renderable, &what)?;
    let record: Option<HazeRecord> = record
        .map(|rec| g.typed(rec, &format!("the property record of haze {}", o.id)))
        .transpose()?;
    let parent = g
        .typed::<HazeParent>(o, "")
        .ok()
        .and_then(|p| p.parent.0)
        .and_then(|id| g.by_id.get(&id))
        .and_then(|p| g.typed::<Entity>(p, "").ok())
        .map(|e| e.serial);
    let b = &r.bounds;
    let local_box = (Vec3::new(b.x0, b.y0, b.z0), Vec3::new(b.x1, b.y1, b.z1));
    let (rotation, translation) = aspect.world.split();
    let (color, size, fade, near, far, value_10) = match record {
        Some(rec) => (
            rec.color,
            Vec3::new(rec.x, rec.y, rec.z),
            rec.fade,
            rec.near,
            rec.far,
            rec.value_10,
        ),
        None => (
            r.color,
            local_box.1 - local_box.0,
            r.fade,
            r.near,
            r.far,
            r.value_10,
        ),
    };
    Ok(Haze {
        serial,
        name,
        color,
        size,
        fade,
        near,
        far,
        value_10,
        local_box,
        rotation,
        translation,
        parent,
    })
}

fn bloom(
    g: &Graph<'_>,
    o: &Object,
    record: Option<&Object>,
    serial: u32,
    name: String,
) -> Result<Bloom> {
    let entity: BloomEntity = g.typed(o, "a bloom entity")?;
    let what = format!("the renderable of bloom {}", o.id);
    let renderable = g.object(entity.renderable.0, &what)?;
    let aspect: Aspect = g.typed(renderable, &what)?;
    let r: BloomRenderable = g.typed(renderable, &what)?;
    let b = &r.bounds;
    let local_box = (Vec3::new(b.x0, b.y0, b.z0), Vec3::new(b.x1, b.y1, b.z1));
    let (rotation, translation) = aspect.world.split();
    let mut bloom = Bloom {
        serial,
        name,
        color: r.color,
        size: local_box.1 - local_box.0,
        fade: r.fade,
        threshold: r.threshold,
        high_pass: r.high_pass,
        strength: r.strength,
        ramp: r.ramp,
        blur: r.blur,
        balance: r.balance,
        local_box,
        rotation,
        translation,
    };
    if let Some(rec) = record {
        let what = format!("the property record of bloom {}", o.id);
        let r: BloomRecord = g.typed(rec, &what)?;
        let [threshold, ramp] = bloom_record_21(g, rec, &what)?;
        bloom.color = r.color;
        bloom.size = Vec3::new(r.x, r.y, r.z);
        bloom.fade = r.fade;
        bloom.threshold = threshold;
        bloom.high_pass = r.high_pass;
        bloom.strength = r.strength;
        bloom.ramp = ramp;
        bloom.blur = r.blur;
        bloom.balance = r.balance;
    }
    Ok(bloom)
}

/// A crumb field: the entity's renderable, its `CCrumbInstance`, the configuration, layout, target model and
/// light that names. A null configuration or layout, or a target or light that is not what it should be, is
/// left `None`/empty rather than failing the world: the field is then not drawn.
fn crumbs(
    g: &Graph<'_>,
    o: &Object,
    serial: u32,
    name: String,
    vis_box_ids: &HashMap<u32, usize>,
) -> Result<Crumbs> {
    let entity: CrumbsEntity = g.typed(o, "a crumbs entity")?;
    let what = format!("the renderable of crumbs {}", o.id);
    let object = g.object(entity.renderable.0, &what)?;
    let renderable: CrumbsRenderable = g.typed(object, &what)?;
    // The group of the crumbs' own renderable, not of the entity's editor picture.
    let vis_box = g
        .typed::<Grouped>(object, "")
        .ok()
        .and_then(|r| r.group.0)
        .and_then(|id| vis_box_ids.get(&id).copied());
    let what = format!("the crumb instance of crumbs {}", o.id);
    let i: CrumbInstance = g.typed(g.object(renderable.instance.0, &what)?, &what)?;
    let mut bags = Vec::new();
    if let Some(id) = i.config.0 {
        let what = format!("the crumb configuration of crumbs {}", o.id);
        let config: CrumbConfigRoot = g.typed(g.object(Some(id), &what)?, &what)?;
        bags = config
            .bags
            .into_iter()
            .map(|b| CrumbBag {
                value_1: b.value_1,
                density: b.density,
                kinds: b
                    .kinds
                    .into_iter()
                    .map(|k| CrumbKind {
                        weight: k.weight,
                        probability: k.probability,
                        height_offset: k.height_offset,
                        color: k.color,
                        size: (k.size.x, k.size.y),
                        gradient: k
                            .gradient
                            .keys
                            .iter()
                            .map(|f| (f.position, f.color))
                            .collect(),
                        model: k
                            .model
                            .0
                            .and_then(|id| g.external_path(id))
                            .map(str::to_string),
                    })
                    .collect(),
            })
            .collect();
    }
    let layout = match i.layout.0 {
        None => None,
        Some(id) => {
            let what = format!("the crumbs layout of crumbs {}", o.id);
            let l: CrumbsLayoutRecord = g.typed(g.object(Some(id), &what)?, &what)?;
            let b = &l.bounds;
            Some(CrumbLayout {
                min: Vec3::new(b.x0, b.y0, b.z0),
                max: Vec3::new(b.x1, b.y1, b.z1),
                width: l.width,
                height: l.height,
                tiles: (l.tiles_x, l.tiles_z),
                cells: l.cells,
            })
        }
    };
    let target = i.target.0.and_then(|id| g.by_id.get(&id)).and_then(|r| {
        let aspect: Aspect = g.typed(r, "").ok()?;
        let model: ModelRenderable = g.typed(r, "").ok()?;
        let instance: ModelInstance = g.typed(g.by_id.get(&model.instance.0?)?, "").ok()?;
        let (rotation, translation) = aspect.world.split();
        Some(CrumbTarget {
            rotation,
            translation,
            stretch: instance.scale.into(),
        })
    });
    let light = i.light.0.and_then(|id| g.by_id.get(&id)).and_then(|r| {
        let aspect: Aspect = g.typed(r, "").ok()?;
        let source: LightSource = g.typed(r, "").ok()?;
        Some(CrumbLight {
            color: source.color,
            ambient: source.ambient,
            rotation: aspect.world.split().0,
        })
    });
    Ok(Crumbs {
        serial,
        name,
        gap: i.gap,
        random_margin: i.random_margin,
        max_distance: i.max_distance,
        fade_length: i.fade_length,
        bags,
        layout,
        target,
        light,
        vis_box,
    })
}

/// Every light source of the world that can be read, in object order (T04-073).
fn lights(g: &Graph<'_>) -> Vec<Light> {
    g.decoded
        .objects
        .iter()
        .filter_map(|o| {
            let class = g.class_of(o);
            if class != "CPointLightSource" && class != "CDirectionalLightSource" {
                return None;
            }
            let aspect: Aspect = g.typed(o, "").ok()?;
            let source: LightSource = g.typed(o, "").ok()?;
            let rest: LightSourceRest = g.typed(o, "").ok()?;
            let kind = if class == "CPointLightSource" {
                let p: PointLightSource = g.typed(o, "").ok()?;
                LightKind::Point {
                    hot_spot: p.hot_spot,
                    fall_off: p.fall_off,
                    cone: p.cone,
                    soft: p.soft,
                }
            } else {
                let d: DirectionalLightSource = g.typed(o, "").ok()?;
                let b = &d.bounds;
                LightKind::Directional {
                    min: Vec3::new(b.x0, b.y0, b.z0),
                    max: Vec3::new(b.x1, b.y1, b.z1),
                    shadow: d
                        .shadow
                        .0
                        .and_then(|id| g.by_id.get(&id))
                        .and_then(|r| shadow_buffer(g, r)),
                }
            };
            let (rotation, translation) = aspect.world.split();
            Some(Light {
                color: source.color,
                ambient: source.ambient,
                dark: rest.dark,
                intensity: g
                    .typed::<LightIntensity>(o, "")
                    .map_or(1.0, |i| i.intensity),
                rotation,
                translation,
                kind,
            })
        })
        .collect()
}

/// A `CShadowBuffer` whose depths fill it; `None` for an empty or broken one.
fn shadow_buffer(g: &Graph<'_>, o: &Object) -> Option<ShadowBuffer> {
    let r: ShadowBufferRecord = g.typed(o, "").ok()?;
    let s = r.matrix.as_struct()?;
    let members = g.types().members(s.type_id)?;
    let mut matrix = [0f32; 16];
    for (i, m) in matrix.iter_mut().enumerate() {
        let name = (i + 1).to_string();
        let (_, v) = members
            .iter()
            .zip(&s.values)
            .find(|(m, _)| m.owner_name == "Matrix44f" && m.name == name)?;
        *m = f32::from_value(v, g.types()).ok()?;
    }
    let cells = r.width as usize * r.height as usize;
    (cells > 0 && r.depths.len() == cells).then_some(ShadowBuffer {
        width: r.width,
        height: r.height,
        matrix,
        depths: r.depths,
    })
}

/// The two members named `21` of a `CBloomProperties` record, in the record's member order:
/// the HDR threshold, then the colour-ramp selector (`environment.md`, T01-424). Read by
/// position, since a lookup by name only ever finds the first.
fn bloom_record_21(g: &Graph<'_>, rec: &Object, what: &str) -> Result<[f32; 2]> {
    let invalid = |detail: String| bad(format!("{what} (object {}): {detail}", rec.id));
    let s = rec
        .value
        .as_struct()
        .ok_or_else(|| invalid("not a class instance".into()))?;
    let members = g
        .types()
        .members(s.type_id)
        .ok_or_else(|| invalid("its class has no member list".into()))?;
    let values: Vec<&Value> = members
        .iter()
        .zip(&s.values)
        .filter(|(m, _)| m.owner_name == "CBloomProperties" && m.name == "21")
        .map(|(_, v)| v)
        .collect();
    let [first, second] = values.as_slice() else {
        return Err(invalid(format!(
            "{} members `CBloomProperties.21`, not 2",
            values.len()
        )));
    };
    let float = |v: &Value| {
        f32::from_value(v, g.types()).map_err(|e| invalid(format!("`CBloomProperties.21`: {e}")))
    };
    Ok([float(first)?, float(second)?])
}

/// Per entity, the aspects it owns (object order), and per aspect its parent and world placement.
#[derive(Default)]
struct AspectIndex {
    owned: HashMap<u32, Vec<u32>>,
    aspects: HashMap<u32, (Option<u32>, Option<u32>, Quat, Vec3)>,
}

impl AspectIndex {
    fn new(g: &Graph<'_>) -> Result<Self> {
        let mut index = Self::default();
        // Whether a class derives from `CAspect`, per type id.
        let mut is_aspect: HashMap<u32, bool> = HashMap::new();
        for o in &g.decoded.objects {
            let aspect_class = *is_aspect.entry(o.type_id).or_insert_with(|| {
                g.types()
                    .members(o.type_id)
                    .is_some_and(|m| m.iter().any(|m| m.owner_name == "CAspect"))
            });
            if !aspect_class {
                continue;
            }
            let a: Aspect = g.typed(o, "an aspect")?;
            let (rotation, translation) = a.world.split();
            if let Some(owner) = a.owner.0 {
                index.owned.entry(owner).or_default().push(o.id);
            }
            index
                .aspects
                .insert(o.id, (a.parent.0, a.owner.0, rotation, translation));
        }
        Ok(index)
    }

    /// The world placement of the top of the entity's aspects: the first owned aspect (in object
    /// order) whose parent is not owned by the same entity.
    fn placement(&self, entity: u32) -> Option<(Quat, Vec3)> {
        self.owned.get(&entity)?.iter().find_map(|id| {
            let (parent, _, rotation, translation) = self.aspects.get(id)?;
            let parent_owner = parent.and_then(|p| self.aspects.get(&p)).and_then(|a| a.1);
            (parent_owner != Some(entity)).then_some((*rotation, *translation))
        })
    }
}

/// The `.wld` loader: register it with `AssetManager::register_loader` to load [`World`]s. The
/// models are returned as paths; request them through the asset manager.
#[derive(Clone, Copy, Debug, Default)]
pub struct WldLoader;

impl AssetLoader for WldLoader {
    type Asset = World;

    fn extensions(&self) -> &[&str] {
        &["wld"]
    }

    fn load(&self, ctx: &mut LoadContext<'_>) -> Result<World> {
        World::from_bytes(&ctx.read()?)
    }
}

#[cfg(test)]
mod tests;
