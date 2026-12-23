//! ss2-format-mdl — a minimal `.mdl` model reader (roadmap T02-036; spec `docs/re/mdl.md`).
//!
//! A `.mdl` is a CTSEMETA file with one `CModelConfiguration`: a bounding box, three distances,
//! a list of **mesh instances** (each an embedded `CMesh`, an external `.bmf`, or null), and
//! optional skeleton, animation host, attachment children, physics, destruction and custom data.
//!
//! This reader takes what a renderer needs: the bounding box, the distances, the meshes
//! (embedded ones read by [`ss2_format_bmf::Mesh::from_object`]), the **material presets** the
//! embedded meshes' surfaces use (read by [`ss2_format_mtr::Material::from_preset`]), the
//! **skeleton** (`CModelConfiguration.2`: embedded, read by
//! [`ss2_format_skl::Skeleton::from_object`], or an external file) and the **animation sets** of
//! the animation host (`CModelConfiguration.9`, `CAnimHost.1`: embedded, read by
//! [`ss2_format_ans::AnimSet::from_object`], or external `.ans` files). A skeleton or animation
//! set that cannot be read does not fail the model ([`SkeletonSource::Unreadable`],
//! [`AnimSetSource::Unreadable`]). Each mesh instance's **mesh modifiers** (`CMeshInstance.2`,
//! [`MeshModifier`]) are read too: they give the surfaces of the mesh, by name, the material an
//! external `.bmf` does not carry ([`Model::modifier_for`]). Attachment children, physics, destruction, custom data and the
//! editor records after `EDOB` are not part of [`Model`]; [`destruction_particles`] and [`mechanism_material`] read, on
//! their own, the particle effects of the destruction configurations and the physical material of the default
//! mechanism.
//!
//! ```
//! # #[allow(dead_code)]
//! # mod fixture { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../ss2-fuzzkit/src/builders/mdl.rs")); }
//! # fn main() -> ss2_core::Result<()> {
//! // `bytes` is the content of an `.mdl` file, from the VFS or `std::fs::read`.
//! # let bytes = fixture::model_file(&fixture::Spec::new(&[fixture::Inst::Embedded]));
//! use ss2_format_mdl::{MeshSource, Model};
//! let model = Model::from_bytes(&bytes)?;
//! # assert!(matches!(model.mesh(), MeshSource::Embedded(_)));
//! match model.mesh() {
//!     MeshSource::Embedded(mesh) => {
//!         for surface in &mesh.lods[0].surfaces {
//!             let texture = model.material_of(surface).and_then(|m| m.base_color_texture());
//!             println!("{} vertices, texture {texture:?}", surface.positions.len());
//!         }
//!     }
//!     // Load the `.bmf`: its materials are in that file or in the model's mesh modifiers.
//!     MeshSource::External(bmf_path) => println!("{bmf_path}"),
//!     MeshSource::None => {}
//! }
//! # Ok(())
//! # }
//! ```

use ss2_assets::{AssetLoader, LoadContext};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_core::{Error, Result};
use ss2_format_ans::AnimSet;
use ss2_format_bmf::{Aabb, Lod, MaterialRef, Mesh, PLATFORM_PC, Surface};
use ss2_format_mtr::Material;
use ss2_format_skl::Skeleton;
use ss2_meta::{Container, Decoded, FromValue, MetaDeserialize, ObjectRef, Value};

mod effects;
pub use effects::{
    DestructionConfig, DestructionDebris, DestructionParticles, DestructionShaker,
    DestructionSound, Spread, WeightedDebris, WeightedParticles, destruction_particles,
    mechanism_material,
};

const WHAT: &str = ".mdl model";

/// The class of the model's root object.
const CONFIGURATION: &str = "CModelConfiguration";

/// Where the mesh of one mesh instance comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshSource {
    /// A `CMesh` stored inside the model (3,517 instances in the retail data, `mdl.md`). Its
    /// surfaces' [`MaterialRef::Embedded`] ids address [`Model::materials`].
    Embedded(Mesh),
    /// An external `.bmf` file, the path as listed in the model's `RFIL` (127 instances). Its
    /// surfaces' materials live in that file: read it with [`Mesh::from_bytes`].
    External(String),
    /// A null mesh reference (1 instance in the retail data).
    None,
}

