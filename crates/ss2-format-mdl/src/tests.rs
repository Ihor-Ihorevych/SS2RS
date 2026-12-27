use std::sync::Arc;

use ss2_assets::{AssetManager, LoadState};
use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
use ss2_vfs::MemoryVfs;

use super::*;

#[test]
fn a_slot_finds_its_bone_by_name_and_never_by_number() {
    let child = |parent_bone: u32, parent_name: &str| AttachmentChild {
        name: "Barrel01".into(),
        parent_bone,
        parent_name: parent_name.into(),
        rotation: Quat::IDENTITY,
        translation: Vec3::ZERO,
        scale: Vec3::ONE,
        model: AttachedModel::None,
        hidden: false,
    };
    // An external skeleton: the bones' ids are its own, the stored number means nothing there.
    let bones = ["Butt", "Head", "R_Hand"];
    assert_eq!(child(1, "R_Hand").parent_among(bones), SlotParent::Bone(2));
    assert_eq!(child(3, "Butt").parent_among(bones), SlotParent::Bone(0));
    // No bone named at all: the model itself, skeleton or not.
    assert_eq!(child(0, "").parent_among(bones), SlotParent::Origin);
    assert_eq!(child(0, "").parent_among([]), SlotParent::Origin);
    // A bone that is not there, a model without a skeleton, another spelling, a number with no name.
    assert_eq!(child(2, "Tail").parent_among(bones), SlotParent::Missing);
    assert_eq!(child(2, "Head").parent_among([]), SlotParent::Missing);
    assert_eq!(child(2, "head").parent_among(bones), SlotParent::Missing);
    assert_eq!(child(2, "").parent_among(["", "Head"]), SlotParent::Missing);
}

#[test]
fn a_slot_stretches_what_fills_it_and_not_its_own_place() {
    let child = AttachmentChild {
        name: "Rifle".into(),
        parent_bone: 0,
        parent_name: String::new(),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        translation: Vec3::new(1.0, 2.0, 3.0),
        scale: Vec3::splat(2.5),
        model: AttachedModel::None,
        hidden: false,
    };
    let m = child.local_matrix();
    assert!(
        m.transform_point3(Vec3::ZERO)
            .abs_diff_eq(child.translation, 1e-5)
    );
    // A point one unit ahead in the held model is 2.5 units ahead of the slot, turned with it.
    let ahead = m.transform_point3(Vec3::NEG_Z);
    assert!(
        ahead.abs_diff_eq(Vec3::new(-1.5, 2.0, 3.0), 1e-5),
        "{ahead}"
    );
}

/// What a mesh instance of the synthetic model refers to.
#[derive(Clone, Copy)]
enum Inst {
    /// The embedded `CMesh` (object 2).
    Embedded,
    /// The external `.bmf` (object 7).
    External,
    /// Null.
    Null,
    /// An id that is neither an object nor external.
    Dangling,
}

/// What the surface of the embedded mesh uses as its material.
#[derive(Clone, Copy)]
enum Mat {
    /// The embedded preset (object 6).
    Embedded,
    /// None.
    None,
    /// The external `.mtr` (object 8).
    External,
    /// An embedded object that is not a preset (the index buffer, object 4).
    NotAPreset,
}

/// A synthetic mesh modifier: surface name, LOD name, platform mask, preset reference.
type ModifierSpec = (&'static str, &'static str, u32, Option<u32>);

struct Spec {
    instances: Vec<Inst>,
    /// `CResource.1` of the configuration.
    role: i32,
    /// Add a second configuration (object 9) with this `CResource.1`.
    second: Option<i32>,
    material: Mat,
    /// The modifier list (object 10) every mesh instance refers to, if any: each modifier's
    /// surface name, LOD name, platform mask and preset reference (6 the embedded preset, 8 the
    /// external `.mtr`).
    modifiers: Option<Vec<ModifierSpec>>,
}

impl Spec {
    fn new(instances: &[Inst]) -> Self {
        Self {
            instances: instances.to_vec(),
            role: 1,
            second: None,
            material: Mat::Embedded,
            modifiers: None,
        }
    }
}

fn path(code: u32, buffer: u32, offset: u32) -> Vec<u8> {
    ObjectBytes::new()
        .u32(code)
        .u32(buffer)
        .u32(offset)
        .finish()
}

fn absent() -> Vec<u8> {
    path(0, 255, 0xFFFF_FFFF)
}

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A model built from the structure of `mdl.md`, with one embedded quad mesh (`bmf.md`), one
/// embedded shader preset without configs (`mtr.md`) and two external references.
fn model_file(spec: &Spec) -> Vec<u8> {
    let mut b = MetaBuilder::new();
    let bmf = b.file_ref("Content/Test/Models/Ext.bmf", 0);
    let mtr = b.file_ref("Content/Test/Models/Ext.mtr", 0);
    b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
    b.type_block(TypeBlock::alias(1, "INDEX", 0));
    b.type_block(TypeBlock::primitive(2, "ULONG", 4, 4));
    b.type_block(TypeBlock::primitive(3, "FLOAT", 4, 4));
    b.type_block(TypeBlock::primitive(4, "UBYTE", 1, 1));
    b.type_block(TypeBlock::enumeration(5, "GfxBufferType", 4));
    b.type_block(TypeBlock::short(6, "CStaticArray<UBYTE>", 0, 6, 4));
    b.type_block(TypeBlock::class(
        7,
        "CResourceFile",
        3,
        5,
        None,
        &[("1", 1)],
    ));
    b.type_block(TypeBlock::pointer(8, "CResourceFile*", 7));
    b.type_block(TypeBlock::class(
        9,
        "CResource",
        4,
        5,
        None,
        &[("1", 1), ("2", 8)],
    ));
    b.type_block(TypeBlock::class(
        10,
        "GFXHANDLE",
        1,
        5,
        Some(9),
        &[("1", 5), ("2", 6)],
    ));
    b.type_block(TypeBlock::pointer(11, "GFXHANDLE*", 10));
    b.type_block(TypeBlock::class(
        12,
        "VBufferHolder",
        1,
        5,
        None,
        &[("1", 11)],
    ));
    b.type_block(TypeBlock::class(
        13,
        "Box3f",
        1,
        5,
        None,
        &[("1", 3), ("2", 3), ("3", 3), ("4", 3), ("5", 3), ("6", 3)],
    ));
    b.type_block(TypeBlock::class(
        14,
        "CRenderMeshElementPath",
        1,
        5,
        None,
        &[("1", 2), ("2", 2), ("3", 2)],
    ));
    b.type_block(TypeBlock::short(15, "ULONG[8]", 0, 4, 2));
    b.type_block(TypeBlock::short(16, "CRenderMeshElementPath[8]", 0, 4, 14));
    b.type_block(TypeBlock::short(17, "CStaticArray<INDEX>", 0, 6, 1));
    b.type_block(TypeBlock::class(
        18,
        "CRenderMeshSurface",
        1,
        5,
        None,
        &[
            ("2", 2),
            ("3", 2),
            ("4", 2),
            ("6", 14),
            ("7", 14),
            ("8", 14),
            ("9", 14),
            ("10", 14),
            ("11", 14),
            ("12", 15),
            ("14", 16),
            ("16", 19),
            ("18", 17),
        ],
    ));
    b.type_block(TypeBlock::pointer(19, "CResource*", 9));
    b.type_block(TypeBlock::short(
        20,
        "CStaticArray<CRenderMeshSurface>",
        0,
        6,
        18,
    ));
    b.type_block(TypeBlock::class(
        21,
        "CRenderMeshSection",
        1,
        5,
        None,
        &[("1", 20)],
    ));
    b.type_block(TypeBlock::short(
        22,
        "CStaticArray<CRenderMeshSection>",
        0,
        6,
        21,
    ));
    b.type_block(TypeBlock::class(
        23,
        "CRenderMeshLOD",
        1,
        5,
        None,
        &[("3", 13), ("5", 22), ("6", 3), ("7", 2)],
    ));
    b.type_block(TypeBlock::short(
        24,
        "CStaticArray<CRenderMeshLOD>",
        0,
        6,
        23,
    ));
    b.type_block(TypeBlock::short(
        25,
        "CStaticArray<VBufferHolder>",
        0,
        6,
        12,
    ));
    b.type_block(TypeBlock::class(
        26,
        "CRenderMesh",
        1,
        5,
        None,
        &[
            ("5", 24),
            ("12", 25),
            ("13", 25),
            ("7", 3),
            ("8", 3),
            ("9", 3),
        ],
    ));
    b.type_block(TypeBlock::pointer(27, "CRenderMesh*", 26));
    b.type_block(TypeBlock::class(
        28,
        "CMesh",
        1,
        5,
        Some(9),
        &[("1", 27), ("2", 27)],
    ));
    b.type_block(TypeBlock::class(
        29,
        "CShaderConfig",
        1,
        5,
        None,
        &[("1", 19), ("2", 19), ("3", 2)],
    ));
    b.type_block(TypeBlock::short(
        30,
        "CStaticArray<CShaderConfig>",
        0,
        6,
        29,
    ));
    b.type_block(TypeBlock::class(
        31,
        "CShaderPreset",
        1,
        5,
        Some(9),
        &[("1", 30), ("2", 19)],
    ));
    b.type_block(TypeBlock::pointer(32, "CMesh*", 28));
    b.type_block(TypeBlock::primitive(36, "IDENT", 4, 4));
    b.type_block(TypeBlock::enumeration(37, "EPlatform", 4));
    b.type_block(TypeBlock::class(
        38,
        "CMeshModifier",
        1,
        5,
        None,
        &[("1", 36), ("4", 36), ("5", 37), ("3", 19)],
    ));
    b.type_block(TypeBlock::short(
        39,
        "CStaticStackArray<CMeshModifier>",
        0,
        6,
        38,
    ));
    b.type_block(TypeBlock::class(
        40,
        "CMeshModifierList",
        1,
        5,
        None,
        &[("1", 39)],
    ));
    b.type_block(TypeBlock::pointer(41, "CMeshModifierList*", 40));
    b.type_block(TypeBlock::class(
        33,
        "CMeshInstance",
        2,
        5,
        None,
        &[("1", 32), ("2", 41)],
    ));
    b.type_block(TypeBlock::short(
        34,
        "CStaticArray<CMeshInstance>",
        0,
        6,
        33,
    ));
    b.type_block(TypeBlock::class(
        35,
        "CModelConfiguration",
        12,
        5,
        Some(9),
        &[("3", 34), ("1", 13), ("6", 3), ("7", 3), ("12", 3)],
    ));
    b.external_object(7, bmf, 1, 28);
    b.external_object(8, mtr, 1, 31);

    let list = spec.modifiers.as_ref().map(|_| 10);
    let configuration = |role: i32, instances: &[Inst]| {
        let mut o = ObjectBytes::new()
            .i32(role)
            .object_ref(Some(0))
            .array_header(b"STAR", instances.len() as u32);
        for i in instances {
            o = o.object_ref(match i {
                Inst::Embedded => Some(2),
                Inst::External => Some(7),
                Inst::Null => None,
                Inst::Dangling => Some(99),
            });
            o = o.object_ref(list);
        }
        o.f32(-1.0)
            .f32(0.0)
            .f32(-2.0)
            .f32(1.0)
            .f32(3.5)
            .f32(1.5)
            .f32(990.0)
            .f32(1000.0)
            .f32(150.0)
            .finish()
    };
    b.object(0, 7, ObjectBytes::new().i32(1).finish());
    b.object(1, 35, configuration(spec.role, &spec.instances));
    b.object(
        2,
        28,
        ObjectBytes::new()
            .i32(-1)
            .object_ref(Some(0))
            .object_ref(Some(3))
            .object_ref(None)
            .finish(),
    );
    // The render mesh: one LOD, one section, one quad surface (indices in buffer 0 of the index
    // list, positions at 0, normals at 48 and one UV set at 96 of the vertex buffer).
    let mut surface = ObjectBytes::new()
        .u32(2)
        .u32(4)
        .u32(1)
        .raw(&path(135, 0, 0))
        .raw(&path(133, 0, 0))
        .raw(&path(133, 0, 48))
        .raw(&absent())
        .raw(&absent())
        .raw(&absent());
    for slot in 0..8u32 {
        surface = surface.u32(if slot == 0 { 3 } else { 0 });
    }
    surface = surface.raw(&path(132, 0, 96));
    for _ in 1..8 {
        surface = surface.raw(&absent());
    }
    surface = surface
        .object_ref(match spec.material {
            Mat::Embedded => Some(6),
            Mat::None => None,
            Mat::External => Some(8),
            Mat::NotAPreset => Some(4),
        })
        .array_header(b"STAR", 0);
    let lod = ObjectBytes::new()
        .f32(-1.0)
        .f32(-1.0)
        .f32(-1.0)
        .f32(1.0)
        .f32(1.0)
        .f32(1.0)
        .array_header(b"STAR", 1)
        .array_header(b"STAR", 1)
        .raw(&surface.finish())
        .f32(0.0)
        .u32(0xFFFF_FFFF);
    let holder = |id: u32| ObjectBytes::new().object_ref(Some(id)).finish();
    b.object(
        3,
        26,
        ObjectBytes::new()
            .array_header(b"STAR", 1)
            .raw(&lod.finish())
            .array_header(b"STAR", 1)
            .raw(&holder(4))
            .array_header(b"STAR", 1)
            .raw(&holder(5))
            .f32(0.0)
            .f32(500.0)
            .f32(500.0)
            .finish(),
    );
    let buffer = |kind: u32, data: &[u8]| {
        ObjectBytes::new()
            .i32(-1)
            .object_ref(None)
            .u32(kind)
            .array_header(b"STAR", data.len() as u32)
            .raw(data)
            .finish()
    };
    let indices: Vec<u8> = [0u16, 1, 2, 2, 1, 3]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    let mut vertices = f32s(&[
        -1.0, 0.0, -1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 1.0,
    ]);
    vertices.extend(f32s(&[0.0, 1.0, 0.0].repeat(4)));
    vertices.extend(f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]));
    b.object(4, 10, buffer(0x5F, &indices));
    b.object(5, 10, buffer(0x1F, &vertices));
    // The preset: no configs, no physical material.
    b.object(
        6,
        31,
        ObjectBytes::new()
            .i32(-1)
            .object_ref(None)
            .array_header(b"STAR", 0)
            .object_ref(None)
            .finish(),
    );
    if let Some(modifiers) = &spec.modifiers {
        let mut o = ObjectBytes::new().array_header(b"STAR", modifiers.len() as u32);
        for (surface, lod, mask, preset) in modifiers {
            let surface = b.identifier(surface);
            let lod = b.identifier(lod);
            o = o.u32(surface).u32(lod).u32(*mask).object_ref(*preset);
        }
        b.object(10, 40, o.finish());
    }
    if let Some(role) = spec.second {
        b.object(9, 35, configuration(role, &[]));
    }
    b.build().unwrap()
}