/// Where a model's skeleton comes from (`CModelConfiguration.2`, `docs/re/mdl.md`).
#[derive(Clone, Debug, PartialEq)]
pub enum SkeletonSource {
    /// A `CSkeleton` stored inside the model (518 models in the retail data). Its bone names come
    /// from the model's identifier table.
    Embedded(Skeleton),
    /// An external file, the path as listed in the model's `RFIL`: a `.skl` (60 models) or a
    /// `.rsc` (10 models, not specified).
    External(String),
    /// The skeleton is stored inside the model but could not be read: why.
    Unreadable(String),
    /// No skeleton (3,119 models).
    None,
}

/// Where one animation set of a model's animation host comes from (`CAnimSetInstance.1`).
#[derive(Clone, Debug, PartialEq)]
pub enum AnimSetSource {
    /// A `CAnimSet` stored inside the model (354 instances). Its track and animation names come
    /// from the model's identifier table.
    Embedded(AnimSet),
    /// An external `.ans` file, the path as listed in the model's `RFIL` (681 instances).
    External(String),
    /// The set is stored inside the model but could not be read: why.
    Unreadable(String),
    /// A null reference (10 instances).
    None,
}

/// What an [`AttachmentChild`] slot is filled with (`CModelConfigChild.4.3`, `docs/re/mdl.md`
/// "Attachment children").
#[derive(Clone, Debug, PartialEq)]
pub enum AttachedModel {
    /// An external `.mdl` file, the path as listed in the model's `RFIL` (215 of 1,028 children
    /// in the retail data).
    External(String),
    /// The slot is empty (813 of 1,028 children, the data's majority).
    None,
    /// The slot names a model that could not be resolved: why. Never observed in the retail
    /// data, but a reader must not fail the whole model over it (reader invariant 2).
    Unreadable(String),
}

/// A named attachment slot on a bone, optionally filled with another model (flares, lights,
/// weapon attachments): `CModelConfiguration.8` lists `CModelConfigChild` objects, 1,028 of them
/// in 251 models (`docs/re/mdl.md`, "Attachment children").
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentChild {
    /// The slot's name (`.1`, an `IDENT`): game code looks a slot up by this name
    /// (`mdlFindChild`), not by position. Empty when the model's identifier table has no entry
    /// there.
    pub name: String,
    /// The parent bone as the file stores it (`.2`): an identifier of the **model's** table, 0 for "no bone". It
    /// is also the bone's id only in a skeleton stored in the model: find the bone with [`Self::parent_among`],
    /// never by this number.
    pub parent_bone: u32,
    /// The name of the parent bone: `.2` as an identifier of the model's table (empty when it has none).
    pub parent_name: String,
    /// The slot's rotation relative to the parent bone (`.3`, a `QuatVect`).
    pub rotation: Quat,
    /// The slot's translation relative to the parent bone (`.3`).
    pub translation: Vec3,
    /// The stretch of what fills the slot (`.4.1`): (1, 1, 1) when it is as its file has it.
    pub scale: Vec3,
    /// What fills the slot (`.4.3`).
    pub model: AttachedModel,
    /// Whether the slot starts hidden (`.5`): 0 shown (the class's own default), 1 hidden. Most
    /// slots start hidden in the retail data (720 of 1,028) and are shown later by game code
    /// (muzzle flashes, reveal effects); a reader should not draw a hidden child unconditionally.
    pub hidden: bool,
}

/// Where an [`AttachmentChild`] slot hangs on its model ([`AttachmentChild::parent_among`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotParent {
    /// The slot names no bone: it sits on the model's own origin.
    Origin,
    /// The index, among the names given, of the bone it sits on.
    Bone(usize),
    /// It names a bone that is not there (or the model has no skeleton): the original makes no such slot.
    Missing,
}