fn read(spec: &Spec) -> Result<Model> {
    Model::from_bytes(&model_file(spec))
}

fn err(spec: &Spec) -> String {
    read(spec).unwrap_err().to_string()
}

#[test]
fn reads_the_embedded_mesh_and_its_material() {
    let model = read(&Spec::new(&[Inst::Embedded])).unwrap();
    assert_eq!(
        model.bounds,
        Aabb {
            min: [-1.0, 0.0, -2.0],
            max: [1.0, 3.5, 1.5]
        }
    );
    assert_eq!(model.distances, [990.0, 1000.0, 150.0]);
    assert_eq!(model.meshes.len(), 1);
    let MeshSource::Embedded(mesh) = model.mesh() else {
        panic!("an embedded mesh expected, got {:?}", model.mesh());
    };
    assert_eq!(mesh.lods.len(), 1);
    let surface = &mesh.lods[0].surfaces[0];
    assert_eq!(surface.indices, [0, 1, 2, 2, 1, 3]);
    assert_eq!(surface.positions[3], [1.0, 0.0, 1.0]);
    assert_eq!(surface.normals, vec![[0.0, 1.0, 0.0]; 4]);
    assert_eq!(surface.uv_sets[0][3], [1.0, 1.0]);
    assert_eq!(surface.material, MaterialRef::Embedded(6));
    assert_eq!(model.materials.len(), 1);
    assert_eq!(model.materials[0].id, 6);
    assert_eq!(model.material(6).map(|m| m.id), Some(6));
    assert_eq!(model.material_of(surface).map(|m| m.id), Some(6));
    assert!(model.material(5).is_none());
    // The preset has no configs, so no base colour texture.
    assert_eq!(model.materials[0].base_color_texture(), None);
}

#[test]
fn an_external_mesh_is_named_by_its_path() {
    let model = read(&Spec::new(&[Inst::External])).unwrap();
    assert_eq!(
        model.mesh(),
        &MeshSource::External("Content/Test/Models/Ext.bmf".into())
    );
    assert!(
        model.materials.is_empty(),
        "an external mesh's materials are in its .bmf"
    );
}

#[test]
fn mesh_instances_can_be_null_missing_or_several() {
    let null = read(&Spec::new(&[Inst::Null])).unwrap();
    assert_eq!(null.meshes, [MeshSource::None]);
    let none = read(&Spec::new(&[])).unwrap();
    assert!(none.meshes.is_empty());
    assert_eq!(none.mesh(), &MeshSource::None);
    let two = read(&Spec::new(&[Inst::External, Inst::Embedded])).unwrap();
    assert_eq!(two.meshes.len(), 2);
    assert!(matches!(two.mesh(), MeshSource::External(_)));
    assert!(matches!(two.meshes[1], MeshSource::Embedded(_)));
    assert_eq!(
        two.materials.len(),
        1,
        "materials of every embedded instance"
    );
}

#[test]
fn surfaces_without_or_with_an_external_material_add_no_preset() {
    for (material, expected) in [
        (Mat::None, MaterialRef::None),
        (
            Mat::External,
            MaterialRef::External("Content/Test/Models/Ext.mtr".into()),
        ),
    ] {
        let mut spec = Spec::new(&[Inst::Embedded]);
        spec.material = material;
        let model = read(&spec).unwrap();
        let MeshSource::Embedded(mesh) = model.mesh() else {
            panic!("an embedded mesh expected");
        };
        let surface = &mesh.lods[0].surfaces[0];
        assert_eq!(surface.material, expected);
        assert!(model.materials.is_empty());
        assert!(model.material_of(surface).is_none());
    }
}

#[test]
fn mesh_modifiers_are_read_and_matched_by_surface_lod_and_platform() {
    let mut spec = Spec::new(&[Inst::External, Inst::Embedded]);
    spec.material = Mat::None;
    spec.modifiers = Some(vec![
        ("Eyes", "", u32::MAX, Some(8)),
        ("Skin", "Rendering 1", 0xFFFF_FFFD, Some(6)),
        ("Skin", "Rendering 2", u32::MAX, Some(8)),
        ("Skin", "", u32::MAX, None),
        ("Xbox", "", 0x2, Some(8)),
    ]);
    let model = read(&spec).unwrap();
    assert_eq!(model.modifiers.len(), 2);
    let list = &model.modifiers[0];
    assert_eq!(list, &model.modifiers[1]);
    assert_eq!(list.len(), 5);
    assert_eq!(
        list[0],
        MeshModifier {
            surface: "Eyes".into(),
            lod: String::new(),
            platform_mask: u32::MAX,
            material: MaterialRef::External("Content/Test/Models/Ext.mtr".into()),
        }
    );
    assert_eq!(list[1].material, MaterialRef::Embedded(6));
    assert!(list[1].is_for_pc() && !list[4].is_for_pc());
    // The embedded preset a modifier names is read although no surface uses it.
    assert_eq!(model.materials.len(), 1);
    assert!(model.material(6).is_some());

    let pick = |surface, lod| {
        model
            .modifier_for(0, surface, lod)
            .map(|m| m.material.clone())
    };
    // An exact LOD first, else one for every LOD.
    assert_eq!(pick("Skin", "Rendering 1"), Some(MaterialRef::Embedded(6)));
    assert_eq!(
        pick("Skin", "Rendering 2"),
        Some(MaterialRef::External("Content/Test/Models/Ext.mtr".into()))
    );
    assert_eq!(pick("Skin", "Rendering 3"), Some(MaterialRef::None));
    assert_eq!(
        pick("Eyes", "Rendering 3"),
        Some(MaterialRef::External("Content/Test/Models/Ext.mtr".into()))
    );
    // Not for a PC, an unknown name, an empty name, an instance without modifiers.
    assert_eq!(pick("Xbox", ""), None);
    assert_eq!(pick("Hair", "Rendering 1"), None);
    assert_eq!(pick("", ""), None);
    assert!(model.modifier_for(5, "Skin", "").is_none());

    // Without a list, every instance has none.
    let plain = read(&Spec::new(&[Inst::Embedded])).unwrap();
    assert_eq!(plain.modifiers, [Vec::new()]);
}

/// A surface with no streams, only a name, a material and a master.
fn named_surface(name: &str, material: MaterialRef, master: Option<usize>) -> Surface {
    Surface {
        indices: Vec::new(),
        positions: Vec::new(),
        normals: Vec::new(),
        tangents: None,
        uv_sets: Vec::new(),
        uv_map_ids: Vec::new(),
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material,
        name: name.into(),
        master,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    }
}

#[test]
fn a_surface_material_comes_from_the_surface_then_a_modifier_then_its_master() {
    let mut spec = Spec::new(&[Inst::External]);
    spec.modifiers = Some(vec![
        ("Skin", "", u32::MAX, Some(8)),
        ("Hair", "", u32::MAX, None),
    ]);
    let model = read(&spec).unwrap();
    let mtr = MaterialRef::External("Content/Test/Models/Ext.mtr".into());
    let lod = Lod {
        bounds: Aabb {
            min: [0.0; 3],
            max: [0.0; 3],
        },
        switch_distance: 0.0,
        platform_mask: u32::MAX,
        name: "Rendering 1".into(),
        surfaces: vec![
            // 0: its own material wins over the modifier for its name.
            named_surface("Skin", MaterialRef::Embedded(3), None),
            // 1: no own material, the modifier for `Skin`.
            named_surface("Skin", MaterialRef::None, Some(0)),
            // 2: no own material and no modifier: its master's own.
            named_surface("Cloth", MaterialRef::None, Some(0)),
            // 3: the modifier names a null preset: the master's modifier.
            named_surface("Hair", MaterialRef::None, Some(1)),
            // 4: nothing at all, and a master without anything either.
            named_surface("Teeth", MaterialRef::None, Some(5)),
            named_surface("Gums", MaterialRef::None, None),
        ],
    };
    let got: Vec<SurfaceMaterial<'_>> =
        (0..7).map(|i| model.surface_material(0, &lod, i)).collect();
    assert_eq!(
        got,
        [
            SurfaceMaterial::Mesh(&MaterialRef::Embedded(3)),
            SurfaceMaterial::Model(&mtr),
            SurfaceMaterial::Mesh(&MaterialRef::Embedded(3)),
            SurfaceMaterial::Model(&mtr),
            SurfaceMaterial::None,
            SurfaceMaterial::None,
            SurfaceMaterial::None,
        ]
    );
    // Another instance has no modifiers: only own materials and masters.
    assert_eq!(
        model.surface_material(1, &lod, 1),
        SurfaceMaterial::Mesh(&MaterialRef::Embedded(3))
    );
}

#[test]
fn only_the_main_configuration_counts() {
    // A helper configuration (CResource.1 = −1) next to the main one is ignored.
    let mut helper = Spec::new(&[Inst::Embedded]);
    helper.second = Some(-1);
    assert_eq!(read(&helper).unwrap().meshes.len(), 1);
    // No main configuration.
    let mut no_main = Spec::new(&[Inst::Embedded]);
    no_main.role = -1;
    assert!(err(&no_main).contains("no CModelConfiguration"));
    // Two main configurations.
    let mut two = Spec::new(&[Inst::Embedded]);
    two.second = Some(1);
    assert!(err(&two).contains("more than one"));
}