impl AttachmentChild {
    /// What fills the slot, relative to what the slot sits on: moved, turned, then stretched ([`Self::scale`]).
    /// The stretch carries down (T04-061): it scales the held model and the places of that model's own slots.
    #[must_use]
    pub fn local_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }

    /// The bone this slot sits on, among the bone names of the model's skeleton (LOD 0, in bone order; none for a
    /// model without a skeleton). **The one rule for every user of a slot** (T04-059): the bone is found by its
    /// **name**, compared exactly, as the original compares identifiers. The stored number is not a bone id of an
    /// external skeleton, whose ids index that file's own identifier table.
    #[must_use]
    pub fn parent_among<'a>(&self, bone_names: impl IntoIterator<Item = &'a str>) -> SlotParent {
        if self.parent_bone == 0 {
            return SlotParent::Origin;
        }
        if self.parent_name.is_empty() {
            return SlotParent::Missing;
        }
        bone_names
            .into_iter()
            .position(|name| name == self.parent_name)
            .map_or(SlotParent::Missing, SlotParent::Bone)
    }
}

/// One entry of a mesh instance's modifier list (`CMeshInstance.2` → `CMeshModifierList.1`, a
/// list of `CMeshModifier`; `docs/re/mdl.md`, "Mesh modifiers"): the material of the surfaces of
/// one name, optionally only in one LOD and on some platforms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshModifier {
    /// The name of the surfaces it applies to (`.1`, an `IDENT` of the model file), compared with
    /// [`ss2_format_bmf::Surface::name`].
    pub surface: String,
    /// The name of the LOD it is limited to (`.4`, an `IDENT`), compared with
    /// [`ss2_format_bmf::Lod::name`]; empty for every LOD.
    pub lod: String,
    /// The `EPlatform` mask (`.5`): bit 0 PC, bit 1 Xbox, as for a LOD.
    pub platform_mask: u32,
    /// The material (`.3`, a `CShaderPreset`): an external `.mtr` (the retail data's case), or a
    /// preset of the model file, whose object id addresses [`Model::materials`] like an embedded
    /// mesh's. [`MaterialRef::None`] for a null or unresolvable reference.
    pub material: MaterialRef,
}

impl MeshModifier {
    /// `true` if a PC uses this modifier (bit 0 of its platform mask).
    pub fn is_for_pc(&self) -> bool {
        self.platform_mask & PLATFORM_PC != 0
    }
}