#[test]
fn a_configuration_object_reads_on_its_own_whatever_its_role() {
    // As a world embeds it: any configuration object of a decoded container, the
    // `CResource.1` rule of a `.mdl` file aside.
    let mut spec = Spec::new(&[Inst::Embedded]);
    spec.role = -1;
    spec.second = Some(-1);
    let bytes = model_file(&spec);
    let container = Container::parse(&bytes).unwrap();
    let decoded = container.decode_objects().unwrap();
    let model = Model::from_object(&container, &decoded, 1).unwrap();
    assert_eq!(model, read(&Spec::new(&[Inst::Embedded])).unwrap());
    let helper = Model::from_object(&container, &decoded, 9).unwrap();
    assert!(helper.meshes.is_empty());
    // Not a configuration, or no object at all.
    let not = Model::from_object(&container, &decoded, 2).unwrap_err();
    assert!(
        not.to_string().contains("not a CModelConfiguration"),
        "{not}"
    );
    assert!(matches!(
        Model::from_object(&container, &decoded, 99),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn broken_references_are_refused() {
    assert!(err(&Spec::new(&[Inst::Dangling])).contains("object 99"));
    let mut not_a_preset = Spec::new(&[Inst::Embedded]);
    not_a_preset.material = Mat::NotAPreset;
    assert!(err(&not_a_preset).contains("not a CShaderPreset"));
    assert!(Model::from_bytes(b"junk").is_err());
    assert!(Model::from_bytes(&[]).is_err());
}

#[test]
fn nothing_panics_on_damaged_files() {
    let good = model_file(&Spec::new(&[Inst::Embedded, Inst::External]));
    for len in (0..good.len()).step_by(7) {
        let _ = Model::from_bytes(&good[..len]);
    }
    for i in (0..good.len()).step_by(3) {
        let mut bad = good.clone();
        bad[i] ^= 0xA5;
        let _ = Model::from_bytes(&bad);
    }
}

#[test]
fn the_loader_plugs_into_the_asset_manager() {
    let file = model_file(&Spec::new(&[Inst::Embedded]));
    let vfs = MemoryVfs::from_files([("models/q.mdl", file.as_slice())]).unwrap();
    let assets = AssetManager::new(Arc::new(vfs));
    assets.register_loader(MdlLoader).unwrap();
    let h = assets.load::<Model>("Models/Q.MDL").unwrap();
    assert_eq!(h.wait(), LoadState::Ready);
    assert_eq!(h.get().unwrap().materials.len(), 1);
}

/// Data-gated: every `.mdl` of the retail install reads, with the census of `mdl.md` (3,707
/// files; mesh instances: 3,517 embedded, 127 external `.bmf`, 1 null; 69 models without and 7
/// with two instances; the embedded meshes hold 4,087 LODs and 7,351 surfaces). It also measures
/// what a level loader will meet: the kinds of surface material references, how many embedded
/// presets name a base colour texture, whether those textures and the external `.bmf`/`.mtr`
/// files exist in the install, and that every external `.bmf` reads. Skips without
/// `SS2_DATA_DIR`.
#[test]
fn every_model_of_the_real_install_reads() {
    use ss2_vfs::{EntryKind, Vfs, VfsPath};
    use std::collections::{BTreeMap, BTreeSet};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let exists = |p: &str| VfsPath::new(p).is_ok_and(|p| vfs.stat(&p).is_ok());
    let mut stack = vec![VfsPath::root()];
    let mut failures = Vec::new();
    let mut files = 0usize;
    let mut instances_per_model: BTreeMap<usize, usize> = BTreeMap::new();
    let (mut embedded, mut external, mut null) = (0usize, 0usize, 0usize);
    let (mut lods, mut surfaces, mut triangles) = (0usize, 0usize, 0usize);
    let (mut mat_embedded, mut mat_external, mut mat_none) = (0usize, 0usize, 0usize);
    let (mut presets, mut with_base, mut surfaces_with_base) = (0usize, 0usize, 0usize);
    let mut base_textures = BTreeSet::new();
    let mut external_meshes = BTreeSet::new();
    let mut external_materials = BTreeSet::new();
    let mut no_base_classes: BTreeMap<String, usize> = BTreeMap::new();
    // Collision meshes of the embedded meshes (T02-042): models with one, meshes, empty ones,
    // triangles and tree references.
    let (mut col_models, mut col_meshes, mut col_empty) = (0usize, 0usize, 0usize);
    let (mut col_tris, mut col_refs) = (0usize, 0usize);
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() != Some("mdl") {
                continue;
            }
            let model = match Model::from_bytes(&vfs.read(&path).unwrap()) {
                Ok(m) => m,
                Err(e) => {
                    failures.push(format!("{}: {e}", path.as_str()));
                    continue;
                }
            };
            files += 1;
            col_models += usize::from(
                model
                    .meshes
                    .iter()
                    .any(|m| matches!(m, MeshSource::Embedded(mesh) if mesh.collision.is_some())),
            );
            *instances_per_model.entry(model.meshes.len()).or_default() += 1;
            presets += model.materials.len();
            for m in &model.materials {
                match m.base_color_texture() {
                    Some(t) => {
                        with_base += 1;
                        base_textures.insert(t.to_owned());
                    }
                    None => {
                        let class = m
                            .configs
                            .first()
                            .map_or("(no config)", |c| c.args_class.as_str());
                        *no_base_classes.entry(class.to_owned()).or_default() += 1;
                    }
                }
            }
            for source in &model.meshes {
                let mesh = match source {
                    MeshSource::Embedded(mesh) => mesh,
                    MeshSource::External(p) => {
                        external += 1;
                        external_meshes.insert(p.clone());
                        continue;
                    }
                    MeshSource::None => {
                        null += 1;
                        continue;
                    }
                };
                embedded += 1;
                if let Some(c) = &mesh.collision {
                    col_meshes += 1;
                    col_empty += usize::from(c.is_empty());
                    col_tris += c.triangle_count();
                    col_refs += c.node_triangles.len();
                }
                for lod in &mesh.lods {
                    lods += 1;
                    for s in &lod.surfaces {
                        surfaces += 1;
                        triangles += s.triangle_count();
                        match &s.material {
                            MaterialRef::Embedded(_) => {
                                mat_embedded += 1;
                                let m = model.material_of(s).expect("every embedded preset");
                                surfaces_with_base += usize::from(m.base_color_texture().is_some());
                            }
                            MaterialRef::External(p) => {
                                mat_external += 1;
                                external_materials.insert(p.clone());
                            }
                            MaterialRef::None => mat_none += 1,
                        }
                    }
                }
            }
        }
    }
    let missing_textures: Vec<_> = base_textures.iter().filter(|t| !exists(t)).collect();
    let missing_meshes: Vec<_> = external_meshes.iter().filter(|p| !exists(p)).collect();
    let missing_materials: Vec<_> = external_materials.iter().filter(|p| !exists(p)).collect();
    // Every external .bmf that exists reads, and its surfaces' material references are counted.
    let (mut ext_embedded, mut ext_external, mut ext_none) = (0usize, 0usize, 0usize);
    for p in external_meshes.iter().filter(|p| exists(p)) {
        match Mesh::from_bytes(&vfs.read(&VfsPath::new(p).unwrap()).unwrap()) {
            Ok(mesh) => {
                for s in mesh.lods.iter().flat_map(|l| &l.surfaces) {
                    match s.material {
                        MaterialRef::Embedded(_) => ext_embedded += 1,
                        MaterialRef::External(_) => ext_external += 1,
                        MaterialRef::None => ext_none += 1,
                    }
                }
            }
            Err(e) => failures.push(format!("external mesh {p}: {e}")),
        }
    }
    eprintln!(
        "{files} models; instances per model {instances_per_model:?}; mesh instances: {embedded} embedded, {external} external, {null} null; \
         embedded meshes: {lods} LODs, {surfaces} surfaces, {triangles} triangles; \
         surface materials: {mat_embedded} embedded, {mat_external} external .mtr, {mat_none} none; \
         {presets} presets, {with_base} with a base colour texture (no base colour by first config class: {no_base_classes:?}); \
         {surfaces_with_base} of {mat_embedded} embedded-material surfaces have a base colour texture; \
         {} distinct base colour textures, {} missing from the install {:?}; \
         {} distinct external meshes ({} missing {:?}), their surfaces: {ext_embedded} embedded, {ext_external} external, {ext_none} no material; \
         {} distinct external materials ({} missing {:?}); {} failures",
        base_textures.len(),
        missing_textures.len(),
        &missing_textures[..missing_textures.len().min(5)],
        external_meshes.len(),
        missing_meshes.len(),
        &missing_meshes[..missing_meshes.len().min(5)],
        external_materials.len(),
        missing_materials.len(),
        &missing_materials[..missing_materials.len().min(5)],
        failures.len()
    );
    eprintln!(
        "collision meshes: {col_models} models, {col_meshes} embedded meshes ({col_empty} empty), {col_tris} triangles, {col_refs} tree references"
    );
    assert!(
        failures.is_empty(),
        "first failures: {:?}",
        &failures[..failures.len().min(10)]
    );
    assert_eq!(
        col_models, 3023,
        "mdl.md: 3,023 models have a collision mesh"
    );
    assert_eq!(files, 3707, "mdl.md counts 3,707 models");
    assert_eq!((embedded, external, null), (3517, 127, 1), "mdl.md");
    assert_eq!(instances_per_model.get(&0), Some(&69), "mdl.md");
    assert_eq!(instances_per_model.get(&2), Some(&7), "mdl.md");
    assert_eq!((lods, surfaces), (4087, 7351), "mdl.md");
    // Measured by this test on the retail install with patches (not stated by the spec).
    assert_eq!(
        (mat_embedded, mat_external, mat_none),
        (7127, 1, 223),
        "surface material references of the embedded meshes"
    );
    assert_eq!(
        (presets, with_base),
        (7127, 6888),
        "presets with a base colour"
    );
    assert!(missing_meshes.is_empty() && missing_materials.is_empty());
}

/// The skeletons and animation sets of every `.mdl` of the install (T04-044) against the counts of `docs/re/mdl.md`:
/// skeletons 518 embedded, 70 external (60 `.skl`, 10 `.rsc`), 3,119 none; animation set instances 354 embedded,
/// 681 external `.ans`, 10 null; every embedded one readable. Kleer's embedded skeleton has 33 bones in LOD 0, with
/// names. Skips without `SS2_DATA_DIR`.
#[test]
fn every_model_skeleton_and_animation_set_reads() {
    use ss2_vfs::{EntryKind, Vfs, VfsPath};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut stack = vec![VfsPath::root()];
    let (mut sk_embedded, mut sk_skl, mut sk_rsc, mut sk_none) = (0usize, 0usize, 0usize, 0usize);
    let (mut set_embedded, mut set_ans, mut set_null) = (0usize, 0usize, 0usize);
    let mut unreadable = Vec::new();
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() != Some("mdl") {
                continue;
            }
            let Ok(model) = Model::from_bytes(&vfs.read(&path).unwrap()) else {
                continue; // `every_model_of_the_real_install_reads` reports those
            };
            match &model.skeleton {
                SkeletonSource::Embedded(_) => sk_embedded += 1,
                SkeletonSource::External(p) if p.to_ascii_lowercase().ends_with(".skl") => {
                    sk_skl += 1
                }
                SkeletonSource::External(_) => sk_rsc += 1,
                SkeletonSource::None => sk_none += 1,
                SkeletonSource::Unreadable(why) => {
                    unreadable.push(format!("{}: {why}", path.as_str()))
                }
            }
            for s in &model.anim_sets {
                match s {
                    AnimSetSource::Embedded(_) => set_embedded += 1,
                    AnimSetSource::External(p) => {
                        assert!(p.to_ascii_lowercase().ends_with(".ans"), "{p}");
                        set_ans += 1;
                    }
                    AnimSetSource::None => set_null += 1,
                    AnimSetSource::Unreadable(why) => {
                        unreadable.push(format!("{}: {why}", path.as_str()))
                    }
                }
            }
        }
    }
    eprintln!(
        "skeletons: {sk_embedded} embedded, {sk_skl} .skl, {sk_rsc} other, {sk_none} none; sets: {set_embedded} \
         embedded, {set_ans} .ans, {set_null} null; unreadable {}",
        unreadable.len()
    );
    assert!(unreadable.is_empty(), "{unreadable:#?}");
    assert_eq!((sk_embedded, sk_skl, sk_rsc, sk_none), (518, 60, 10, 3119));
    assert_eq!((set_embedded, set_ans, set_null), (354, 681, 10));

    let kleer = VfsPath::new("Content/SeriousSam2/Models/Enemies/Kleer/Kleer.mdl").unwrap();
    let model = Model::from_bytes(&vfs.read(&kleer).unwrap()).unwrap();
    let SkeletonSource::Embedded(skeleton) = &model.skeleton else {
        panic!("{:?}", model.skeleton);
    };
    let lod = &skeleton.lods()[0];
    assert_eq!(lod.bones().len(), 33);
    assert!(
        lod.bones().iter().all(|b| !b.name.is_empty()),
        "bones are named"
    );
    assert_eq!(
        model.anim_sets,
        [AnimSetSource::External(
            "Content/SeriousSam2/Models/Enemies/Kleer/Animations/Kleer.ans".to_string()
        )]
    );
    // mdl.md's test vector: three children (ids 34, 35, 36; parent bones 24, 27, 3), all with empty model slots.
    assert_eq!(model.children.len(), 3);
    assert_eq!(
        model
            .children
            .iter()
            .map(|c| c.parent_bone)
            .collect::<Vec<_>>(),
        [24, 27, 3]
    );
    assert!(
        model
            .children
            .iter()
            .all(|c| c.model == AttachedModel::None),
        "{:?}",
        model.children
    );
    for c in &model.children[..2] {
        assert!(
            c.translation.abs_diff_eq(Vec3::new(0.0, 0.0, -0.6), 1e-5),
            "{:?}",
            c.translation
        );
    }
    let third = &model.children[2];
    // mdl.md's prose rounds this to 4 decimals; it is `FRAC_1_SQRT_2`, a quarter turn about X.
    let f = std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        third
            .rotation
            .abs_diff_eq(Quat::from_xyzw(-f, 0.0, 0.0, f).normalize(), 1e-3),
        "{:?}",
        third.rotation
    );
    assert!(
        third
            .translation
            // The spec's prose rounds to three decimals; the stored value differs by under 1e-3.
            .abs_diff_eq(Vec3::new(0.0, -1.478, -1.162), 1e-3),
        "{:?}",
        third.translation
    );
}

/// Every model's attachment children (`.8`, T04-046) against `mdl.md`'s census: 1,028 children in 251 models,
/// most (720) starting hidden, 215 filled with an external model and 813 empty. Every filled one names a `.mdl`
/// that exists in the install. Skips without `SS2_DATA_DIR`.
#[test]
fn every_models_attachment_children_match_the_spec() {
    use ss2_vfs::{EntryKind, Vfs, VfsPath};
    use std::collections::BTreeSet;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let exists = |p: &str| VfsPath::new(p).is_ok_and(|p| vfs.stat(&p).is_ok());
    let mut stack = vec![VfsPath::root()];
    let mut models_with_children = 0usize;
    let mut children = 0usize;
    let (mut hidden, mut shown) = (0usize, 0usize);
    let (mut external, mut none, mut unreadable) = (0usize, 0usize, 0usize);
    let mut external_paths = BTreeSet::new();
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() != Some("mdl") {
                continue;
            }
            let Ok(model) = Model::from_bytes(&vfs.read(&path).unwrap()) else {
                continue; // `every_model_of_the_real_install_reads` reports those
            };
            if model.children.is_empty() {
                continue;
            }
            models_with_children += 1;
            children += model.children.len();
            for c in &model.children {
                *if c.hidden { &mut hidden } else { &mut shown } += 1;
                match &c.model {
                    AttachedModel::External(p) => {
                        external += 1;
                        external_paths.insert(p.clone());
                    }
                    AttachedModel::None => none += 1,
                    AttachedModel::Unreadable(_) => unreadable += 1,
                }
                assert!(
                    c.rotation.is_finite() && c.translation.is_finite(),
                    "{}: attachment `{}` is not finite",
                    path.as_str(),
                    c.name
                );
            }
        }
    }
    let missing: Vec<_> = external_paths.iter().filter(|p| !exists(p)).collect();
    eprintln!(
        "{models_with_children} models with children, {children} children ({hidden} hidden, {shown} shown); \
         model slots: {external} external ({} distinct, {} missing {:?}), {none} empty, {unreadable} unreadable",
        external_paths.len(),
        missing.len(),
        &missing[..missing.len().min(5)]
    );
    assert_eq!(
        models_with_children, 251,
        "mdl.md: 251 models have children"
    );
    assert_eq!(children, 1028, "mdl.md: 1,028 children");
    assert_eq!(
        (hidden, shown),
        (720, 308),
        "mdl.md: most slots start hidden"
    );
    assert_eq!((external, none), (215, 813), "mdl.md");
    assert_eq!(
        unreadable, 0,
        "mdl.md's data never leaves a child unreadable"
    );
    // Measured on this install, like the other missing-reference counts of `every_model_of_the_real_install_reads`:
    // a handful of attachment targets (cutscene and debris models) are not in this install; not asserted empty.
    assert!(missing.len() <= 10, "{missing:?}");
}