/// Where the material of one surface of a model's mesh comes from ([`Model::surface_material`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceMaterial<'a> {
    /// A reference of the file the mesh was read from (the surface's own `.16`, or its master
    /// surface's): an [`MaterialRef::Embedded`] id is an object of that file (the `.bmf` of an
    /// external mesh, the model for an embedded one).
    Mesh(&'a MaterialRef),
    /// A mesh modifier's reference: an [`MaterialRef::Embedded`] id is an object of the model
    /// file ([`Model::material`]).
    Model(&'a MaterialRef),
    /// No material: the engine draws such a surface with its default shader.
    None,
}

/// A decoded `.mdl` file, reduced to its meshes, materials, skeleton and animation sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// The model's bounding box (`CModelConfiguration.1`).
    pub bounds: Aabb,
    /// `CModelConfiguration.6`, `.7`, `.12`: three distances. One of them scales the bounding
    /// box's half-extent into the default cull distance; which one, and the roles of the other
    /// two, are open (`mdl.md`, "The three distances").
    pub distances: [f32; 3],
    /// One entry per mesh instance (`CModelConfiguration.3`), in file order. Most models have
    /// one, 69 have none and 7 have two; how the engine uses a second instance is not specified.
    pub meshes: Vec<MeshSource>,
    /// The mesh modifiers of each mesh instance (`CMeshInstance.2`), parallel to
    /// [`Model::meshes`]; empty for an instance without a modifier list (most of them). Pick one
    /// for a surface with [`Model::modifier_for`].
    pub modifiers: Vec<Vec<MeshModifier>>,
    /// The `CShaderPreset`s that the surfaces of the embedded meshes (and the mesh modifiers that
    /// name a preset of the model file) refer to, each once, sorted
    /// by object id ([`Material::id`], the id in [`MaterialRef::Embedded`]). Look one up with
    /// [`Model::material`] or [`Model::material_of`].
    pub materials: Vec<Material>,
    /// The skeleton (`CModelConfiguration.2`).
    pub skeleton: SkeletonSource,
    /// The animation sets of the animation host, in host order (`CModelConfiguration.9` →
    /// `CAnimHost.1`); empty without a host.
    pub anim_sets: Vec<AnimSetSource>,
    /// This model's attachment children (`.8`). A child whose own shape cannot be read is left
    /// out; it never fails the model (`mdl.md`, "Attachment children").
    pub children: Vec<AttachmentChild>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CModelConfiguration")]
struct RawConfiguration {
    #[meta(name = "1")]
    bounds: RawBox,
    #[meta(name = "2", default)]
    skeleton: ObjectRef,
    #[meta(name = "3", default)]
    instances: Vec<RawInstance>,
    #[meta(name = "9", default)]
    anim_host: ObjectRef,
    #[meta(name = "6", default)]
    d6: f32,
    #[meta(name = "7", default)]
    d7: f32,
    #[meta(name = "12", default)]
    d12: f32,
}

#[derive(MetaDeserialize)]
#[meta(class = "CMeshInstance")]
struct RawInstance {
    #[meta(name = "1")]
    mesh: ObjectRef,
    #[meta(name = "2", default)]
    modifiers: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CMeshModifierList")]
struct RawModifierList {
    #[meta(name = "1", default)]
    modifiers: Vec<RawModifier>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CMeshModifier")]
struct RawModifier {
    #[meta(name = "1", default)]
    surface: u32,
    #[meta(name = "3", default)]
    material: ObjectRef,
    #[meta(name = "4", default)]
    lod: u32,
    #[meta(name = "5", default)]
    platform_mask: Platforms,
}

/// `CMeshModifier.5`, an `EPlatform` mask; all platforms when absent.
struct Platforms(u32);

impl Default for Platforms {
    fn default() -> Self {
        Self(u32::MAX)
    }
}

impl FromValue for Platforms {
    fn from_value(value: &Value, types: &ss2_meta::TypeSystem) -> Result<Self> {
        u32::from_value(value, types).map(Self)
    }
}

#[derive(MetaDeserialize)]
struct RawAnimHost {
    #[meta(owner = "CAnimHost", name = "1", default)]
    sets: Vec<RawSetInstance>,
}

#[derive(MetaDeserialize)]
struct RawSetInstance {
    #[meta(owner = "CAnimSetInstance", name = "1", default)]
    set: ObjectRef,
}

#[derive(MetaDeserialize)]
struct RawQuaternion {
    #[meta(owner = "Quaternion4f", name = "1")]
    x: f32,
    #[meta(owner = "Quaternion4f", name = "2")]
    y: f32,
    #[meta(owner = "Quaternion4f", name = "3")]
    z: f32,
    #[meta(owner = "Quaternion4f", name = "4")]
    w: f32,
}

#[derive(MetaDeserialize, Default)]
struct RawVector3f {
    #[meta(owner = "Vector3f", name = "1")]
    x: f32,
    #[meta(owner = "Vector3f", name = "2")]
    y: f32,
    #[meta(owner = "Vector3f", name = "3")]
    z: f32,
}

#[derive(MetaDeserialize)]
struct RawQuatVect {
    #[meta(owner = "QuatVect", name = "1")]
    rotation: RawQuaternion,
    #[meta(owner = "QuatVect", name = "2")]
    translation: RawVector3f,
}

#[derive(MetaDeserialize)]
struct RawModelInstance {
    #[meta(owner = "CModelInstance", name = "1", default)]
    scale: RawVector3f,
    #[meta(owner = "CModelInstance", name = "3", default)]
    model: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CModelConfigChild")]
struct RawChild {
    #[meta(name = "1")]
    slot: u32,
    #[meta(name = "2")]
    parent_bone: u32,
    #[meta(name = "3")]
    placement: RawQuatVect,
    #[meta(name = "4")]
    instance: RawModelInstance,
    #[meta(name = "5", default)]
    hidden: bool,
}

#[derive(MetaDeserialize)]
#[meta(class = "Box3f")]
struct RawBox {
    #[meta(name = "1")]
    x0: f32,
    #[meta(name = "2")]
    y0: f32,
    #[meta(name = "3")]
    z0: f32,
    #[meta(name = "4")]
    x1: f32,
    #[meta(name = "5")]
    y1: f32,
    #[meta(name = "6")]
    z1: f32,
}

fn bad(detail: impl Into<String>) -> Error {
    Error::invalid(WHAT, detail)
}

/// The path of external object `id`, if it is one.
fn external_path(container: &Container<'_>, id: u32) -> Option<String> {
    let e = container
        .external_objects
        .iter()
        .find(|e| e.object_id == id)?;
    Some(container.files.get(e.file_ref as usize)?.path.to_string())
}

static NO_MESH: MeshSource = MeshSource::None;

impl Model {
    /// Read a `.mdl` file.
    ///
    /// Follows the reader invariants of `mdl.md`: the file must hold exactly one
    /// `CModelConfiguration` whose `CResource.1` is 1 (helper configurations with −1 are
    /// ignored); every mesh reference is null, external (`EXOB`/`RFIL`) or an object of the file,
    /// and an unknown id is an error; an embedded mesh must pass the checks of `bmf.md`; every
    /// embedded material a surface names must be a readable `CShaderPreset`.
    ///
    /// # Errors
    /// [`Error::Invalid`] naming what is wrong.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ss2_meta::read_file(bytes, Self::read_bytes)
    }

    fn read_bytes(bytes: &[u8]) -> Result<Self> {
        let container = Container::parse(bytes)?;
        if container.header.format_version != 8 {
            return Err(bad(format!(
                "format version {}",
                container.header.format_version
            )));
        }
        let decoded = container.decode_objects()?;
        let config_id = Self::configuration(&decoded)?;
        Self::from_object(&container, &decoded, config_id)
    }

    /// Read the `CModelConfiguration` object `id` of an already decoded container: the same
    /// object shape as a `.mdl` file's, wherever it is stored. A world embeds 109 of them in
    /// place of an external `.mdl` (`wld-geometry.md`, "Embedded models"). External references
    /// (an external `.bmf` mesh, external materials) resolve through `container`'s file table,
    /// and [`MaterialRef::Embedded`] ids are object ids of `container`. `CResource.1` is not
    /// checked: that rule picks the main configuration of a `.mdl` file ([`Model::from_bytes`]).
    ///
    /// # Errors
    /// [`Error::NotFound`] if there is no object `id`; [`Error::Invalid`] if it is not a
    /// `CModelConfiguration` or breaks a rule of [`Model::from_bytes`].
    pub fn from_object(container: &Container<'_>, decoded: &Decoded, id: u32) -> Result<Self> {
        let object = decoded
            .object(id)
            .ok_or_else(|| Error::NotFound(format!("object {id}")))?;
        let class = decoded.types.type_name(object.type_id).unwrap_or("?");
        if class != CONFIGURATION {
            return Err(bad(format!(
                "object {id} is a `{class}`, not a {CONFIGURATION}"
            )));
        }
        let raw: RawConfiguration = decoded.typed(id)?;

        let mut meshes = Vec::with_capacity(raw.instances.len());
        for instance in &raw.instances {
            meshes.push(match instance.mesh.0 {
                None => MeshSource::None,
                Some(id) if decoded.object(id).is_some() => {
                    MeshSource::Embedded(Mesh::from_object(container, decoded, id)?)
                }
                Some(id) => MeshSource::External(external_path(container, id).ok_or_else(
                    || {
                        bad(format!(
                            "a mesh instance refers to object {id}, which is neither an object of the file nor an external reference"
                        ))
                    },
                )?),
            });
        }

        let modifiers: Vec<Vec<MeshModifier>> = raw
            .instances
            .iter()
            .map(|instance| Self::modifiers(container, decoded, instance.modifiers.0))
            .collect();

        let mut ids: Vec<u32> = meshes
            .iter()
            .filter_map(|m| match m {
                MeshSource::Embedded(mesh) => Some(mesh),
                _ => None,
            })
            .flat_map(|mesh| &mesh.lods)
            .flat_map(|lod| &lod.surfaces)
            .filter_map(|s| match s.material {
                MaterialRef::Embedded(id) => Some(id),
                _ => None,
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut materials = ids
            .iter()
            .map(|&id| Material::from_preset(container, decoded, id))
            .collect::<Result<Vec<_>>>()?;
        // A preset a modifier names inside the file joins them; one that cannot be read is left
        // out (the modifier then finds no material) rather than failing the model.
        let mut extra: Vec<u32> = modifiers
            .iter()
            .flatten()
            .filter_map(|m| match m.material {
                MaterialRef::Embedded(id) => Some(id),
                _ => None,
            })
            .filter(|id| ids.binary_search(id).is_err())
            .collect();
        extra.sort_unstable();
        extra.dedup();
        materials.extend(
            extra
                .into_iter()
                .filter_map(|id| Material::from_preset(container, decoded, id).ok()),
        );
        materials.sort_by_key(|m| m.id);

        let skeleton = match raw.skeleton.0 {
            None => SkeletonSource::None,
            Some(id) if decoded.object(id).is_some() => {
                match Skeleton::from_object(container, decoded, id) {
                    Ok(s) => SkeletonSource::Embedded(s),
                    Err(e) => SkeletonSource::Unreadable(e.to_string()),
                }
            }
            Some(id) => match external_path(container, id) {
                Some(path) => SkeletonSource::External(path),
                None => SkeletonSource::Unreadable(format!(
                    "the skeleton is object {id}, which is neither an object of the file nor an external reference"
                )),
            },
        };
        let anim_sets = Self::anim_sets(container, decoded, raw.anim_host.0);
        let children = Self::children(container, decoded, object);

        let b = &raw.bounds;
        Ok(Self {
            bounds: Aabb {
                min: [b.x0, b.y0, b.z0],
                max: [b.x1, b.y1, b.z1],
            },
            distances: [raw.d6, raw.d7, raw.d12],
            meshes,
            modifiers,
            materials,
            skeleton,
            anim_sets,
            children,
        })
    }

    /// This model's attachment children (`.8`, a `CDynamicContainer<CModelConfigChild>`: object
    /// references, each resolved against the file's main section): a reference that is not an
    /// object of the file, or whose object's own shape cannot be read, is left out of the list
    /// rather than failing [`Model::from_object`] (the retail data never has one, but a reader
    /// must not fail the model over it).
    fn children(
        container: &Container<'_>,
        decoded: &Decoded,
        object: &ss2_meta::Object,
    ) -> Vec<AttachmentChild> {
        let Some(s) = object.value.as_struct() else {
            return Vec::new();
        };
        let Some(Value::List(items)) = decoded.types.member(s, CONFIGURATION, "8") else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let Value::Ref(Some(id)) = item else {
                    return None;
                };
                let child_object = decoded.object(*id)?;
                let raw = RawChild::from_value(&child_object.value, &decoded.types).ok()?;
                let rotation = Quat::from_xyzw(
                    raw.placement.rotation.x,
                    raw.placement.rotation.y,
                    raw.placement.rotation.z,
                    raw.placement.rotation.w,
                );
                if !rotation.is_finite() || rotation.length_squared() < 1e-8 {
                    // A malformed placement: skip this child like any other unreadable one,
                    // rather than include a non-finite transform.
                    return None;
                }
                let name = container.ident(raw.slot).unwrap_or_default().to_owned();
                let model = match raw.instance.model.0 {
                    None => AttachedModel::None,
                    Some(id) if decoded.object(id).is_some() => AttachedModel::Unreadable(
                        format!(
                            "attachment `{name}`'s model is object {id}, an embedded model configuration (not read)"
                        ),
                    ),
                    Some(id) => match external_path(container, id) {
                        Some(path) => AttachedModel::External(path),
                        None => AttachedModel::Unreadable(format!(
                            "attachment `{name}`'s model is object {id}, neither an object of the file nor an external reference"
                        )),
                    },
                };
                Some(AttachmentChild {
                    name,
                    parent_bone: raw.parent_bone,
                    parent_name: container
                        .ident(raw.parent_bone)
                        .unwrap_or_default()
                        .to_owned(),
                    rotation: rotation.normalize(),
                    translation: Vec3::new(
                        raw.placement.translation.x,
                        raw.placement.translation.y,
                        raw.placement.translation.z,
                    ),
                    scale: {
                        let s = &raw.instance.scale;
                        let s = Vec3::new(s.x, s.y, s.z);
                        // Absent (all zero) or broken: as the file has it.
                        if s.is_finite() && s != Vec3::ZERO {
                            s
                        } else {
                            Vec3::ONE
                        }
                    },
                    model,
                    hidden: raw.hidden,
                })
            })
            .collect()
    }

    /// The mesh modifiers of the modifier list object `list` (none for a null reference, a
    /// reference that is not an object of the file, or a list that cannot be read: the retail data
    /// has none of the latter two, and a reader must not fail the model over them).
    fn modifiers(
        container: &Container<'_>,
        decoded: &Decoded,
        list: Option<u32>,
    ) -> Vec<MeshModifier> {
        let Some(raw) = list.and_then(|id| decoded.typed::<RawModifierList>(id).ok()) else {
            return Vec::new();
        };
        raw.modifiers
            .iter()
            .map(|m| MeshModifier {
                surface: container.ident(m.surface).unwrap_or_default().to_owned(),
                lod: container.ident(m.lod).unwrap_or_default().to_owned(),
                platform_mask: m.platform_mask.0,
                material: match m.material.0 {
                    None => MaterialRef::None,
                    Some(id) if decoded.object(id).is_some() => MaterialRef::Embedded(id),
                    Some(id) => external_path(container, id)
                        .map_or(MaterialRef::None, MaterialRef::External),
                },
            })
            .collect()
    }

    /// The animation sets of the host object `host` (none without one; a host that cannot be
    /// read gives one [`AnimSetSource::Unreadable`]).
    fn anim_sets(
        container: &Container<'_>,
        decoded: &Decoded,
        host: Option<u32>,
    ) -> Vec<AnimSetSource> {
        let Some(host) = host else {
            return Vec::new();
        };
        let raw: RawAnimHost = match decoded.typed(host) {
            Ok(raw) => raw,
            Err(e) => return vec![AnimSetSource::Unreadable(format!("animation host: {e}"))],
        };
        raw.sets
            .iter()
            .map(|instance| match instance.set.0 {
                None => AnimSetSource::None,
                Some(id) if decoded.object(id).is_some() => {
                    match AnimSet::from_object(container, decoded, id) {
                        Ok(set) => AnimSetSource::Embedded(set),
                        Err(e) => AnimSetSource::Unreadable(e.to_string()),
                    }
                }
                Some(id) => match external_path(container, id) {
                    Some(path) => AnimSetSource::External(path),
                    None => AnimSetSource::Unreadable(format!(
                        "animation set object {id} is neither an object of the file nor an external reference"
                    )),
                },
            })
            .collect()
    }

    /// The object id of the one main configuration (`CResource.1` = 1).
    fn configuration(decoded: &Decoded) -> Result<u32> {
        let mut found = None;
        for o in &decoded.objects {
            if decoded.types.type_name(o.type_id) != Some(CONFIGURATION) {
                continue;
            }
            let role = o
                .value
                .as_struct()
                .and_then(|s| decoded.types.member(s, "CResource", "1"))
                .and_then(ss2_meta::Value::as_i64)
                .ok_or_else(|| bad("a model configuration without `CResource.1`"))?;
            if role != 1 {
                continue; // a helper configuration (−1 in the retail data)
            }
            if found.replace(o.id).is_some() {
                return Err(bad("the file has more than one main CModelConfiguration"));
            }
        }
        found.ok_or_else(|| bad("the file has no CModelConfiguration with CResource.1 = 1"))
    }

    /// The first mesh instance's mesh ([`MeshSource::None`] if the model has no instance). Use
    /// [`Model::meshes`] for the rare models with two.
    pub fn mesh(&self) -> &MeshSource {
        self.meshes.first().unwrap_or(&NO_MESH)
    }

    /// The mesh modifier that gives a material to a surface named `surface` in the LOD named `lod`
    /// of mesh instance `instance` (`docs/re/mdl.md`, "Mesh modifiers"): of the modifiers of that
    /// instance that a PC uses and that name the surface, the first limited to exactly this LOD,
    /// else the first not limited to a LOD. `None` for a surface without a name, or none matching.
    pub fn modifier_for(&self, instance: usize, surface: &str, lod: &str) -> Option<&MeshModifier> {
        if surface.is_empty() {
            return None;
        }
        let candidates = || {
            self.modifiers
                .get(instance)
                .into_iter()
                .flatten()
                .filter(move |m| m.surface == surface && m.is_for_pc())
        };
        candidates()
            .find(|m| !lod.is_empty() && m.lod == lod)
            .or_else(|| candidates().find(|m| m.lod.is_empty()))
    }

    /// The material of surface `index` of `lod`, a LOD of mesh instance `instance`'s mesh, in
    /// this order (`docs/re/mdl.md`, "Mesh modifiers"; `bmf.md`, "Materials"):
    ///
    /// 1. the surface's own material (`.16`);
    /// 2. else the mesh modifier for the surface's name and the LOD's ([`Model::modifier_for`]);
    /// 3. else the same two for the surface's master surface ([`Surface::master`]), one step only.
    ///
    /// A modifier with a null preset counts as none. [`SurfaceMaterial::None`] when nothing
    /// gives one, or `index` is no surface of `lod`.
    pub fn surface_material<'a>(
        &'a self,
        instance: usize,
        lod: &'a Lod,
        index: usize,
    ) -> SurfaceMaterial<'a> {
        let own = |i: usize| -> SurfaceMaterial<'a> {
            let Some(surface) = lod.surfaces.get(i) else {
                return SurfaceMaterial::None;
            };
            if surface.material != MaterialRef::None {
                return SurfaceMaterial::Mesh(&surface.material);
            }
            match self.modifier_for(instance, &surface.name, &lod.name) {
                Some(m) if m.material != MaterialRef::None => SurfaceMaterial::Model(&m.material),
                _ => SurfaceMaterial::None,
            }
        };
        match own(index) {
            SurfaceMaterial::None => lod
                .surfaces
                .get(index)
                .and_then(|s| s.master)
                .map_or(SurfaceMaterial::None, own),
            found => found,
        }
    }

    /// The embedded material preset with object id `id`.
    pub fn material(&self, id: u32) -> Option<&Material> {
        self.materials
            .binary_search_by_key(&id, |m| m.id)
            .ok()
            .map(|i| &self.materials[i])
    }

    /// The material of a surface of one of this model's embedded meshes: `Some` for an embedded
    /// preset, `None` for a surface without a material or with an external `.mtr`
    /// ([`MaterialRef::External`]: read that file with `ss2_format_mtr::MaterialFile`).
    pub fn material_of(&self, surface: &Surface) -> Option<&Material> {
        match surface.material {
            MaterialRef::Embedded(id) => self.material(id),
            _ => None,
        }
    }
}

/// The `.mdl` loader: register it with `AssetManager::register_loader` to load [`Model`]s.
#[derive(Clone, Copy, Debug, Default)]
pub struct MdlLoader;

impl AssetLoader for MdlLoader {
    type Asset = Model;

    fn extensions(&self) -> &[&str] {
        &["mdl"]
    }

    fn load(&self, ctx: &mut LoadContext<'_>) -> Result<Model> {
        Model::from_bytes(&ctx.read()?)
    }
}

#[cfg(test)]
mod tests;