#[test]
fn mesh_modifiers_and_master_surfaces_give_materials_across_the_install() {
    use ss2_vfs::{EntryKind, Vfs, VfsPath};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut stack = vec![VfsPath::root()];
    let (mut models, mut lists, mut modifiers) = (0usize, 0usize, 0usize);
    let (mut mod_external, mut mod_embedded, mut mod_none) = (0usize, 0usize, 0usize);
    let (mut mod_lod_named, mut mod_not_all, mut mod_not_pc) = (0usize, 0usize, 0usize);
    let mut mod_unused = 0usize;
    // Surfaces of every LOD of every mesh instance: total, without their own material, without
    // a material after the modifiers and master links; of the external meshes alone too.
    let (mut surfaces, mut before, mut after) = (0usize, 0usize, 0usize);
    let (mut ext_surfaces, mut ext_before, mut ext_after) = (0usize, 0usize, 0usize);
    let (mut by_modifier, mut by_master, mut both) = (0usize, 0usize, 0usize);
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() != Some("mdl") {
                continue;
            }
            let Ok(model) = Model::from_bytes(&vfs.read(&path).unwrap()) else {
                continue; // every_model_of_the_real_install_reads reports these
            };
            models += 1;
            for (i, source) in model.meshes.iter().enumerate() {
                let list = &model.modifiers[i];
                lists += usize::from(!list.is_empty());
                let (mesh, external) = match source {
                    MeshSource::Embedded(mesh) => (mesh.clone(), false),
                    MeshSource::External(p) => {
                        let Some(mesh) = VfsPath::new(p)
                            .ok()
                            .and_then(|p| vfs.read(&p).ok())
                            .and_then(|b| Mesh::from_bytes(&b).ok())
                        else {
                            continue;
                        };
                        (mesh, true)
                    }
                    MeshSource::None => continue,
                };
                for m in list {
                    modifiers += 1;
                    match m.material {
                        MaterialRef::External(_) => mod_external += 1,
                        MaterialRef::Embedded(_) => mod_embedded += 1,
                        MaterialRef::None => mod_none += 1,
                    }
                    mod_lod_named += usize::from(!m.lod.is_empty());
                    mod_not_all += usize::from(m.platform_mask != u32::MAX);
                    mod_not_pc += usize::from(!m.is_for_pc());
                    mod_unused += usize::from(
                        !mesh
                            .lods
                            .iter()
                            .flat_map(|l| &l.surfaces)
                            .any(|s| s.name == m.surface),
                    );
                }
                for lod in &mesh.lods {
                    for (k, s) in lod.surfaces.iter().enumerate() {
                        let none = s.material == MaterialRef::None;
                        both += usize::from(
                            !none && model.modifier_for(i, &s.name, &lod.name).is_some(),
                        );
                        let got = model.surface_material(i, lod, k);
                        let missing = got == SurfaceMaterial::None;
                        surfaces += 1;
                        before += usize::from(none);
                        after += usize::from(missing);
                        if external {
                            ext_surfaces += 1;
                            ext_before += usize::from(none);
                            ext_after += usize::from(missing);
                        }
                        if none && !missing {
                            if matches!(got, SurfaceMaterial::Model(_))
                                && model.modifier_for(i, &s.name, &lod.name).is_some()
                            {
                                by_modifier += 1;
                            } else {
                                by_master += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    eprintln!(
        "{models} models; {lists} mesh instances with modifiers, {modifiers} modifiers \
         ({mod_external} external .mtr, {mod_embedded} embedded, {mod_none} null; {mod_lod_named} limited \
         to a LOD; {mod_not_all} not for every platform, {mod_not_pc} not for the PC; {mod_unused} name no \
         surface of their mesh); surfaces of all LODs: {surfaces}, {before} without their own material, \
         {after} without one after modifiers and masters ({by_modifier} by a modifier, {by_master} by a \
         master; {both} have their own material and a modifier too); external meshes: {ext_surfaces} surfaces, {ext_before} -> {ext_after} without a material"
    );
    assert!(lists > 0 && modifiers > 0, "the install has mesh modifiers");
    assert!(after < before, "modifiers and masters give materials");
    assert_eq!(
        ext_after, 0,
        "every surface of an external mesh gets a material"
    );
}

#[test]
fn embedded_palette_entries_name_their_bones_through_the_model_identifiers() {
    use ss2_vfs::{EntryKind, Vfs, VfsPath};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut stack = vec![VfsPath::root()];
    // Skinned surfaces with a palette, of models with an embedded mesh and skeleton: every entry
    // names a bone of skeleton LOD 0 / of some LOD / not every entry does; and of the last, how
    // many entries are bone ids of LOD 0 all the same.
    let (mut lod0, mut any_lod, mut not_all, mut by_id) = (0usize, 0usize, 0usize, 0usize);
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() != Some("mdl") {
                continue;
            }
            let bytes = vfs.read(&path).unwrap();
            let Ok(model) = Model::from_bytes(&bytes) else {
                continue;
            };
            let (SkeletonSource::Embedded(skeleton), MeshSource::Embedded(mesh)) =
                (&model.skeleton, model.mesh())
            else {
                continue;
            };
            let container = Container::parse(&bytes).unwrap();
            let names = |lod: &ss2_format_skl::SkeletonLod| -> Vec<String> {
                lod.bones().iter().map(|b| b.name.clone()).collect()
            };
            let first = skeleton.lods().first().map(names).unwrap_or_default();
            let all: Vec<String> = skeleton.lods().iter().flat_map(names).collect();
            let ids: Vec<u32> = skeleton
                .lods()
                .first()
                .map(|l| l.bones().iter().map(|b| b.id).collect())
                .unwrap_or_default();
            for s in mesh.lods.iter().flat_map(|l| &l.surfaces) {
                if s.bone_palette.is_empty() {
                    continue;
                }
                let text = |p: &i64| {
                    u32::try_from(*p)
                        .ok()
                        .and_then(|i| container.ident(i))
                        .unwrap_or_default()
                        .to_owned()
                };
                if s.bone_palette.iter().all(|p| first.contains(&text(p))) {
                    lod0 += 1;
                } else if s.bone_palette.iter().all(|p| all.contains(&text(p))) {
                    any_lod += 1;
                } else {
                    not_all += 1;
                    by_id += usize::from(
                        s.bone_palette
                            .iter()
                            .all(|p| u32::try_from(*p).is_ok_and(|p| ids.contains(&p))),
                    );
                }
            }
        }
    }
    eprintln!(
        "embedded palettes by name: {lod0} all name bones of LOD 0, {any_lod} bones of some LOD, \
         {not_all} not all ({by_id} of those are bone ids of LOD 0)"
    );
    assert!(lod0 > 0);
}
