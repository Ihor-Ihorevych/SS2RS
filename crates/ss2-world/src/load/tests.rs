//! Unit tests on synthetic files written with the testkit's CTSEMETA builder (no game data).
//!
//! The builders follow the shapes of the format crates' own test fixtures (`ss2-format-wld`,
//! `-mdl`, `-mtr`, `-tex`), reduced to what the loader needs: a world placing `Box.mdl` twice (once
//! mirrored), an embedded model and a missing model; the model with one embedded quad whose
//! surface uses an external `.mtr`; that material's base colour texture `body.tex`.

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};
use std::io::Write;
use std::sync::Mutex;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use ss2_core::crew::Crew;
use ss2_core::math::{Quat, Vec3};
use ss2_format_tex::{PixelFormat, Texture, WRAP_CLAMP, WRAP_REPEAT};
use ss2_render_api::scene_data::{AlphaMode, TexelFormat, TextureData};
use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
use ss2_vfs::{DirEntry, MemoryVfs, ReadSeek, Stat};

use super::*;
use crate::scene::LoadStage;

const WLD: &str = "Content/Test/Levels/Box/Box.wld";
const BOX_MDL: &str = "Content/Test/Models/Box.mdl";
const MISSING_MDL: &str = "Content/Test/Models/Missing.mdl";
const BOX_MTR: &str = "Content/Test/Models/Box.mtr";
const BODY_TEX: &str = "Content/Test/Textures/body.tex";
const SKY_NORTH_TEX: &str = "Content/Test/Sky/north.tex";
const SKY_UP_TEX: &str = "Content/Test/Sky/up.tex";
const SKY_MISSING_TEX: &str = "Content/Test/Sky/missing.tex";
/// The sky colour of the synthetic world (ARGB, alpha 0 as in most retail skies).
const SKY_COLOR: u32 = 0x00D9_E1F0;

/// 90 degrees about +y, as stored (x, y, z, w).
const ROT_Y90: [f32; 4] = [0.0, FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2];
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// The sky's heading in the synthetic world: 30 degrees about +y.
const SKY_TURN: f32 = 30.0;

/// A part's material and its own and second UV maps.
fn ids(drawn: &Drawn) -> (u32, Option<u32>, Option<u32>) {
    (drawn.material, drawn.uv_map, drawn.second)
}

fn quat_vect(b: ObjectBytes, rotation: [f32; 4], translation: [f32; 3]) -> ObjectBytes {
    let mut b = b;
    for v in rotation.into_iter().chain(translation) {
        b = b.f32(v);
    }
    b
}

/// The bytes of a `CAspect`: parent, local placement, world placement, owner.
fn aspect(parent: Option<u32>, world: ([f32; 4], [f32; 3]), owner: u32) -> ObjectBytes {
    let b = ObjectBytes::new().object_ref(parent);
    let b = quat_vect(b, world.0, world.1);
    let b = quat_vect(b, world.0, world.1);
    b.object_ref(Some(owner))
}

/// A world (`wld-root.md`, `wld-geometry.md`) with:
///
/// - entity 3: `Box.mdl` with a hull, world placement 90 degrees about +y at (6, 0, 0), scale
///   (2, 2, -1) (mirrored);
/// - entity 4: an embedded model, at (0, 2, 0), no hull: object 15, an empty configuration that
///   the world reader cannot read (a test can swap in a readable one);
/// - entity 7: `Box.mdl` again, no hull, at (0, 0, -5), scale 1;
/// - entity 8: `Missing.mdl` with a hull;
/// - entity 5: a spawn marker at (10, 0, 10) turned 90 degrees about +y;
/// - entity 6: a chapter info entity at (1, 2, 3).
fn world_file(with_spawn: bool) -> Vec<u8> {
    world_file_with(with_spawn, false)
}

/// [`world_file`], with `with_sky` also entity 9: a sky (no property record) whose faces are North
/// `north.tex`, West `body.tex` (the material's texture too), South a missing file, no East and
/// no Floor, Ceiling `up.tex`; colour [`SKY_COLOR`]; placed at (100, -50, 7) turned by
/// [`SKY_TURN`] stored at twice its length; size 48 and viewer height -2.5.
fn world_file_with(with_spawn: bool, with_sky: bool) -> Vec<u8> {
    world_file_full(with_spawn, with_sky, None)
}

/// [`world_file`] whose first `Box.mdl` placement (entity 3, instance 13) is lit: its modifier
/// list 100 holds an oven modifier (101) naming the world's own `CStaticTexture` 110, a 4 x 4
/// texture of format `code` with `blob` as its pixel data (`wld-lighting.md`).
fn world_file_lit(code: u32, blob: &[u8]) -> Vec<u8> {
    world_file_full(true, false, Some((code, blob)))
}

fn world_file_full(with_spawn: bool, with_sky: bool, lit: Option<(u32, &[u8])>) -> Vec<u8> {
    let mut b = MetaBuilder::new();
    let module = b.file_ref("Bin/Sam2Game.module", 0);
    let mdl = b.file_ref(BOX_MDL, 0);
    let missing = b.file_ref(MISSING_MDL, 0);
    b.external_type(100, "CEntityClass");
    b.external_type(101, "CModelConfiguration");
    b.type_block(TypeBlock::primitive(0, "ULONG", 4, 4));
    b.type_block(TypeBlock::primitive(1, "FLOAT", 4, 4));
    b.type_block(TypeBlock::primitive(2, "CString", 4, 4));
    b.type_block(TypeBlock::class(3, "CObject", 1, 5, None, &[]));
    let xyz = [("1", 1), ("2", 1), ("3", 1)];
    b.type_block(TypeBlock::class(4, "Vector3f", 1, 5, None, &xyz));
    let xyzw = [("1", 1), ("2", 1), ("3", 1), ("4", 1)];
    b.type_block(TypeBlock::class(5, "Quaternion4f", 1, 5, None, &xyzw));
    b.type_block(TypeBlock::class(
        6,
        "QuatVect",
        1,
        5,
        None,
        &[("1", 5), ("2", 4)],
    ));
    b.type_block(TypeBlock::pointer(31, "Ptr<CEntityClass>", 100));
    let entity_members = [("1", 0), ("2", 31), ("4", 0)];
    b.type_block(TypeBlock::class(
        7,
        "CEntity",
        7,
        5,
        Some(3),
        &entity_members,
    ));
    b.type_block(TypeBlock::pointer(8, "CEntity*", 7));
    b.type_block(TypeBlock::dynamic_container(
        9,
        "CDynamicContainer<CEntity>",
        7,
    ));
    b.type_block(TypeBlock::pointer(11, "CEntityProperties*", 10));
    let record_members = [("2", 8), ("3", 6), ("4", 2), ("5", 11)];
    b.type_block(TypeBlock::class(
        10,
        "CEntityProperties",
        4,
        5,
        Some(3),
        &record_members,
    ));
    b.type_block(TypeBlock::dynamic_container(
        12,
        "CDynamicContainer<CEntityProperties>",
        10,
    ));
    let world_members = [("1", 9), ("5", 12), ("10", 4), ("11", 1)];
    b.type_block(TypeBlock::class(13, "CWorld", 14, 5, None, &world_members));
    b.type_block(TypeBlock::pointer(15, "CAspect*", 14));
    let aspect_members = [("1", 15), ("4", 6), ("7", 6), ("5", 8)];
    b.type_block(TypeBlock::class(14, "CAspect", 3, 5, None, &aspect_members));
    b.type_block(TypeBlock::pointer(17, "Ptr<CModelConfiguration>", 101));
    let instance_members = [("1", 4), ("3", 17), ("4", 54)];
    b.type_block(TypeBlock::class(
        16,
        "CModelInstance",
        5,
        5,
        None,
        &instance_members,
    ));
    b.type_block(TypeBlock::pointer(18, "CModelInstance*", 16));
    b.type_block(TypeBlock::class(
        19,
        "CModelRenderable",
        3,
        5,
        Some(14),
        &[("1", 18)],
    ));
    b.type_block(TypeBlock::class(
        20,
        "CEditorPrimitiveRenderable",
        3,
        5,
        Some(14),
        &[],
    ));
    b.type_block(TypeBlock::class(21, "CModelHull", 3, 5, Some(14), &[]));
    b.type_block(TypeBlock::pointer(22, "Handle<CModelRenderable>", 19));
    b.type_block(TypeBlock::class(23, "CMechanism", 3, 5, None, &[]));
    b.type_block(TypeBlock::pointer(24, "Handle<CMechanism>", 23));
    let sm_members = [("1", 22), ("10", 24), ("6", 17)];
    b.type_block(TypeBlock::class(
        25,
        "CStaticModelEntity",
        7,
        5,
        Some(7),
        &sm_members,
    ));
    b.type_block(TypeBlock::pointer(
        26,
        "Handle<CEditorPrimitiveRenderable>",
        20,
    ));
    let marker_members = [("1", 26), ("2", 26)];
    b.type_block(TypeBlock::class(
        27,
        "CSpawnMarkerEntity",
        7,
        5,
        Some(7),
        &marker_members,
    ));
    b.type_block(TypeBlock::class(
        28,
        "CChapterInfoEntity",
        7,
        5,
        Some(7),
        &[],
    ));
    b.type_block(TypeBlock::class(
        29,
        "CStaticModelProperties",
        4,
        5,
        Some(10),
        &[],
    ));
    b.type_block(TypeBlock::class(
        30,
        "CSpawnMarkerProperties",
        4,
        5,
        Some(10),
        &[],
    ));
    b.type_block(TypeBlock::class(
        32,
        "CChapterInfoProperties",
        4,
        5,
        Some(10),
        &[],
    ));
    b.type_block(TypeBlock::class(33, "CModelConfiguration", 3, 5, None, &[]));
    // The lightmap classes (`wld-lighting.md`; the texture as in `tex.md`).
    b.type_block(TypeBlock::primitive(49, "IDENT", 4, 4));
    b.type_block(TypeBlock::class(53, "CShaderModifier", 1, 5, Some(3), &[]));
    b.type_block(TypeBlock::dynamic_container(
        55,
        "CDynamicContainer<CShaderModifier>",
        53,
    ));
    b.type_block(TypeBlock::class(
        56,
        "CShaderModifierList",
        1,
        5,
        None,
        &[("1", 55)],
    ));
    b.type_block(TypeBlock::pointer(54, "CShaderModifierList*", 56));
    b.type_block(TypeBlock::pointer(57, "Ptr<CTexture>", 71));
    b.type_block(TypeBlock::class(
        58,
        "CShaderArgValTexture",
        1,
        5,
        None,
        &[("1", 57)],
    ));
    b.type_block(TypeBlock::class(
        59,
        "CShaderArgValUVMap",
        1,
        5,
        None,
        &[("1", 49)],
    ));
    b.type_block(TypeBlock::class(
        60,
        "CTextureOvenShaderModifier",
        4,
        5,
        Some(53),
        &[("4", 58), ("1", 49), ("3", 59), ("2", 49)],
    ));
    b.type_block(TypeBlock::primitive(62, "SLONG", 4, 4));
    b.type_block(TypeBlock::primitive(63, "UBYTE", 1, 1));
    b.type_block(TypeBlock::enumeration(64, "TexFlags", 4));
    b.type_block(TypeBlock::enumeration(65, "TexFormat", 4));
    b.type_block(TypeBlock::enumeration(66, "GfxTexWrap", 4));
    b.type_block(TypeBlock::short(67, "CStaticArray<UBYTE>", 0, 6, 63));
    b.type_block(TypeBlock::class(
        69,
        "CBaseTexture",
        8,
        5,
        None,
        &[
            ("1", 62),
            ("2", 62),
            ("4", 64),
            ("6", 65),
            ("18", 67),
            ("9", 66),
            ("10", 66),
            ("14", 0),
        ],
    ));
    b.type_block(TypeBlock::class(71, "CStaticTexture", 1, 5, Some(69), &[]));
    b.external_object(50, module, 10, 100);
    b.external_object(51, mdl, 1, 101);
    b.external_object(52, missing, 1, 101);
    // The sky classes (`environment-schema.md`).
    b.external_type(102, "CStaticTexture");
    b.type_block(TypeBlock::alias(40, "COLOR", 0));
    b.type_block(TypeBlock::alias(41, "BOOL", 0));
    b.type_block(TypeBlock::pointer(42, "Ptr<CTexture>", 102));
    let faces: Vec<(&str, u32)> = ["10", "11", "12", "13", "14", "15"]
        .into_iter()
        .map(|m| (m, 42))
        .collect();
    let cube_members: Vec<(&str, u32)> = [("1", 1), ("2", 1), ("3", 40)]
        .into_iter()
        .chain(faces)
        .collect();
    b.type_block(TypeBlock::class(
        43,
        "CCubeRenderable",
        3,
        5,
        Some(14),
        &cube_members,
    ));
    b.type_block(TypeBlock::pointer(44, "CCubeRenderable*", 43));
    b.type_block(TypeBlock::class(
        45,
        "CSimpleBackgroundViewerRenderable",
        1,
        5,
        Some(14),
        &[("1", 1)],
    ));
    b.type_block(TypeBlock::pointer(
        46,
        "CSimpleBackgroundViewerRenderable*",
        45,
    ));
    b.type_block(TypeBlock::class(
        47,
        "CCubeBackgroundEntity",
        5,
        5,
        Some(7),
        &[
            ("1", 44),
            ("3", 46),
            ("en_qvPlacement", 6),
            ("en_fSize", 1),
            ("en_fViewerY", 1),
            ("en_bActive", 41),
        ],
    ));
    for (id, path) in [
        (70, SKY_NORTH_TEX),
        (71, BODY_TEX),
        (72, SKY_MISSING_TEX),
        (74, SKY_UP_TEX),
    ] {
        let file = b.file_ref(path, 0);
        b.external_object(id, file, 1, 102);
    }

    let mut entities = vec![3, 4, 7, 8, 6];
    if with_spawn {
        entities.insert(4, 5);
    }
    if with_sky {
        entities.push(9);
    }
    b.object(
        1,
        13,
        ObjectBytes::new()
            .dynamic_container(&entities)
            .dynamic_container(&[60])
            .f32(0.0)
            .f32(-30.0)
            .f32(0.0)
            .f32(0.5)
            .finish(),
    );
    let entity = |serial: u32| {
        ObjectBytes::new()
            .u32(serial)
            .object_ref(Some(50))
            .u32(serial)
    };
    let static_model = |b: &mut MetaBuilder,
                        id: u32,
                        serial: u32,
                        ids: (u32, Option<u32>, u32), // renderable, mechanism, instance
                        model: u32,
                        world: ([f32; 4], [f32; 3]),
                        scale: [f32; 3]| {
        let (renderable, mechanism, instance) = ids;
        b.object(
            id,
            25,
            entity(serial)
                .object_ref(Some(renderable))
                .object_ref(mechanism)
                .object_ref(Some(model))
                .finish(),
        );
        b.object(
            renderable,
            19,
            aspect(None, world, id).object_ref(Some(instance)).finish(),
        );
        if let Some(m) = mechanism {
            b.object(m, 23, Vec::new());
        }
        let list = (lit.is_some() && instance == 13).then_some(100);
        b.object(
            instance,
            16,
            ObjectBytes::new()
                .f32(scale[0])
                .f32(scale[1])
                .f32(scale[2])
                .object_ref(Some(model))
                .object_ref(list)
                .finish(),
        );
    };
    if let Some((code, blob)) = lit {
        b.object(
            100,
            56,
            ObjectBytes::new().dynamic_container(&[101]).finish(),
        );
        b.object(
            101,
            60,
            ObjectBytes::new()
                .object_ref(Some(110))
                .u32(0)
                .u32(0)
                .u32(0)
                .finish(),
        );
        b.object(
            110,
            71,
            ObjectBytes::new()
                .i32(4)
                .i32(4)
                .u32(0x71)
                .u32(code)
                .array_header(b"STAR", blob.len() as u32)
                .raw(blob)
                .u32(0x51)
                .u32(0x51)
                .u32(0)
                .finish(),
        );
    }
    static_model(
        &mut b,
        3,
        1,
        (10, Some(11), 13),
        51,
        (ROT_Y90, [6.0, 0.0, 0.0]),
        [2.0, 2.0, -1.0],
    );
    static_model(
        &mut b,
        4,
        2,
        (14, None, 16),
        15,
        (IDENTITY, [0.0, 2.0, 0.0]),
        [1.0; 3],
    );
    b.object(15, 33, Vec::new());
    static_model(
        &mut b,
        7,
        5,
        (20, None, 21),
        51,
        (IDENTITY, [0.0, 0.0, -5.0]),
        [1.0; 3],
    );
    static_model(
        &mut b,
        8,
        6,
        (22, Some(23), 24),
        52,
        (IDENTITY, [0.0; 3]),
        [1.0; 3],
    );
    // The markers, each placed by one editor renderable.
    if with_spawn {
        b.object(
            5,
            27,
            entity(3).object_ref(Some(17)).object_ref(None).finish(),
        );
        b.object(
            17,
            20,
            aspect(None, (ROT_Y90, [10.0, 0.0, 10.0]), 5).finish(),
        );
    }
    b.object(6, 28, entity(4).finish());
    b.object(
        19,
        20,
        aspect(None, (IDENTITY, [1.0, 2.0, 3.0]), 6).finish(),
    );
    if with_sky {
        b.object(
            9,
            47,
            quat_vect(
                entity(7).object_ref(Some(40)).object_ref(None),
                (Quat::from_rotation_y(SKY_TURN.to_radians()) * 2.0).to_array(),
                [100.0, -50.0, 7.0],
            )
            .f32(48.0)
            .f32(-2.5)
            .u32(1)
            .finish(),
        );
        let mut cube = aspect(None, (IDENTITY, [0.0; 3]), 9)
            .f32(48.0)
            .f32(1.0)
            .u32(SKY_COLOR);
        for face in [Some(70), Some(71), Some(72), None, None, Some(74)] {
            cube = cube.object_ref(face);
        }
        b.object(40, 43, cube.finish());
    }

    // One property record, in the extra section.
    let r = ObjectBytes::new().u32(60).u32(29).object_ref(Some(3));
    let record = quat_vect(r, IDENTITY, [0.0; 3])
        .cstring("Column")
        .object_ref(None)
        .finish();
    b.edty_pair(60, 29);
    b.after_edob(1, &record);
    b.build().unwrap()
}

fn element_path(code: u32, buffer: u32, offset: u32) -> Vec<u8> {
    ObjectBytes::new()
        .u32(code)
        .u32(buffer)
        .u32(offset)
        .finish()
}

fn absent() -> Vec<u8> {
    element_path(0, 255, 0xFFFF_FFFF)
}

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A model (`mdl.md`) with one embedded mesh (`bmf.md`): one LOD for every platform, one quad
/// surface (y = 0, from -1 to 1 in x and z) whose material is the external `Box.mtr`.
fn model_file() -> Vec<u8> {
    model_file_with(false)
}

/// [`model_file`], with `collision` a collision mesh (`bmf.md`, "Collision mesh") on the render
/// vertices that holds only the quad's first triangle, so a test can tell it from the render LOD.
fn model_file_with(collision: bool) -> Vec<u8> {
    let mut b = MetaBuilder::new();
    let mtr = b.file_ref(BOX_MTR, 0);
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
    let box_members = [("1", 3), ("2", 3), ("3", 3), ("4", 3), ("5", 3), ("6", 3)];
    b.type_block(TypeBlock::class(13, "Box3f", 1, 5, None, &box_members));
    let path_members = [("1", 2), ("2", 2), ("3", 2)];
    b.type_block(TypeBlock::class(
        14,
        "CRenderMeshElementPath",
        1,
        5,
        None,
        &path_members,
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
    let lod_members = [("3", 13), ("5", 22), ("6", 3), ("7", 2)];
    b.type_block(TypeBlock::class(
        23,
        "CRenderMeshLOD",
        1,
        5,
        None,
        &lod_members,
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
    let render_members = [
        ("5", 24),
        ("12", 25),
        ("13", 25),
        ("7", 3),
        ("8", 3),
        ("9", 3),
    ];
    b.type_block(TypeBlock::class(
        26,
        "CRenderMesh",
        1,
        5,
        None,
        &render_members,
    ));
    b.type_block(TypeBlock::pointer(27, "CRenderMesh*", 26));
    b.type_block(TypeBlock::class(
        28,
        "CMesh",
        1,
        5,
        Some(9),
        &[("1", 27), ("2", 48)],
    ));
    collision_types(&mut b);
    let config_members = [("1", 19), ("2", 19), ("3", 2)];
    b.type_block(TypeBlock::class(
        29,
        "CShaderConfig",
        1,
        5,
        None,
        &config_members,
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
    b.type_block(TypeBlock::class(
        33,
        "CMeshInstance",
        2,
        5,
        None,
        &[("1", 32)],
    ));
    b.type_block(TypeBlock::short(
        34,
        "CStaticArray<CMeshInstance>",
        0,
        6,
        33,
    ));
    let config = [("3", 34), ("1", 13), ("6", 3), ("7", 3), ("12", 3)];
    b.type_block(TypeBlock::class(
        35,
        "CModelConfiguration",
        12,
        5,
        Some(9),
        &config,
    ));
    b.external_object(8, mtr, 1, 31);

    b.object(0, 7, ObjectBytes::new().i32(1).finish());
    b.object(
        1,
        35,
        ObjectBytes::new()
            .i32(1)
            .object_ref(Some(0))
            .array_header(b"STAR", 1)
            .object_ref(Some(2))
            .f32(-1.0)
            .f32(0.0)
            .f32(-1.0)
            .f32(1.0)
            .f32(0.0)
            .f32(1.0)
            .f32(990.0)
            .f32(1000.0)
            .f32(150.0)
            .finish(),
    );
    b.object(
        2,
        28,
        ObjectBytes::new()
            .i32(-1)
            .object_ref(Some(0))
            .object_ref(Some(3))
            .object_ref(collision.then_some(9))
            .finish(),
    );
    if collision {
        b.object(9, 47, collision_object());
    }
    // Indices at 0 of the index buffer; positions at 0, normals at 48 and UVs (map id 3) at 96 of
    // the vertex buffer.
    let mut surface = ObjectBytes::new()
        .u32(2)
        .u32(4)
        .u32(1)
        .raw(&element_path(135, 0, 0))
        .raw(&element_path(133, 0, 0))
        .raw(&element_path(133, 0, 48))
        .raw(&absent())
        .raw(&absent())
        .raw(&absent());
    for slot in 0..8u32 {
        surface = surface.u32(if slot == 0 { 3 } else { 0 });
    }
    surface = surface.raw(&element_path(132, 0, 96));
    for _ in 1..8 {
        surface = surface.raw(&absent());
    }
    surface = surface.object_ref(Some(8)).array_header(b"STAR", 0);
    let lod = ObjectBytes::new()
        .f32(-1.0)
        .f32(0.0)
        .f32(-1.0)
        .f32(1.0)
        .f32(0.0)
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
    let indices: Vec<u8> = [0u16, 2, 1, 1, 2, 3]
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
    b.build().unwrap()
}

/// The types of a `CCollisionMesh` (`bmf.md`), ids 36 to 48, in the member order of the files.
fn collision_types(b: &mut MetaBuilder) {
    b.type_block(TypeBlock::primitive(36, "UWORD", 2, 2));
    b.type_block(TypeBlock::short(37, "CStaticArray<UWORD>", 0, 6, 36));
    b.type_block(TypeBlock::short(38, "CStaticArray<ULONG>", 0, 6, 2));
    b.type_block(TypeBlock::alias(39, "BOOL", 0));
    b.type_block(TypeBlock::class(
        40,
        "CCollisionMeshSurface",
        3,
        5,
        None,
        &[("4", 39), ("5", 19)],
    ));
    b.type_block(TypeBlock::short(
        41,
        "CStaticArray<CCollisionMeshSurface>",
        0,
        6,
        40,
    ));
    b.type_block(TypeBlock::short(42, "CStaticStackArray<UBYTE>", 0, 7, 4));
    let node = [("1", 36), ("2", 36), ("3", 36), ("4", 36)];
    b.type_block(TypeBlock::class(
        43,
        "CCollisionMeshNode",
        1,
        5,
        None,
        &node,
    ));
    b.type_block(TypeBlock::short(
        44,
        "CStaticArray<CCollisionMeshNode>",
        0,
        6,
        43,
    ));
    let xyz = [("1", 3), ("2", 3), ("3", 3)];
    b.type_block(TypeBlock::class(45, "Vector3f", 1, 5, None, &xyz));
    b.type_block(TypeBlock::short(46, "CStaticArray<Vector3f>", 0, 6, 45));
    let members = [
        ("12", 46),
        ("13", 37),
        ("14", 38),
        ("9", 6),
        ("11", 41),
        ("26", 42),
        ("16", 44),
        ("17", 17),
        ("18", 13),
        ("19", 39),
        ("20", 4),
        ("21", 2),
        ("23", 2),
        ("22", 1),
    ];
    b.type_block(TypeBlock::class(
        47,
        "CCollisionMesh",
        18,
        5,
        None,
        &members,
    ));
    b.type_block(TypeBlock::pointer(48, "CCollisionMesh*", 47));
}

/// One triangle (0, 2, 1) on the model's four render vertices (positions at 0, normals at 48 of
/// vertex buffer 0), one surface, one leaf holding the triangle.
fn collision_object() -> Vec<u8> {
    let mut o = ObjectBytes::new()
        .array_header(b"STAR", 0)
        .array_header(b"STAR", 3);
    for i in [0u16, 2, 1] {
        o = o.u16(i);
    }
    o = o
        .array_header(b"STAR", 0)
        .array_header(b"STAR", 1)
        .raw(&[0])
        .array_header(b"STAR", 1)
        .u32(0)
        .object_ref(None)
        .array_header(b"SSAR", 1)
        .raw(&[0])
        .array_header(b"STAR", 1)
        .u16(0xFFFF)
        .u16(0xFFFF)
        .u16(1)
        .u16(0)
        .array_header(b"STAR", 1)
        .i32(0);
    for v in [-1.0, 0.0, -1.0, 1.0, 0.0, 1.0] {
        o = o.f32(v);
    }
    o.u32(1).u8(0).u32(0).u32(48).u32(4).finish()
}

/// A material file (`mtr.md`) with one preset: one specular config (PC and Xbox) with blend
/// type `blend` whose base colour slot (`.21`) is `body.tex`.
fn material_file(blend: u32) -> Vec<u8> {
    let mut b = MetaBuilder::new();
    let module = b.file_ref("Bin/Shaders.module", 0);
    let tex = b.file_ref(BODY_TEX, 0);
    b.external_type(100, "CShader");
    b.external_type(101, "CStaticTexture");
    b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
    b.type_block(TypeBlock::alias(1, "INDEX", 0));
    b.type_block(TypeBlock::primitive(2, "ULONG", 4, 4));
    b.type_block(TypeBlock::primitive(3, "FLOAT", 4, 4));
    b.type_block(TypeBlock::enumeration(4, "EPlatform", 4));
    b.type_block(TypeBlock::enumeration(5, "GfuBlendType", 4));
    b.type_block(TypeBlock::class(
        6,
        "CResourceFile",
        3,
        5,
        None,
        &[("1", 1)],
    ));
    b.type_block(TypeBlock::pointer(7, "CResourceFile*", 6));
    b.type_block(TypeBlock::class(
        8,
        "CResource",
        4,
        5,
        None,
        &[("1", 1), ("2", 7)],
    ));
    b.type_block(TypeBlock::pointer(9, "CShader*", 100));
    b.type_block(TypeBlock::pointer(10, "CStaticTexture*", 101));
    b.type_block(TypeBlock::class(
        11,
        "CShaderArgValCOLOR",
        1,
        5,
        None,
        &[("1", 2)],
    ));
    b.type_block(TypeBlock::class(
        13,
        "CShaderArgValTexture",
        1,
        5,
        None,
        &[("1", 10)],
    ));
    b.type_block(TypeBlock::class(
        14,
        "CShaderArgValUVMap",
        1,
        5,
        None,
        &[("1", 2)],
    ));
    b.type_block(TypeBlock::class(
        15,
        "CShaderArgValBlendType",
        1,
        5,
        None,
        &[("1", 5)],
    ));
    b.type_block(TypeBlock::class(
        16,
        "CShaderModifier",
        1,
        5,
        None,
        &[("1", 4)],
    ));
    b.type_block(TypeBlock::short(
        19,
        "CDynamicContainer<CShaderModifier>",
        0,
        8,
        16,
    ));
    b.type_block(TypeBlock::class(
        20,
        "CShaderModifierList",
        1,
        5,
        None,
        &[("1", 19)],
    ));
    b.type_block(TypeBlock::class(
        21,
        "CShaderArgs",
        1,
        5,
        None,
        &[("1", 20)],
    ));
    b.type_block(TypeBlock::class(
        22,
        "CShaderCommonParams",
        1,
        5,
        Some(21),
        &[("1", 15)],
    ));
    let args = [("9", 11), ("21", 13), ("22", 14)];
    b.type_block(TypeBlock::class(
        23,
        "CSpecularShaderArgs",
        1,
        5,
        Some(22),
        &args,
    ));
    b.type_block(TypeBlock::pointer(24, "CSpecularShaderArgs*", 23));
    let config_members = [("1", 9), ("2", 24), ("3", 4)];
    b.type_block(TypeBlock::class(
        25,
        "CShaderConfig",
        1,
        5,
        None,
        &config_members,
    ));
    b.type_block(TypeBlock::short(
        26,
        "CStaticArray<CShaderConfig>",
        0,
        6,
        25,
    ));
    b.type_block(TypeBlock::pointer(27, "CResource*", 8));
    let preset_members = [("1", 26), ("2", 27), ("3", 0)];
    b.type_block(TypeBlock::class(
        28,
        "CShaderPreset",
        1,
        5,
        Some(8),
        &preset_members,
    ));
    b.external_object(2, module, 1010, 100);
    b.external_object(4, tex, 1, 101);

    b.object(0, 6, ObjectBytes::new().i32(1).finish());
    b.object(
        1,
        28,
        ObjectBytes::new()
            .i32(1)
            .object_ref(Some(0))
            .array_header(b"STAR", 1)
            .object_ref(Some(2))
            .object_ref(Some(3))
            .u32(0x3)
            .object_ref(None)
            .i32(255)
            .finish(),
    );
    b.object(
        3,
        23,
        ObjectBytes::new()
            .raw(&ObjectBytes::new().dynamic_container(&[]).finish())
            .u32(blend)
            .u32(0xFF7F_7F7F)
            .object_ref(Some(4))
            .u32(3)
            .finish(),
    );
    b.build().unwrap()
}

/// A version-8 texture file (`tex.md`) with `pixels` compressed into its blob.
fn texture_file(width: i32, height: i32, format_code: u32, pixels: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(pixels).unwrap();
    let blob = z.finish().unwrap();
    let mut b = MetaBuilder::new();
    b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
    b.type_block(TypeBlock::alias(1, "INDEX", 0));
    b.type_block(TypeBlock::alias(2, "PIX", 0));
    b.type_block(TypeBlock::primitive(3, "ULONG", 4, 4));
    b.type_block(TypeBlock::alias(4, "COLOR", 3));
    b.type_block(TypeBlock::enumeration(5, "TexFlags", 4));
    b.type_block(TypeBlock::enumeration(6, "TexFormat", 4));
    b.type_block(TypeBlock::enumeration(7, "GfxTexWrap", 4));
    b.type_block(TypeBlock::primitive(8, "UBYTE", 1, 1));
    b.type_block(TypeBlock::short(9, "CStaticArray<UBYTE>", 0, 6, 8));
    b.type_block(TypeBlock::class(
        10,
        "CResourceFile",
        3,
        5,
        None,
        &[("1", 1)],
    ));
    b.type_block(TypeBlock::pointer(11, "CResourceFile*", 10));
    b.type_block(TypeBlock::class(
        12,
        "CResource",
        4,
        5,
        None,
        &[("1", 1), ("2", 11)],
    ));
    b.type_block(TypeBlock::class(
        13,
        "CBaseTexture",
        9,
        5,
        Some(12),
        &[
            ("1", 2),
            ("2", 2),
            ("4", 5),
            ("6", 6),
            ("18", 9),
            ("9", 7),
            ("10", 7),
            ("14", 4),
        ],
    ));
    b.type_block(TypeBlock::class(14, "CTexture", 1, 5, Some(13), &[]));
    b.type_block(TypeBlock::class(15, "CStaticTexture", 1, 5, Some(14), &[]));
    b.object(0, 10, ObjectBytes::new().i32(1).finish());
    b.object(
        1,
        15,
        ObjectBytes::new()
            .i32(1)
            .object_ref(Some(0))
            .i32(width)
            .i32(height)
            .u32(0)
            .u32(format_code)
            .array_header(b"STAR", blob.len() as u32)
            .raw(&blob)
            .u32(WRAP_REPEAT)
            .u32(WRAP_CLAMP)
            .u32(0)
            .finish(),
    );
    b.build().unwrap()
}

/// An 8 x 8 DXT1 texture with its four levels (32 + 8 + 8 + 8 bytes).
fn dxt1_8x8() -> Vec<u8> {
    texture_file(8, 8, 7, &[0x11; 56])
}

/// A [`MemoryVfs`] that counts the reads of each path.
struct CountingVfs {
    inner: MemoryVfs,
    reads: Mutex<BTreeMap<String, usize>>,
}

impl CountingVfs {
    fn new(files: &[(&str, Vec<u8>)]) -> Self {
        let mut inner = MemoryVfs::new();
        for (path, bytes) in files {
            inner.insert(path, bytes.clone()).unwrap();
        }
        Self {
            inner,
            reads: Mutex::new(BTreeMap::new()),
        }
    }

    fn reads(&self, path: &str) -> usize {
        let key = VfsPath::new(path).unwrap().as_str().to_string();
        self.reads.lock().unwrap().get(&key).copied().unwrap_or(0)
    }

    fn count(&self, path: &VfsPath) {
        *self
            .reads
            .lock()
            .unwrap()
            .entry(path.as_str().to_string())
            .or_default() += 1;
    }
}

impl Vfs for CountingVfs {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        self.inner.stat(path)
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        self.count(path);
        self.inner.open(path)
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        self.inner.list(dir)
    }

    fn read(&self, path: &VfsPath) -> Result<Vec<u8>> {
        self.count(path);
        self.inner.read(path)
    }
}

const OPTIONS: LoadOptions = LoadOptions {
    max_texture_size: 2048,
    crumbs_level: None,
};

fn all_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (WLD, world_file(true)),
        (BOX_MDL, model_file()),
        (BOX_MTR, material_file(0x1F4)),
        (BODY_TEX, dxt1_8x8()),
    ]
}

/// A 4 x 2 BGRA texture (`TexFormat` 1): blue, a red texel in its top-left corner.
fn marked_tex() -> Vec<u8> {
    let mut pixels = Vec::new();
    for i in 0..8 {
        // Stored B, G, R, A.
        pixels.extend(if i == 0 {
            [0, 0, 255, 255]
        } else {
            [255, 0, 0, 255]
        });
    }
    texture_file(4, 2, 1, &pixels)
}

fn sky_files() -> Vec<(&'static str, Vec<u8>)> {
    let mut files = without(WLD);
    files.push((WLD, world_file_with(true, true)));
    files.push((SKY_NORTH_TEX, marked_tex()));
    files.push((SKY_UP_TEX, dxt1_8x8()));
    files
}

fn load(vfs: &dyn Vfs) -> (LevelScene, Vec<LoadProgress>) {
    let mut events = Vec::new();
    let scene = load_level(vfs, &VfsPath::new(WLD).unwrap(), &OPTIONS, &mut |p| {
        events.push(p)
    })
    .unwrap();
    scene.validate().unwrap();
    (scene, events)
}

fn without(name: &str) -> Vec<(&'static str, Vec<u8>)> {
    all_files()
        .into_iter()
        .filter(|(p, _)| *p != name)
        .collect()
}

fn skipped_mentions(scene: &LevelScene, what: &str) -> usize {
    let what = what.to_ascii_lowercase();
    scene
        .skipped
        .iter()
        .filter(|l| l.to_ascii_lowercase().contains(&what))
        .count()
}

#[test]
fn a_world_places_one_model_twice_once_mirrored() {
    let vfs = CountingVfs::new(&all_files());
    let (scene, _) = load(&vfs);
    assert_eq!(scene.name, "box");
    assert_eq!(scene.gravity, Vec3::new(0.0, -30.0, 0.0));
    assert_eq!(scene.models.len(), 1, "{:?}", scene.skipped);
    assert_eq!(scene.instances.len(), 2);
    let [a, b] = [scene.instances[0], scene.instances[1]];
    assert_eq!((a.model, b.model), (0, 0));
    assert_eq!(a.transform.scale, Vec3::new(2.0, 2.0, -1.0));
    assert_eq!(a.transform.translation, Vec3::new(6.0, 0.0, 0.0));
    assert!(
        a.transform
            .rotation
            .abs_diff_eq(Quat::from_rotation_y(FRAC_PI_2), 1e-6)
    );
    assert!(a.collidable && !b.collidable);
    assert_eq!(b.transform.translation, Vec3::new(0.0, 0.0, -5.0));
    assert_eq!(b.transform.scale, Vec3::ONE);
    // Each placement carries its entity's serial, so the game can find the ones a mover carries (T07-059).
    assert!(a.entity.is_some() && b.entity.is_some() && a.entity != b.entity);
    assert!(
        scene.movable.is_empty(),
        "nothing is detached by the loader"
    );

    let model = &scene.models[0];
    assert_eq!(model.parts.len(), 1);
    let mesh = &model.parts[0].mesh;
    assert_eq!(mesh.vertices.len(), 4);
    assert_eq!(mesh.indices, [0, 2, 1, 1, 2, 3]);
    assert_eq!(mesh.vertices[3].position, [1.0, 0.0, 1.0]);
    assert_eq!(mesh.vertices[3].normal, [0.0, 1.0, 0.0]);
    assert_eq!(mesh.vertices[3].uv, [1.0, 1.0]);
    // The model has no collision mesh: it collides with its (only) render LOD.
    let collision = model.collision.as_ref().unwrap();
    assert_eq!(collision.positions.len(), 4);
    assert_eq!(collision.indices, [0, 2, 1, 1, 2, 3]);
    assert!(!collision.from_collision_mesh);

    // The material keeps its texture, an 8 x 8 BC1 with its whole chain.
    assert_eq!(scene.materials.len(), 1);
    let material = &scene.materials[model.parts[0].material as usize];
    assert_eq!(material.base_texture, Some(0));
    assert_eq!(material.alpha, AlphaMode::Opaque);
    assert_eq!(scene.textures.len(), 1);
    let t = &scene.textures[0];
    assert_eq!(
        (t.width, t.height, t.format, t.mips.len()),
        (8, 8, TexelFormat::Bc1, 4)
    );
    assert!(t.repeat_u && !t.repeat_v);

    // Each file is read once although the model is placed twice.
    for path in [WLD, BOX_MDL, BOX_MTR, BODY_TEX] {
        assert_eq!(vfs.reads(path), 1, "{path}");
    }
}

/// The lightmap of the lit placement: 4 x 4 BGR, each texel's blue byte its index.
fn lightmap_pixels() -> Vec<u8> {
    (0..16u8).flat_map(|i| [i, 100, 200]).collect()
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(bytes).unwrap();
    z.finish().unwrap()
}

fn lit_files(blob: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let mut files = without(WLD);
    files.push((WLD, world_file_lit(0, blob)));
    files
}

#[test]
fn a_lit_placement_gets_its_lightmap_and_the_model_its_lightmap_uvs() {
    let vfs = CountingVfs::new(&lit_files(&zlib(&lightmap_pixels())));
    let (scene, report) =
        load_level_with_report(&vfs, &VfsPath::new(WLD).unwrap(), &OPTIONS, &mut |_| {}).unwrap();
    scene.validate().unwrap();
    assert!(
        scene.skipped.iter().all(|l| !l.contains("lightmap")),
        "{:?}",
        scene.skipped
    );
    // Instance 0 (entity 3) is lit; instance 1 (entity 7) places the same model unlit.
    let [a, b] = [scene.instances[0], scene.instances[1]];
    let lightmap = a.lightmap.expect("the lit placement has a lightmap") as usize;
    assert_eq!(b.lightmap, None);
    // After the material's texture; BGR became RGBA8, clamped as the wrap code 0x51 says.
    assert_eq!(lightmap, 1);
    let t = &scene.textures[lightmap];
    assert_eq!((t.width, t.height, t.format), (4, 4, TexelFormat::Rgba8));
    assert_eq!(&t.mips[0][..8], &[200, 100, 0, 255, 200, 100, 1, 255]);
    assert!(!t.repeat_u && !t.repeat_v);
    // The quad's one UV stream lies in [0, 1] without overlap: it is the lightmap's.
    let mesh = &scene.models[0].parts[0].mesh;
    let uvs = mesh.lightmap_uvs.as_ref().expect("lightmap UVs");
    let base: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.uv).collect();
    assert_eq!(uvs, &base);
    assert_eq!(
        report,
        LightmapReport {
            lit_placements: 1,
            lightmapped: 1,
            lit_models: 1,
            guessed: BTreeMap::from([(0, 1)]),
            ..LightmapReport::default()
        }
    );
}

/// The lit world with its embedded model (object 15) made Box.mdl's quad plus a second UV stream onto the top-left
/// quarter, the two streams named `names`, and two lit placements of it.
fn world_with_two_streams(names: [&str; 2]) -> World {
    let mut world = World::from_bytes(&world_file_lit(0, &zlib(&lightmap_pixels()))).unwrap();
    let mut model = Model::from_bytes(&model_file()).unwrap();
    let MeshSource::Embedded(mesh) = &mut model.meshes[0] else {
        panic!("Box.mdl's mesh is embedded");
    };
    for surface in &mut mesh.lods[0].surfaces {
        let quarter = surface.uv_sets[0].iter().map(|[u, v]| [u / 2.0, v / 2.0]);
        surface.uv_sets.push(quarter.collect());
        surface.uv_map_ids.push(99);
        surface.uv_map_names = names.map(str::to_owned).to_vec();
    }
    world.embedded_models[0].model = Ok(model);
    let mut lit = world
        .static_models
        .iter()
        .find(|m| m.lightmap.is_some())
        .unwrap()
        .clone();
    lit.model = ModelRef::Embedded(15);
    lit.lightmap.as_mut().unwrap().uv_map.name = "Shadow".to_owned();
    world.static_models = vec![lit.clone(), lit];
    world
}

#[test]
fn the_stream_of_the_oven_modifiers_name_is_the_lightmaps() {
    // The modifier names its UV map `Shadow`. By layout alone both streams are unwraps and the quarter one
    // (which no material uses) would be taken.
    for (names, quartered, by_name) in [
        (["Shadow", "Texture"], false, 1),
        (["Texture", "Shadow"], true, 1),
        (["Texture", "Bump"], true, 0),
    ] {
        let world = world_with_two_streams(names);
        let (scene, report) = scene_of_world(
            &CountingVfs::new(&all_files()),
            &VfsPath::new(WLD).unwrap(),
            &world,
            &OPTIONS,
            &mut |_| {},
        );
        scene.validate().unwrap();
        assert_eq!(scene.models.len(), 1, "{:?}", scene.skipped);
        assert!(scene.instances.iter().all(|i| i.lightmap.is_some()));
        let mesh = &scene.models[0].parts[0].mesh;
        let scale = if quartered { 0.5 } else { 1.0 };
        let expected: Vec<[f32; 2]> = mesh
            .vertices
            .iter()
            .map(|v| v.uv.map(|c| c * scale))
            .collect();
        assert_eq!(mesh.lightmap_uvs, Some(expected), "{names:?}");
        assert_eq!(
            (report.lit_models, report.by_name),
            (1, by_name),
            "{names:?}"
        );
        assert_eq!(report.lightmapped, 2);
    }
}

/// T04-181: a lit model whose mesh has no stream of the modifier's name and none that is an unwrap (the bonsai of `3_4`
/// and `3_5`: `Gradient` and `Texture`, tiling) is not left unlit: its placements get their lightmaps, read at the
/// vertices' positions as the original reads a UV map a mesh lacks.
#[test]
fn a_lit_model_without_a_lightmap_stream_reads_its_lightmap_at_the_positions() {
    let mut world = world_with_two_streams(["Gradient", "Texture"]);
    let mut model = world.embedded_models[0].model.clone().unwrap();
    let MeshSource::Embedded(mesh) = &mut model.meshes[0] else {
        panic!("Box.mdl's mesh is embedded");
    };
    for surface in &mut mesh.lods[0].surfaces {
        for set in &mut surface.uv_sets {
            set.iter_mut()
                .for_each(|uv| *uv = uv.map(|c| c * 3.0 + 2.0));
        }
    }
    world.embedded_models[0].model = Ok(model);
    let (scene, report) = scene_of_world(
        &CountingVfs::new(&all_files()),
        &VfsPath::new(WLD).unwrap(),
        &world,
        &OPTIONS,
        &mut |_| {},
    );
    scene.validate().unwrap();
    assert!(scene.instances.iter().all(|i| i.lightmap.is_some()));
    let mesh = &scene.models[0].parts[0].mesh;
    let expected: Vec<[f32; 2]> = mesh
        .vertices
        .iter()
        .map(|v| [v.position[0], v.position[1]])
        .collect();
    assert_eq!(mesh.lightmap_uvs, Some(expected));
    assert_eq!(
        (
            report.lightmapped,
            report.unlit_no_uvs,
            report.at_positions,
            report.by_name
        ),
        (2, 0, 1, 0),
        "{report:?}"
    );
    assert_eq!(
        skipped_mentions(&scene, "read at the vertices' positions"),
        1
    );
}

#[test]
fn a_lightmap_that_cannot_be_read_leaves_the_placement_unlit_with_a_line() {
    let vfs = CountingVfs::new(&lit_files(b"not zlib"));
    let (scene, report) =
        load_level_with_report(&vfs, &VfsPath::new(WLD).unwrap(), &OPTIONS, &mut |_| {}).unwrap();
    scene.validate().unwrap();
    assert_eq!(scene.instances[0].lightmap, None);
    assert_eq!(skipped_mentions(&scene, "lightmap (oven modifier 101)"), 1);
    assert_eq!((report.lightmapped, report.unlit_texture), (0, 1));
    // The model still has its lightmap UVs (another placement could use them).
    assert!(scene.models[0].parts[0].mesh.lightmap_uvs.is_some());
}

#[test]
fn an_unlit_world_has_no_lightmap_uvs() {
    let vfs = CountingVfs::new(&all_files());
    let (scene, _) = load(&vfs);
    assert!(scene.instances.iter().all(|i| i.lightmap.is_none()));
    assert!(
        scene
            .models
            .iter()
            .flat_map(|m| &m.parts)
            .all(|p| p.mesh.lightmap_uvs.is_none())
    );
}

#[test]
fn append_surface_keeps_lightmap_uvs_in_step_with_the_vertices() {
    use ss2_format_bmf::MaterialRef;
    let surface = |n: usize, streams: usize| Surface {
        indices: vec![0, 1, 2],
        positions: vec![[0.0; 3]; n],
        normals: vec![[0.0, 1.0, 0.0]; n],
        tangents: None,
        uv_sets: (0..streams)
            .map(|k| (0..n).map(|i| [k as f32, i as f32 / 10.0]).collect())
            .collect(),
        uv_map_ids: (0..streams as u32).collect(),
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    };
    let mut mesh = MeshData::default();
    append_surface(&mut mesh, &surface(3, 2), None, Some(&LightStream::At(1)));
    // A surface without that stream gets zeros.
    append_surface(&mut mesh, &surface(4, 1), None, Some(&LightStream::At(1)));
    let uvs = mesh.lightmap_uvs.as_ref().unwrap();
    assert_eq!(uvs.len(), mesh.vertices.len());
    assert_eq!(&uvs[..3], &[[1.0, 0.0], [1.0, 0.1], [1.0, 0.2]]);
    assert_eq!(&uvs[3..], &[[0.0, 0.0]; 4]);
    mesh.validate().unwrap();
}

#[test]
fn a_model_with_a_collision_mesh_collides_with_it_and_draws_its_render_lod() {
    let files: Vec<_> = all_files()
        .into_iter()
        .map(|(p, bytes)| {
            if p == BOX_MDL {
                (p, model_file_with(true))
            } else {
                (p, bytes)
            }
        })
        .collect();
    let vfs = MemoryVfs::from_files(files.iter().map(|(p, b)| (*p, b.as_slice()))).unwrap();
    let (scene, _) = load(&vfs);
    let model = &scene.models[0];
    assert_eq!(model.parts[0].mesh.indices, [0, 2, 1, 1, 2, 3]);
    let collision = model.collision.as_ref().unwrap();
    assert!(collision.from_collision_mesh);
    assert_eq!(
        collision.surfaces.one_sided,
        [true],
        "a shot passes it from behind"
    );
    assert_eq!(collision.indices, [0, 2, 1]);
    assert_eq!(collision.positions.len(), 4);
    assert_eq!(collision.positions[3], Vec3::new(1.0, 0.0, 1.0));
    assert!(scene.instances.iter().any(|i| i.collidable));
}

#[test]
fn the_missing_and_the_embedded_model_are_skipped_with_a_line_each() {
    let (scene, _) = load(&CountingVfs::new(&all_files()));
    assert_eq!(
        skipped_mentions(&scene, MISSING_MDL),
        1,
        "{:?}",
        scene.skipped
    );
    assert_eq!(
        skipped_mentions(&scene, "embedded"),
        1,
        "{:?}",
        scene.skipped
    );
    assert_eq!(scene.skipped.len(), 2, "{:?}", scene.skipped);
}

/// The world of [`all_files`] read, with its embedded model (object 15) replaced by `Box.mdl`'s
/// model, as `ss2-format-wld` would have read it from the world.
fn world_with_readable_embedded_model() -> World {
    let mut world = World::from_bytes(&world_file(true)).unwrap();
    assert!(world.embedded_model(15).unwrap().model.is_err());
    world.embedded_models[0].model = Ok(Model::from_bytes(&model_file()).unwrap());
    world
}

#[test]
fn an_embedded_model_is_built_like_an_external_one() {
    let vfs = CountingVfs::new(&all_files());
    let world = world_with_readable_embedded_model();
    let (scene, _) = scene_of_world(
        &vfs,
        &VfsPath::new(WLD).unwrap(),
        &world,
        &OPTIONS,
        &mut |_| {},
    );
    scene.validate().unwrap();
    assert_eq!(
        skipped_mentions(&scene, "embedded"),
        0,
        "{:?}",
        scene.skipped
    );
    assert_eq!(scene.models.len(), 2, "{:?}", scene.skipped);
    let embedded = scene
        .models
        .iter()
        .position(|m| m.name == format!("{}#15", VfsPath::new(WLD).unwrap().as_str()))
        .expect("the embedded model");
    let file = 1 - embedded;
    // The same parts and material as the file it was taken from; no hull, so no collision.
    assert_eq!(scene.models[embedded].parts, scene.models[file].parts);
    assert!(scene.models[embedded].collision.is_none());
    let placed: Vec<&Instance> = scene
        .instances
        .iter()
        .filter(|i| i.model as usize == embedded)
        .collect();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].transform.translation, Vec3::new(0.0, 2.0, 0.0));
    assert!(!placed[0].collidable);
}

#[test]
fn an_embedded_model_that_cannot_be_read_says_why() {
    let (scene, _) = load(&CountingVfs::new(&all_files()));
    let lines: Vec<&String> = scene
        .skipped
        .iter()
        .filter(|l| l.contains("(embedded model 15)"))
        .collect();
    assert_eq!(lines.len(), 1, "{:?}", scene.skipped);
    assert!(lines[0].contains("#15`"), "{}", lines[0]);
    assert!(lines[0].ends_with("(1 placement left out)"), "{}", lines[0]);
}

/// `1_3_village`'s haze (`environment.md`, worked example and test vector), turned 90 degrees
/// about +y at (100, 10, -50).
fn village_haze() -> Haze {
    Haze {
        serial: 3691,
        name: "Haze001".into(),
        color: 0x002a_383d,
        size: Vec3::new(300.0, 100.0, 400.0),
        fade: 0.0,
        near: -150.0,
        far: 1860.0,
        value_10: 0.0,
        local_box: (
            Vec3::new(-150.0, -50.0, -200.0),
            Vec3::new(150.0, 50.0, 200.0),
        ),
        rotation: Quat::from_xyzw(ROT_Y90[0], ROT_Y90[1], ROT_Y90[2], ROT_Y90[3]),
        translation: Vec3::new(100.0, 10.0, -50.0),
        parent: None,
    }
}

#[test]
fn the_village_haze_becomes_a_hard_edged_turned_volume() {
    let mut skipped = Vec::new();
    let v = haze_volume(&village_haze(), &mut skipped).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    // `.5` = 0 clamps to 0.001: a hard edge; `.6` as stored; `.7`'s clamp leaves 1,860.
    assert_eq!(v.fade_margin, HazeVolume::MIN_FADE_MARGIN);
    assert_eq!((v.near, v.far), (-150.0, 1860.0));
    // 0x2a, 0x38, 0x3d taken as sRGB, made linear; the alpha byte 0x00 carried.
    let lin = |b: f32| ((b / 255.0 + 0.055) / 1.055).powf(2.4);
    for (got, want) in v.colour.iter().zip([lin(42.0), lin(56.0), lin(61.0), 0.0]) {
        assert!((got - want).abs() < 1e-6, "{:?}", v.colour);
    }
    // The box is 300 x 100 x 400 in the haze's own (turned) frame, centred on its placement.
    assert!((v.max - v.min).abs_diff_eq(Vec3::new(300.0, 100.0, 400.0), 1e-3));
    assert!(v.rotation.abs_diff_eq(village_haze().rotation, 1e-6));
    let centre = Vec3::new(100.0, 10.0, -50.0);
    assert_eq!(v.fade(centre), 1.0);
    // Turned 90 degrees about +y, the 400-long local z runs along world x: 190 m from the centre
    // along world x is inside, along world z (the 300-long local x) is outside.
    assert_eq!(v.fade(centre + Vec3::new(190.0, 0.0, 0.0)), 1.0);
    assert_eq!(v.fade(centre + Vec3::new(0.0, 0.0, 190.0)), 0.0);
    assert_eq!(v.fade(centre + Vec3::new(0.0, 0.0, 140.0)), 1.0);
    let mut scene = LevelScene::test_room();
    scene.hazes = vec![v];
    scene.validate().unwrap();
}

#[test]
fn a_hazes_far_is_clamped_and_its_colour_alpha_carried() {
    let mut skipped = Vec::new();
    // `1_6_inside_temple`'s third haze: `.6` = -25, `.7` = 0 ÃƒÂ¢Ã¢â‚¬Â Ã¢â‚¬â„¢ far = max(-25, 0.01, 0) = 0.01;
    // `6_1_compound`'s first: `.6` = 0, `.7` = 20, `.5` = 0; an ARGB colour with alpha 0xD5.
    let mut h = village_haze();
    (h.near, h.far, h.fade, h.color) = (-25.0, 0.0, 0.5, 0xd53a_994b);
    let v = haze_volume(&h, &mut skipped).unwrap();
    assert_eq!((v.near, v.far, v.fade_margin), (-25.0, 0.01, 0.5));
    assert!((v.colour[3] - 213.0 / 255.0).abs() < 1e-6);
    (h.near, h.far) = (38.28, 20.0);
    assert_eq!(haze_volume(&h, &mut skipped).unwrap().far, 38.28);
    assert!(skipped.is_empty(), "{skipped:?}");
}

#[test]
fn a_hazes_clip_is_the_stored_value_10() {
    let mut skipped = Vec::new();
    // `1_7_city_metropolis`'s haze asks for 2,000; the village's for none.
    let mut h = village_haze();
    assert_eq!(haze_volume(&h, &mut skipped).unwrap().clip, 0.0);
    h.value_10 = 2000.0;
    assert_eq!(haze_volume(&h, &mut skipped).unwrap().clip, 2000.0);
    h.value_10 = -5.0;
    assert_eq!(haze_volume(&h, &mut skipped).unwrap().clip, 0.0);
    h.value_10 = f32::NAN;
    assert!(haze_volume(&h, &mut skipped).is_none());
}

#[test]
fn an_unusable_haze_is_left_out_or_unturned_with_a_line() {
    let mut skipped = Vec::new();
    let mut flat = village_haze();
    flat.size.y = 0.0;
    assert!(haze_volume(&flat, &mut skipped).is_none());
    let mut nan = village_haze();
    nan.far = f32::NAN;
    assert!(haze_volume(&nan, &mut skipped).is_none());
    let mut unturnable = village_haze();
    unturnable.rotation = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);
    let v = haze_volume(&unturnable, &mut skipped).unwrap();
    assert_eq!(v.rotation, Quat::IDENTITY);
    assert!(
        v.min.abs_diff_eq(Vec3::new(-50.0, -40.0, -250.0), 1e-4),
        "{}",
        v.min
    );
    assert_eq!(skipped.len(), 3, "{skipped:?}");
}

/// `1_3_Village`'s bloom (`environment.md`, second worked example and test vector), turned 90
/// degrees about +y (the retail one is not) at its world position.
fn village_bloom() -> Bloom {
    Bloom {
        serial: 3692,
        name: "Bloom001".into(),
        color: 0xff46_3c26,
        size: Vec3::new(400.0, 148.0, 400.0),
        fade: 25.0,
        threshold: 3.0,
        high_pass: 0.15,
        strength: 1.2422,
        ramp: 1.5,
        blur: 1.0,
        balance: 1.0,
        local_box: (
            Vec3::new(-200.0, -74.0, -200.0),
            Vec3::new(200.0, 74.0, 200.0),
        ),
        rotation: Quat::from_xyzw(ROT_Y90[0], ROT_Y90[1], ROT_Y90[2], ROT_Y90[3]),
        translation: Vec3::new(200.9, 47.3, -192.6),
    }
}

#[test]
fn the_village_bloom_becomes_a_turned_volume_with_its_chain_numbers() {
    let mut skipped = Vec::new();
    let v = bloom_volume(&village_bloom(), &mut skipped).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    // The edge fade `.5` = 25 and the five chain numbers by T01-424's mapping, unchanged.
    assert_eq!(v.fade_margin, 25.0);
    assert_eq!(
        (v.strength, v.ramp, v.blur, v.balance, v.high_pass),
        (1.2422, 1.5, 1.0, 1.0, 0.15)
    );
    // 0x46, 0x3c, 0x26 as stored; the alpha byte 0xff carried.
    let stored = |b: f32| b / 255.0;
    for (got, want) in v
        .colour
        .iter()
        .zip([stored(70.0), stored(60.0), stored(38.0), 1.0])
    {
        assert!((got - want).abs() < 1e-6, "{:?}", v.colour);
    }
    // The box is 400 x 148 x 400 in the bloom's own (turned) frame, centred on its placement.
    assert!((v.max - v.min).abs_diff_eq(Vec3::new(400.0, 148.0, 400.0), 1e-3));
    let centre = Vec3::new(200.9, 47.3, -192.6);
    assert!((v.rotation * ((v.min + v.max) / 2.0)).abs_diff_eq(centre, 1e-3));
    assert_eq!(v.fade(centre), 1.0);
    // 25 inside the 74-high half extent: full; half-way through the edge: one half; outside: 0.
    assert_eq!(v.fade(centre + Vec3::new(0.0, 45.0, 0.0)), 1.0);
    assert!((v.fade(centre + Vec3::new(0.0, 61.5, 0.0)) - 0.5).abs() < 1e-3);
    assert_eq!(v.fade(centre + Vec3::new(0.0, 80.0, 0.0)), 0.0);
    let mut scene = LevelScene::test_room();
    scene.blooms = vec![v];
    scene.validate().unwrap();
}

#[test]
fn a_blooms_numbers_go_through_the_engines_clamps() {
    let mut skipped = Vec::new();
    let mut b = village_bloom();
    (b.fade, b.strength, b.ramp, b.blur, b.balance, b.high_pass) = (-5.0, 3.0, -1.0, 9.0, 0.0, 1.5);
    let v = bloom_volume(&b, &mut skipped).unwrap();
    assert_eq!(v.fade_margin, HazeVolume::MIN_FADE_MARGIN);
    assert_eq!(
        (v.strength, v.ramp, v.blur, v.balance, v.high_pass),
        (2.0, 0.0, 8.0, 0.1, 1.0)
    );
    (b.balance, b.fade) = (20.0, 0.0);
    let v = bloom_volume(&b, &mut skipped).unwrap();
    assert_eq!(
        (v.balance, v.fade_margin),
        (10.0, HazeVolume::MIN_FADE_MARGIN)
    );
    assert!(skipped.is_empty(), "{skipped:?}");
    let mut scene = LevelScene::test_room();
    scene.blooms = vec![v];
    scene.validate().unwrap();
}

#[test]
fn an_unusable_bloom_is_left_out_or_unturned_with_a_line() {
    let mut skipped = Vec::new();
    let mut flat = village_bloom();
    flat.size.x = 0.0;
    assert!(bloom_volume(&flat, &mut skipped).is_none());
    let mut nan = village_bloom();
    nan.ramp = f32::NAN;
    assert!(bloom_volume(&nan, &mut skipped).is_none());
    let mut far = village_bloom();
    far.translation.z = f32::INFINITY;
    assert!(bloom_volume(&far, &mut skipped).is_none());
    let mut unturnable = village_bloom();
    unturnable.rotation = Quat::from_xyzw(0.0, f32::NAN, 0.0, 1.0);
    let v = bloom_volume(&unturnable, &mut skipped).unwrap();
    assert_eq!(v.rotation, Quat::IDENTITY);
    assert!(
        v.min.abs_diff_eq(Vec3::new(0.9, -26.7, -392.6), 1e-3),
        "{}",
        v.min
    );
    assert_eq!(skipped.len(), 4, "{skipped:?}");
    assert!(
        skipped
            .iter()
            .all(|l| l.starts_with("bloom 3692 (Bloom001)"))
    );
}

#[test]
fn a_world_without_blooms_loads_none() {
    let (scene, _) = load(&CountingVfs::new(&all_files()));
    assert!(scene.blooms.is_empty());
}

#[test]
fn a_world_without_hazes_loads_none() {
    let (scene, _) = load(&CountingVfs::new(&all_files()));
    assert!(scene.hazes.is_empty());
}

#[test]
fn a_missing_texture_becomes_white_and_keeps_the_material() {
    let (scene, _) = load(&CountingVfs::new(&without(BODY_TEX)));
    assert_eq!(skipped_mentions(&scene, BODY_TEX), 1, "{:?}", scene.skipped);
    assert_eq!(scene.materials.len(), 1);
    let t = scene.materials[0].base_texture.unwrap();
    assert_eq!(scene.textures[t as usize], TextureData::solid([255; 4]));
    assert_eq!(scene.instances.len(), 2);
}

/// T04-181: a surface with no material (a stray triangle of `terrain_all.mdl` in `7_7`; 11 of the install's surfaces) or
/// one whose material cannot be read is drawn as the original's default shader does: the front faces plain light grey
/// (`0xAAAAAA`, lit), and nothing on the back. The old stand-in was a darker grey (0.5) seen from both sides, which showed
/// the triangle from under the level; only a shade material is drawn one-sided.
#[test]
fn a_missing_material_becomes_the_default_shaders_grey_on_the_front_only() {
    let (scene, _) = load(&CountingVfs::new(&without(BOX_MTR)));
    assert_eq!(skipped_mentions(&scene, BOX_MTR), 1, "{:?}", scene.skipped);
    assert_eq!(scene.materials.len(), 1);
    let grey = &scene.materials[0];
    // Only a shade material is culled by its back (the renderer draws any other one from both sides).
    let shade = grey.shade.as_ref().expect("a shade material");
    assert!(!grey.double_sided, "the back is not drawn");
    assert!(!shade.full_bright, "lit");
    assert_eq!(
        shade.colour,
        [170.0 / 255.0, 170.0 / 255.0, 170.0 / 255.0, 1.0]
    );
    // The mid grey texel, which twice the colour leaves at the colour.
    let texel = grey.base_texture.expect("a grey texel");
    assert_eq!(scene.textures[texel as usize].mips[0][..3], [128; 3]);
    assert_eq!(scene.instances.len(), 2);
}

#[test]
fn a_broken_model_drops_its_instances() {
    let mut files = without(BOX_MDL);
    files.push((BOX_MDL, b"not a model".to_vec()));
    let (scene, _) = load(&CountingVfs::new(&files));
    assert!(scene.instances.is_empty());
    assert!(scene.models.is_empty());
    assert_eq!(skipped_mentions(&scene, BOX_MDL), 1, "{:?}", scene.skipped);
}

#[test]
fn a_blended_material_blends() {
    let mut files = without(BOX_MTR);
    files.push((BOX_MTR, material_file(0x1F5)));
    let (scene, _) = load(&CountingVfs::new(&files));
    assert_eq!(scene.materials[0].alpha, AlphaMode::Blend);
}

#[test]
fn only_the_world_itself_can_fail_the_load() {
    let vfs = CountingVfs::new(&without(WLD));
    let wld = VfsPath::new(WLD).unwrap();
    assert!(load_level(&vfs, &wld, &OPTIONS, &mut |_| {}).is_err());
    let mut files = without(WLD);
    files.push((WLD, b"garbage".to_vec()));
    let vfs = CountingVfs::new(&files);
    assert!(load_level(&vfs, &wld, &OPTIONS, &mut |_| {}).is_err());
}

#[test]
fn spawn_markers_come_first_and_chapters_without_a_chain_are_the_fallback() {
    let (scene, _) = load(&CountingVfs::new(&all_files()));
    assert_eq!(scene.spawns.len(), 1);
    assert_eq!(scene.spawns[0].position, Vec3::new(10.0, 0.0, 10.0));
    assert!((scene.spawns[0].yaw - FRAC_PI_2).abs() < 1e-5);

    let mut files = without(WLD);
    files.push((WLD, world_file(false)));
    let (scene, _) = load(&CountingVfs::new(&files));
    assert_eq!(scene.spawns.len(), 1);
    assert_eq!(scene.spawns[0].position, Vec3::new(1.0, 2.0, 3.0));
    assert!(scene.spawns[0].yaw.abs() < 1e-6);
}

#[test]
fn progress_goes_through_world_models_and_textures() {
    let (_, events) = load(&CountingVfs::new(&all_files()));
    let last = |stage: LoadStage| events.iter().rev().find(|e| e.stage == stage).copied();
    assert_eq!(events.first().map(|e| e.stage), Some(LoadStage::World));
    // Three distinct models (Box, the embedded one and Missing), one texture.
    let models = last(LoadStage::Models).unwrap();
    assert_eq!((models.done, models.total), (3, 3));
    let textures = last(LoadStage::Textures).unwrap();
    assert_eq!((textures.done, textures.total), (1, 1));
    let order: Vec<LoadStage> = events.iter().map(|e| e.stage).collect();
    let first = |s: LoadStage| order.iter().position(|x| *x == s).unwrap();
    assert!(first(LoadStage::World) < first(LoadStage::Models));
    assert!(first(LoadStage::Models) < first(LoadStage::Textures));
}

#[test]
fn yaw_is_the_heading_of_minus_z() {
    assert!(yaw_of(Quat::IDENTITY).abs() < 1e-6);
    for deg in [-170.0f32, -90.0, 30.0, 135.0] {
        let r = deg.to_radians();
        assert!((yaw_of(Quat::from_rotation_y(r)) - r).abs() < 1e-5, "{deg}");
    }
    // A pitched or rolled marker keeps its heading.
    let q = Quat::from_rotation_y(0.5) * Quat::from_rotation_x(0.3);
    assert!((yaw_of(q) - 0.5).abs() < 1e-5);
}

fn tex(format: PixelFormat, width: u32, height: u32, data: Vec<u8>) -> Texture {
    let mip_levels = if format.is_compressed() {
        u32::BITS - width.max(height).leading_zeros()
    } else {
        1
    };
    Texture {
        width,
        height,
        format,
        format_code: 0,
        flags: 0,
        wrap_u: WRAP_REPEAT,
        wrap_v: WRAP_REPEAT,
        border_color: 0,
        faces: 1,
        mip_levels,
        data,
        format_version: 8,
        frames: 1,
        palette: Vec::new(),
    }
}

fn dxt_bytes(width: u32, height: u32, block: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut w, mut h, mut level) = (width, height, 0u8);
    loop {
        let blocks = (w.div_ceil(4) * h.div_ceil(4)) as usize;
        out.extend(std::iter::repeat_n(level, blocks * block));
        if w == 1 && h == 1 {
            break;
        }
        (w, h, level) = ((w / 2).max(1), (h / 2).max(1), level + 1);
    }
    out
}

#[test]
fn dxt_textures_keep_their_mips_and_drop_the_top_ones_above_the_limit() {
    let t = tex(PixelFormat::Dxt5, 64, 16, dxt_bytes(64, 16, 16));
    let full = texture_data(&t, 2048).unwrap();
    assert_eq!(
        (full.width, full.height, full.format),
        (64, 16, TexelFormat::Bc3)
    );
    assert_eq!(full.mips.len(), 7);
    full.validate().unwrap();
    let small = texture_data(&t, 16).unwrap();
    assert_eq!((small.width, small.height, small.mips.len()), (16, 4, 5));
    assert_eq!(
        small.mips[0][0], 2,
        "level 2 of the file is the new level 0"
    );
    small.validate().unwrap();
    let dxt3 = tex(PixelFormat::Dxt3, 4, 4, dxt_bytes(4, 4, 16));
    assert_eq!(texture_data(&dxt3, 2048).unwrap().format, TexelFormat::Bc2);
}

#[test]
fn a_block_texture_that_is_not_a_multiple_of_four_or_a_flat_cube_map_is_refused() {
    let t = tex(PixelFormat::Dxt1, 2, 2, dxt_bytes(2, 2, 8));
    assert!(
        texture_data(&t, 2048)
            .unwrap_err()
            .contains("multiple of 4")
    );
    // Dropping mips down to 2 x 2 is refused the same way.
    let t = tex(PixelFormat::Dxt1, 8, 8, dxt_bytes(8, 8, 8));
    assert!(texture_data(&t, 2).is_err());
    let mut flat = tex(PixelFormat::Dxt1, 8, 4, dxt_bytes(8, 4, 8).repeat(6));
    flat.faces = 6;
    assert!(texture_data(&flat, 2048).unwrap_err().contains("cube"));
}

/// T04-071: a cube map keeps its six faces in each level, in the file's order (+X, -X, +Y, -Y, +Z, -Z).
#[test]
fn a_cube_map_keeps_its_six_faces_in_each_level() {
    let faces: Vec<u8> = (0..6u8)
        .flat_map(|f| dxt_bytes(4, 4, 8).into_iter().map(move |b| b + 10 * f))
        .collect();
    let mut cube = tex(PixelFormat::Dxt1, 4, 4, faces);
    cube.faces = 6;
    let t = texture_data(&cube, 2048).unwrap();
    assert!(t.cube);
    assert_eq!(t.mips.len(), 3);
    let first: Vec<u8> = (0..6u8).flat_map(|f| [10 * f; 8]).collect();
    assert_eq!(t.mips[0], first);
    let last: Vec<u8> = (0..6u8).flat_map(|f| [10 * f + 2; 8]).collect();
    assert_eq!(t.mips[2], last);
}

#[test]
fn uncompressed_textures_are_swizzled_to_rgba_and_halved_above_the_limit() {
    let bgr = tex(PixelFormat::Bgr8, 2, 1, vec![1, 2, 3, 4, 5, 6]);
    let t = texture_data(&bgr, 2048).unwrap();
    assert_eq!(t.format, TexelFormat::Rgba8);
    assert_eq!(t.mips, [vec![3, 2, 1, 255, 6, 5, 4, 255]]);

    let bgra = tex(PixelFormat::Bgra8, 1, 1, vec![10, 20, 30, 40]);
    assert_eq!(
        texture_data(&bgra, 2048).unwrap().mips,
        [vec![30, 20, 10, 40]]
    );

    // 4 x 2 with a limit of 2: averaged down to 2 x 1.
    let px = |v: u8| [v, v, v, 255];
    let data: Vec<u8> = [0, 100, 200, 40, 0, 100, 200, 40]
        .into_iter()
        .flat_map(px)
        .collect();
    let t = texture_data(&tex(PixelFormat::Bgra8, 4, 2, data), 2).unwrap();
    assert_eq!((t.width, t.height), (2, 1));
    assert_eq!(t.mips, [vec![50, 50, 50, 255, 120, 120, 120, 255]]);
    t.validate().unwrap();
}

#[test]
fn a_texture_repeats_holds_its_edge_or_ends_at_its_border_as_its_wrap_codes_say() {
    let wraps = |u: u32, v: u32, border_color: u32| {
        let mut t = tex(PixelFormat::Bgra8, 1, 1, vec![0; 4]);
        (t.wrap_u, t.wrap_v, t.border_color) = (u, v, border_color);
        let d = texture_data(&t, 2048).unwrap();
        (d.repeat_u, d.repeat_v, d.border)
    };
    assert_eq!(wraps(0x50, 0x50, 0), (true, true, false));
    assert_eq!(wraps(0x51, 0x50, 0), (false, true, false));
    assert_eq!(wraps(0x50, 0x52, 0), (true, false, true));
    // A code that is none of the three holds the edge.
    assert_eq!(wraps(0x53, 0x50, 0), (false, true, false));
    // A border with a colour holds the edge.
    assert_eq!(wraps(0x52, 0x52, 0x0080_8080), (false, false, false));
}

#[test]
fn a_world_without_a_sky_loads_none() {
    let vfs = CountingVfs::new(&all_files());
    assert_eq!(load(&vfs).0.sky, None);
}

#[test]
fn the_sky_faces_go_to_their_cube_faces_through_the_texture_path() {
    let vfs = CountingVfs::new(&sky_files());
    let (scene, _) = load(&vfs);
    let sky = scene.sky.expect("a sky");
    let face = |f: CubeFace| sky.faces[f.index()].map(|i| &scene.textures[i as usize]);
    // North is -Z: the marked 4 x 2 image, converted to RGBA like any other texture.
    let north = face(CubeFace::NegZ).expect("north");
    assert_eq!(
        (north.width, north.height, north.format),
        (4, 2, TexelFormat::Rgba8)
    );
    assert_eq!(&north.mips[0][..4], &[255, 0, 0, 255]);
    assert_eq!(&north.mips[0][4..8], &[0, 0, 255, 255]);
    // West is -X and shares the material's texture: one texture, read once.
    let material_texture = scene.materials.iter().find_map(|m| m.base_texture);
    assert_eq!(sky.faces[CubeFace::NegX.index()], material_texture);
    assert_eq!(vfs.reads(BODY_TEX), 1);
    // South (+Z) is missing: a white stand-in and one line.
    assert_eq!(face(CubeFace::PosZ), Some(&TextureData::solid([255; 4])));
    assert_eq!(skipped_mentions(&scene, "missing.tex"), 1);
    // No East (+X) and no Floor (-Y) face: those show the tint alone.
    assert_eq!(face(CubeFace::PosX), None);
    assert_eq!(face(CubeFace::NegY), None);
    // The ceiling (+Y) keeps its block format.
    assert_eq!(
        face(CubeFace::PosY).map(|t| t.format),
        Some(TexelFormat::Bc1)
    );
    assert_eq!(sky.tint, sky::tint(SKY_COLOR));
}

#[test]
fn the_sky_is_turned_by_its_entitys_rotation_and_keeps_its_extent_and_viewer_height() {
    let (scene, _) = load(&CountingVfs::new(&sky_files()));
    let sky = scene.sky.unwrap();
    // The stored rotation, normalised; the position (100, -50, 7) is not used anywhere.
    assert!(
        sky.rotation
            .abs_diff_eq(Quat::from_rotation_y(SKY_TURN.to_radians()), 1e-6),
        "{:?}",
        sky.rotation
    );
    assert!((yaw_of(sky.rotation).to_degrees() - SKY_TURN).abs() < 1e-4);
    // The entity's size 48 is the cube's edge: its faces stand 24 from the centre (T04-069).
    assert_eq!((sky.size, sky.viewer_height), (24.0, -2.5));
    assert_eq!(skipped_mentions(&scene, "sky:"), 0);
}

fn test_sky(rotation: Quat, size: f32, viewer_y: f32) -> Sky {
    Sky {
        serial: 1,
        name: String::new(),
        faces: Default::default(),
        texture: None,
        color: 0x00FF_FFFF,
        size,
        viewer_y,
        flag_4: 1.0,
        flag_5: None,
        viewer_value: None,
        rotation,
        translation: Vec3::new(1.0e4, -3.7e4, 5.0),
    }
}

#[test]
fn an_unusable_sky_placement_is_replaced_with_a_line_each() {
    let mut skipped = Vec::new();
    let turned = Quat::from_rotation_y(-110f32.to_radians());
    let (rotation, size, height) = sky_placement(&test_sky(turned, 64.0, 4.52), &mut skipped);
    assert!(rotation.abs_diff_eq(turned, 1e-6));
    assert_eq!((size, height, skipped.len()), (64.0, 4.52, 0));

    let broken = test_sky(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), -1.0, f32::NAN);
    let (rotation, size, height) = sky_placement(&broken, &mut skipped);
    assert_eq!(
        (rotation, size, height),
        (Quat::IDENTITY, SkyData::UNPLACED_SIZE, 0.0)
    );
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    let nan = test_sky(Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0), f32::INFINITY, 0.0);
    assert_eq!(sky_placement(&nan, &mut skipped).0, Quat::IDENTITY);
    assert_eq!(skipped.len(), 5, "{skipped:?}");
}

fn marker(serial: u32, x: f32, next: Option<usize>) -> Marker {
    Marker {
        serial,
        name: format!("m{serial}"),
        rotation: Quat::from_rotation_y(f32::from(serial as u8)),
        translation: Vec3::new(x, 0.0, 0.0),
        next,
    }
}

fn chain_world(spawn_markers: Vec<Marker>, first_chapter: Option<usize>) -> World {
    World {
        vis_boxes: Vec::new(),
        vis_effects: Vec::new(),
        vis_things: Vec::new(),
        gravity: Vec3::new(0.0, -30.0, 0.0),
        entity_count: 0,
        static_models: Vec::new(),
        spawn_markers,
        // The list order is 10, 11, 12, 13; the chain 12 -> 10 -> 13; 11 is off the chain.
        chapters: vec![
            marker(10, 0.0, Some(3)),
            marker(11, 1.0, None),
            marker(12, 2.0, Some(0)),
            marker(13, 3.0, None),
        ],
        first_chapter,
        sky: None,
        lightmap_counts: Default::default(),
        embedded_models: Vec::new(),
        hazes: Vec::new(),
        blooms: Vec::new(),
        flares: Vec::new(),
        nav_mesh: None,
        crumbs: Vec::new(),
        lights: Vec::new(),
    }
}

fn serials(markers: &[&Marker]) -> Vec<u32> {
    markers.iter().map(|m| m.serial).collect()
}

#[test]
fn single_player_starts_at_the_chains_first_chapter_and_follows_the_chain() {
    let world = chain_world(Vec::new(), Some(2));
    assert_eq!(serials(&start_markers(&world)), [12, 10, 13]);
}

#[test]
fn deathmatch_keeps_its_spawn_markers() {
    let world = chain_world(vec![marker(1, 9.0, None), marker(2, 8.0, None)], Some(2));
    assert_eq!(serials(&start_markers(&world)), [1, 2]);
}

#[test]
fn without_a_chain_the_chapters_keep_their_list_order() {
    let world = chain_world(Vec::new(), None);
    assert_eq!(serials(&start_markers(&world)), [10, 11, 12, 13]);
}

#[test]
fn the_marked_corner_of_a_game_face_lands_where_the_convention_puts_it() {
    // The game's North image is upright seen from inside, so its top-left texel is the
    // north-west corner at the top: (-X, +Y, -Z). In the convention, texel (0, 0) of the face is
    // at forward - right - down.
    let vfs = CountingVfs::new(&sky_files());
    let (scene, _) = load(&vfs);
    let sky = scene.sky.unwrap();
    let b = CubeFace::NegZ.basis();
    assert_eq!(b.forward - b.right - b.down, Vec3::new(-1.0, 1.0, -1.0));
    let north = &scene.textures[sky.faces[CubeFace::NegZ.index()].unwrap() as usize];
    assert_eq!(
        &north.mips[0][..4],
        &[255, 0, 0, 255],
        "the mark stays at texel (0, 0)"
    );
}

/// Glass refracts; so does water, which keeps its own look.
#[test]
fn a_refracting_preset_is_glass_unless_it_is_water() {
    let config = |args_class: &str| ss2_format_mtr::ShaderConfig {
        shader: ss2_format_mtr::ShaderClass::Refraction,
        platform_mask: 3,
        args_class: args_class.to_owned(),
        common: Vec::new(),
        params: Vec::new(),
        modifiers: Vec::new(),
    };
    let preset = |classes: &[&str]| ss2_format_mtr::Material {
        id: 1,
        configs: classes.iter().map(|c| config(c)).collect(),
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    assert!(is_glass(&preset(&["CRefractionShaderArgs"])));
    assert!(!is_glass(&preset(&[
        "CRefractionShaderArgs",
        "CWaterShaderArgs"
    ])));
    assert!(!is_glass(&preset(&["CShadeShaderArgs"])));
}

/// A terrain config as `1_1_Jungle`'s ground has it: a mask over UV map 3, four layers and one shade over map 4.
fn terrain_material() -> Material {
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let mut params = vec![
        (1, tex("Mask.tex")),
        (2, Param::UvMap(3)),
        (3, Param::Float(1.0)),
        (4, Param::Float(1.0)),
        (5, Param::Float(0.0)),
        (6, Param::Float(0.0)),
    ];
    for (group, stretch, colour) in [
        (10, 30.0, 0xFF6E_6E45_u32),
        (20, 150.0, 0xFF7F_7F7F),
        (30, 150.0, 0xFF7F_7F7F),
        (40, 70.0, 0xFF55_5A4E),
    ] {
        params.extend([
            (group, tex(&format!("Layer{group}.tex"))),
            (group + 1, Param::UvMap(4)),
            (group + 2, Param::Float(stretch)),
            (group + 3, Param::Float(stretch * 2.0 / 3.0)),
            (group + 4, Param::Float(0.0)),
            (group + 5, Param::Float(0.25)),
            (group + 6, Param::Color(colour)),
        ]);
    }
    params.extend([
        (28, Param::Float(90.0)),
        (50, Param::Texture(TextureRef::None)),
        (60, tex("Stain.tex")),
        (61, Param::UvMap(4)),
        (62, Param::Float(2.0)),
        (63, Param::Float(2.0)),
    ]);
    Material {
        id: 9,
        configs: vec![ShaderConfig {
            shader: ShaderClass::Terrain,
            platform_mask: 0xFFFF_FFFF,
            args_class: "CTerrainShaderArgs".into(),
            common: Vec::new(),
            params,
            modifiers: Vec::new(),
        }],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    }
}

/// T04-080: an animated model's glass surface refracts as a static one does, its mask on its own UV map.
#[test]
fn an_animated_glass_surface_gets_the_refraction_material() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let material = ss2_format_mtr::Material {
        id: 1,
        configs: vec![ss2_format_mtr::ShaderConfig {
            shader: ss2_format_mtr::ShaderClass::Refraction,
            platform_mask: 3,
            args_class: "CRefractionShaderArgs".to_owned(),
            common: Vec::new(),
            params: vec![
                (11, tex("Bump.tex")),
                (12, Param::UvMap(2)),
                (20, tex("Mask.tex")),
                (21, Param::UvMap(3)),
            ],
            modifiers: Vec::new(),
        }],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let (id, uv_map, mask_map) = ids(&loader.skinned_materials(Some(&material))[0]);
    assert_eq!((uv_map, mask_map), (Some(2), Some(3)));
    assert!(loader.materials[id as usize].refraction.is_some());
}

/// T04-144: the layers from the third on count only while each before them has a texture.
#[test]
fn a_terrain_layer_after_an_empty_one_is_not_drawn() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let mut material = terrain_material();
    for (member, value) in &mut material.configs[0].params {
        if *member == 30 {
            *value = Param::Texture(TextureRef::None);
        }
    }
    let id = loader.material(Some(&material)).material;
    let look = loader.materials[id as usize].layered.as_ref().unwrap();
    let drawn = look.layers.map(|l| l.is_some());
    assert_eq!(drawn, [true, true, false, false, false]);
}

#[test]
fn a_terrain_material_becomes_layered() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let material = terrain_material();
    let (id, uv_map, _) = ids(&loader.material(Some(&material)));
    assert_eq!(uv_map, Some(4));
    assert_eq!(mask_uv_map(&material), Some(3));
    let data = &loader.materials[id as usize];
    // Paths are kept lower case.
    let names: Vec<&str> = loader.texture_paths.iter().map(VfsPath::as_str).collect();
    let name = |t: u32| names[t as usize];
    // The first layer stays the base texture.
    assert_eq!(data.base_texture.map(name), Some("layer10.tex"));
    let look = data.layered.as_ref().unwrap();
    assert_eq!(name(look.mask), "mask.tex");
    assert_eq!(look.mask_uv, [1.0, 1.0, 0.0, 0.0]);
    // T04-148: the second layer lies turned by a quarter, the third straight.
    assert_eq!(look.turns, [90.0, 0.0]);
    let first = look.layers[0].unwrap();
    assert_eq!(first.uv, [30.0, 20.0, 0.0, 0.25]);
    assert_eq!(
        first.colour,
        [
            0x6E as f32 / 255.0,
            0x6E as f32 / 255.0,
            0x45 as f32 / 255.0,
            1.0
        ]
    );
    assert_eq!(look.layers.iter().flatten().count(), 4);
    assert!(look.layers[4].is_none());
    assert_eq!(look.shades[0].map(|s| name(s.texture)), Some("stain.tex"));
    assert_eq!(look.shades[0].unwrap().uv, [2.0, 2.0, 0.0, 0.0]);
    assert!(look.shades[1].is_none());
    assert!(look.animation.is_none());
    // The same config again is the same scene material.
    assert_eq!(loader.material(Some(&material)).material, id);
    // Modifiers on a drawn layer's and the shade's tiling run; one on the empty fifth layer is left out.
    let line = |target: &str| ss2_format_mtr::Modifier {
        class: "CFloatGraphShaderModifier".into(),
        value: None,
        target: target.into(),
        source: String::new(),
        period: Some(5.0),
        gradient: Vec::new(),
        graph: Some(ss2_format_mtr::Graph {
            kind: ss2_format_mtr::GraphKind::Linear { frequency: 1.0 },
            stretch: [1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, -1.0]],
        }),
    };
    let mut moving = terrain_material();
    moving.configs[0].modifiers = vec![
        line("2 layer offset V"),
        line("5 layer offset U"),
        line("1 shade offset U"),
    ];
    let id = loader.material(Some(&moving)).material;
    let look = loader.materials[id as usize].layered.as_ref().unwrap();
    let targets: Vec<LayeredTarget> = look
        .animation
        .as_ref()
        .unwrap()
        .tracks
        .iter()
        .map(|t| t.target)
        .collect();
    assert_eq!(
        targets,
        [
            LayeredTarget {
                texture: 1,
                value: 3
            },
            LayeredTarget {
                texture: 5,
                value: 2
            }
        ]
    );
}

#[test]
fn a_water_material_becomes_water() {
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let config = |shader, class: &str, params| ShaderConfig {
        shader,
        platform_mask: 0xFFFF_FFFF,
        args_class: class.into(),
        common: Vec::new(),
        params,
        modifiers: Vec::new(),
    };
    // A preset's refraction config comes first; the water config is the look, the refraction drawn under it.
    let material = Material {
        id: 4,
        configs: vec![
            config(
                ShaderClass::Refraction,
                "CRefractionShaderArgs",
                vec![(11, tex("Bend.tex")), (12, Param::UvMap(4))],
            ),
            config(
                ShaderClass::Water,
                "CWaterShaderArgs",
                vec![
                    (1, Param::Color(0x9BA2_C193)),
                    (2, tex("Shine.tex")),
                    (3, Param::Float(0.2)),
                    (10, tex("RiverMask.tex")),
                    (11, Param::UvMap(3)),
                    (20, tex("Ripples.tex")),
                    (21, Param::UvMap(4)),
                    (22, Param::Float(2.0)),
                    (23, Param::Float(2.0)),
                    (6, Param::Float(1000.0)),
                    (7, Param::Float(1.0)),
                    (8, Param::Float(0.95)),
                    (28, Param::Float(0.8)),
                    (30, Param::Float(0.15)),
                    (31, Param::Float(1.0)),
                    (42, Param::Float(30.0)),
                ],
            ),
        ],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    // `1_2_ApproachingVillage`'s river: its first wave travels, its bump map scrolls; a target the water has not is
    // left out.
    let ramp = |target: &str, period: f32, to: f32| ss2_format_mtr::Modifier {
        class: "CFloatGraphShaderModifier".into(),
        value: None,
        target: target.into(),
        source: String::new(),
        period: Some(period),
        gradient: Vec::new(),
        graph: Some(ss2_format_mtr::Graph {
            kind: ss2_format_mtr::GraphKind::Ramp,
            stretch: [1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, to]],
        }),
    };
    let mut material = material;
    material.configs[1].modifiers = vec![
        ramp("1 wave offset", 5.0, 1.0),
        ramp("bump offset V", 30.0, -1.0),
        ramp("fade start", 1.0, 1.0),
    ];
    let (id, uv_map, _) = ids(&loader.material(Some(&material)));
    assert_eq!(uv_map, Some(4));
    assert_eq!(mask_uv_map(&material), Some(3));
    let data = &loader.materials[id as usize];
    let names: Vec<&str> = loader.texture_paths.iter().map(VfsPath::as_str).collect();
    let name = |t: u32| names[t as usize];
    let look = data.water.as_ref().unwrap();
    assert!(data.layered.is_none());
    assert_eq!(name(look.reflection), "shine.tex");
    assert_eq!(look.mask.map(|m| name(m.texture)), Some("rivermask.tex"));
    let bump = look.bump.unwrap();
    assert_eq!(name(bump.texture), "ripples.tex");
    assert_eq!(bump.uv, [2.0, 2.0, 0.0, 0.0]);
    assert_eq!(
        look.colour,
        [
            0xA2 as f32 / 255.0,
            0xC1 as f32 / 255.0,
            0x93 as f32 / 255.0,
            0x9B as f32 / 255.0
        ]
    );
    assert_eq!(look.fresnel, 0.2);
    // T04-078: the refraction config is read too, drawn under the surface.
    let refraction = data.refraction.as_ref().unwrap();
    assert_eq!(refraction.bump.map(|b| name(b.texture)), Some("bend.tex"));
    assert_eq!(data.textures().count(), 4);
    assert_eq!(
        (
            look.flatness,
            look.wave_strength,
            look.ripple,
            look.scattering
        ),
        (1000.0, 1.0, 0.95, 0.8)
    );
    assert_eq!(look.waves[0], [0.15, 1.0, 0.0, 0.0]);
    assert_eq!(look.waves[1], [0.0, 1.0, 30.0, 0.0]);
    let tracks = &look.animation.as_ref().unwrap().tracks;
    let targets: Vec<WaterTarget> = tracks.iter().map(|t| t.target).collect();
    assert_eq!(
        targets,
        [
            WaterTarget::Wave { wave: 0, value: 3 },
            WaterTarget::BumpOffset { axis: 1 }
        ]
    );
    assert_eq!(tracks[1].period, 30.0);
}

#[test]
fn the_water_and_terrain_argument_names_are_read() {
    assert_eq!(
        water_target("4 wave direction"),
        Some(WaterTarget::Wave { wave: 3, value: 2 })
    );
    assert_eq!(
        water_target("bump stretch U"),
        Some(WaterTarget::BumpStretch { axis: 0 })
    );
    assert_eq!(water_target("5 wave offset"), None);
    assert_eq!(water_target("bump ofset V"), None, "a misspelt name");
    assert_eq!(
        layered_target("2 layer offset V"),
        Some(LayeredTarget {
            texture: 1,
            value: 3
        })
    );
    assert_eq!(
        layered_target("1 shade stretch U"),
        Some(LayeredTarget {
            texture: 5,
            value: 0
        })
    );
    assert_eq!(layered_target("6 layer offset U"), None);
    assert_eq!(layered_target("1 layer rotation"), None);
    assert_eq!(layered_target("1 offset V"), None);
}

#[test]
fn append_uv_stream_takes_the_named_map() {
    use ss2_format_bmf::MaterialRef;
    let surface = Surface {
        indices: vec![0, 1, 2],
        positions: vec![[7.0, 8.0, 9.0]; 3],
        normals: vec![[0.0, 1.0, 0.0]; 3],
        tangents: None,
        uv_sets: vec![
            vec![[0.5, 0.5]; 3],
            vec![[2.0, f32::NAN], [3.0, 1.0], [4.0, 1.0]],
        ],
        uv_map_ids: vec![3, 4],
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    };
    let mut uvs = Vec::new();
    append_uv_stream(&mut uvs, &surface, Some(4));
    assert_eq!(uvs, [[0.0, 0.0], [3.0, 1.0], [4.0, 1.0]]);
    // A map the surface lacks is read at the vertices' positions, as the original does (T04-138).
    append_uv_stream(&mut uvs, &surface, Some(7));
    assert_eq!(&uvs[3..], &[[7.0, 8.0]; 3]);
}

/// A shade config like the zap gun's nozzle (T04-067): full bright, a gradient on its constant colour, a mapped base
/// texture, three shade textures (one on a second UV map, one on a third) and an additive blend.
#[test]
fn a_shade_material_carries_its_own_look() {
    use ss2_format_mtr::{Modifier, ShaderClass, ShaderConfig};
    use ss2_render_api::particles::ParticleBlend;
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let mut params = vec![
        (1, Param::Color(0xFF8C_8C8C)),
        (6, Param::Color(0x00FF_FFFF)),
        (10, tex("Logo.tex")),
        (11, Param::UvMap(3)),
        (12, Param::Float(2.0)),
        (13, Param::Float(2.0)),
        (14, Param::Float(0.5)),
        (15, Param::Float(0.25)),
        (17, Param::Float(0.0)),
    ];
    for (group, map) in [(20, 3), (30, 5), (40, 7)] {
        params.extend([
            (group, tex(&format!("Noise{group}.tex"))),
            (group + 1, Param::UvMap(map)),
            (group + 2, Param::Float(0.5)),
            (group + 3, Param::Float(0.5)),
            (group + 4, Param::Float(0.1)),
            (group + 5, Param::Float(0.0)),
        ]);
    }
    let material = Material {
        id: 4,
        configs: vec![ShaderConfig {
            shader: ShaderClass::Shade,
            platform_mask: 3,
            args_class: "CShadeShaderArgs".into(),
            common: vec![(1, Param::BlendType(503)), (8, Param::Bool(true))],
            params,
            modifiers: vec![Modifier {
                class: "CGradientShaderModifier".into(),
                value: None,
                target: "constant color".into(),
                source: String::new(),
                period: Some(0.3),
                gradient: vec![(0.0, 0xFFDE_8110), (1.0, 0xFF00_0000)],
                graph: None,
            }]
            .into_iter()
            .chain(
                ["1 offset V", "3 offset U", "diffuse offset V"].map(|target| Modifier {
                    class: "CFloatGraphShaderModifier".into(),
                    value: None,
                    target: target.into(),
                    source: String::new(),
                    period: Some(2.0),
                    gradient: Vec::new(),
                    graph: Some(ss2_format_mtr::Graph {
                        kind: ss2_format_mtr::GraphKind::Ramp,
                        stretch: [1.0, 1.0],
                        points: vec![[0.0, 0.0], [1.0, -1.0]],
                    }),
                }),
            )
            .collect(),
        }],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let (id, uv_map, second) = ids(&loader.material(Some(&material)));
    assert_eq!(uv_map, Some(3));
    // T04-072: the first shade texture on another UV map names the part's second coordinates.
    assert_eq!(second, Some(5));
    let data = &loader.materials[id as usize];
    assert_eq!(data.alpha, AlphaMode::Blend);
    let look = data.shade.as_ref().expect("a shade look");
    assert!(look.full_bright);
    assert_eq!(look.blend, ParticleBlend::Additive);
    // The gradient's first colour, not the stored one.
    assert_eq!(look.colour[0], 0xDE as f32 / 255.0);
    assert_eq!(look.colour[2], 0x10 as f32 / 255.0);
    assert_eq!(look.base_uv, [2.0, 0.0, 0.5, 0.0, 2.0, 0.25]);
    let names: Vec<&str> = loader.texture_paths.iter().map(VfsPath::as_str).collect();
    let shades: Vec<&str> = look
        .shades
        .iter()
        .flatten()
        .map(|l| names[l.texture as usize])
        .collect();
    // The group on UV map 5 is read on the second coordinates, the one on map 7 (T04-086) on the third ones; no add
    // colour, so no add texture.
    assert_eq!(shades, ["noise20.tex", "noise30.tex", "noise40.tex"]);
    assert_eq!(look.second_uv, [false, true, false, false]);
    assert_eq!(look.third_uv, [false, false, true, false]);
    assert_eq!(look.shades[0].unwrap().uv, [0.5, 0.5, 0.1, 0.0]);
    assert!(look.add.is_none());
    // The gradient pulses the colour, the graphs move the textures their names say (`.20` the first shade texture,
    // `.40` the third); a name the shade class does not have moves nothing.
    use ss2_render_api::material_animation::{ShadeLayer, ShadeTarget};
    let animation = look.animation.as_ref().expect("the modifiers animate it");
    let targets: Vec<ShadeTarget> = animation.tracks.iter().map(|t| t.target).collect();
    assert_eq!(
        targets,
        [
            ShadeTarget::Colour,
            ShadeTarget::Offset {
                layer: ShadeLayer::Shade(0),
                axis: 1
            },
            ShadeTarget::Offset {
                layer: ShadeLayer::Shade(2),
                axis: 0
            },
        ]
    );
    assert_eq!(animation.base, ([2.0, 2.0], [0.5, 0.25], 0.0));
}

/// T04-072: a part drawn with a shade material whose shade texture is on another UV map than the base texture's (the
/// palms' gradients) carries that map's coordinates as its second ones.
#[test]
fn a_part_carries_its_shade_texture_s_own_coordinates() {
    use ss2_format_bmf::MaterialRef;
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let material = |gradient_map: u32| Material {
        id: 4,
        configs: vec![ShaderConfig {
            shader: ShaderClass::Shade,
            platform_mask: 3,
            args_class: "CShadeShaderArgs".into(),
            common: vec![(1, Param::BlendType(500))],
            params: vec![
                (10, tex("Palm.tex")),
                (11, Param::UvMap(8)),
                (20, tex("Gradient.tex")),
                (21, Param::UvMap(gradient_map)),
            ],
            modifiers: Vec::new(),
        }],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let surface = Surface {
        indices: vec![0, 1, 2],
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 1.0, 0.0]; 3],
        tangents: None,
        uv_sets: vec![
            vec![[0.1, 0.1], [0.2, 0.2], [0.3, 0.3]],
            vec![[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]],
            vec![[5.0, 5.0]; 3],
        ],
        uv_map_ids: vec![8, 6, 7],
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    };
    let (parts, left_out) =
        loader.parts(std::slice::from_ref(&surface), &[Some(material(6))], None);
    assert!(left_out.is_empty(), "{left_out:?}");
    let part = &parts[0];
    let uvs: Vec<[f32; 2]> = part.mesh.vertices.iter().map(|v| v.uv).collect();
    assert_eq!(
        uvs,
        [[0.1, 0.1], [0.2, 0.2], [0.3, 0.3]],
        "the base texture's"
    );
    assert_eq!(
        part.mask_uvs.as_deref(),
        Some(&[[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]][..]),
        "the gradient's"
    );
    let look = loader.materials[part.material as usize]
        .shade
        .as_ref()
        .unwrap();
    assert_eq!(look.second_uv, [true, false, false, false]);
    assert!(look.shades[0].is_some());
    // On the base texture's own map there are no second coordinates.
    let (parts, _) = loader.parts(std::slice::from_ref(&surface), &[Some(material(8))], None);
    assert!(parts[0].mask_uvs.is_none());
    let look = loader.materials[parts[0].material as usize]
        .shade
        .as_ref()
        .unwrap();
    assert_eq!(look.second_uv, [false; 4]);
    assert!(look.shades[0].is_some());
}

/// T04-086: a shade texture on a third UV map (the stain `Stain06`) is read on the part's third coordinates, next to
/// one on a second map on its second ones.
#[test]
fn a_part_carries_a_third_set_of_coordinates_for_a_third_uv_map() {
    use ss2_format_bmf::MaterialRef;
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let material = Material {
        id: 4,
        configs: vec![ShaderConfig {
            shader: ShaderClass::Shade,
            platform_mask: 3,
            args_class: "CShadeShaderArgs".into(),
            common: vec![(1, Param::BlendType(500))],
            params: vec![
                (10, tex("Wall.tex")),
                (11, Param::UvMap(8)),
                (20, tex("Gradient.tex")),
                (21, Param::UvMap(6)),
                (30, tex("Stain.tex")),
                (31, Param::UvMap(7)),
            ],
            modifiers: Vec::new(),
        }],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let surface = Surface {
        indices: vec![0, 1, 2],
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 1.0, 0.0]; 3],
        tangents: None,
        uv_sets: vec![
            vec![[0.1, 0.1], [0.2, 0.2], [0.3, 0.3]],
            vec![[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]],
            vec![[5.0, 5.0], [6.0, 6.0], [7.0, 7.0]],
        ],
        uv_map_ids: vec![8, 6, 7],
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    };
    let (parts, left_out) = loader.parts(std::slice::from_ref(&surface), &[Some(material)], None);
    assert!(left_out.is_empty(), "{left_out:?}");
    let part = &parts[0];
    assert_eq!(
        part.mask_uvs.as_deref(),
        Some(&[[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]][..]),
        "the gradient's"
    );
    assert_eq!(
        part.third_uvs.as_deref(),
        Some(&[[5.0, 5.0], [6.0, 6.0], [7.0, 7.0]][..]),
        "the stain's"
    );
    let look = loader.materials[part.material as usize]
        .shade
        .as_ref()
        .unwrap();
    assert_eq!(look.second_uv, [true, false, false, false]);
    assert_eq!(look.third_uv, [false, true, false, false]);
    assert!(look.shades[0].is_some() && look.shades[1].is_some());
}

/// T04-084: a later shade config drawn as a pass reads its shade texture on another UV map on the part's second
/// coordinates, naming that map when the config drawn first needs none.
#[test]
fn a_shade_pass_reads_its_texture_on_the_second_coordinates() {
    use ss2_format_bmf::MaterialRef;
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    use ss2_render_api::scene_data::PassProgram;
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let config = |params: Vec<(u32, Param)>| ShaderConfig {
        shader: ShaderClass::Shade,
        platform_mask: 3,
        args_class: "CShadeShaderArgs".into(),
        common: vec![(1, Param::BlendType(500))],
        params,
        modifiers: Vec::new(),
    };
    let material = |stain_map: u32| Material {
        id: 4,
        configs: vec![
            config(vec![(10, tex("Bark.tex")), (11, Param::UvMap(8))]),
            config(vec![
                (10, tex("Bark.tex")),
                (11, Param::UvMap(8)),
                (20, tex("Stain.tex")),
                (21, Param::UvMap(stain_map)),
            ]),
        ],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let surface = Surface {
        indices: vec![0, 1, 2],
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 1.0, 0.0]; 3],
        tangents: None,
        uv_sets: vec![
            vec![[0.1, 0.1], [0.2, 0.2], [0.3, 0.3]],
            vec![[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]],
        ],
        uv_map_ids: vec![8, 6],
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    };
    let pass_look = |loader: &Loader<'_>, material: u32| {
        let data = &loader.materials[material as usize];
        assert_eq!(data.shade.as_ref().unwrap().second_uv, [false; 4]);
        match &data.passes[..] {
            [p] => match &p.program {
                PassProgram::Shade(s) => s.clone(),
                other => panic!("a shade pass, not {other:?}"),
            },
            other => panic!("one pass, not {other:?}"),
        }
    };
    let (parts, left_out) =
        loader.parts(std::slice::from_ref(&surface), &[Some(material(6))], None);
    assert!(left_out.is_empty(), "{left_out:?}");
    assert_eq!(
        parts[0].mask_uvs.as_deref(),
        Some(&[[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]][..]),
        "the stain's"
    );
    let look = pass_look(&loader, parts[0].material);
    assert_eq!(look.second_uv, [true, false, false, false]);
    assert!(look.shades[0].is_some());
    // On the base texture's own map: no second coordinates, the stain read on the mesh's own.
    let (parts, _) = loader.parts(std::slice::from_ref(&surface), &[Some(material(8))], None);
    assert!(parts[0].mask_uvs.is_none());
    let look = pass_look(&loader, parts[0].material);
    assert_eq!(look.second_uv, [false; 4]);
    assert!(look.shades[0].is_some());
}

#[test]
fn a_shade_mapping_turns_about_the_texture_s_centre() {
    use ss2_render_api::scene_data::ShadeMaterial;
    let at = |m: [f32; 6], u: f32, v: f32| (m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5]);
    assert_eq!(
        ShadeMaterial::mapping([1.0, 1.0], [0.0, 0.0], 0.0),
        ShadeMaterial::IDENTITY_UV
    );
    let turned = ShadeMaterial::mapping([1.0, 1.0], [0.0, 0.0], 90.0);
    let (u, v) = at(turned, 0.5, 0.5);
    assert!((u - 0.5).abs() < 1e-6 && (v - 0.5).abs() < 1e-6);
    let (u, v) = at(turned, 1.0, 0.5);
    assert!((u - 0.5).abs() < 1e-6 && (v - 1.0).abs() < 1e-6, "{u} {v}");
}

/// T04-082: a preset whose first config is a specular one (the tank's body, `mtr.md` "Test vector") or a reflection one
/// is drawn by that config's own program in place of its plain base texture, and every config after it over it, on the
/// coordinates of its first texture.
#[test]
fn a_first_specular_or_reflection_config_is_drawn_by_its_own_program() {
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    use ss2_render_api::scene_data::PassProgram;
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let config = |shader, class: &str, params| ShaderConfig {
        shader,
        platform_mask: 0x3,
        args_class: class.into(),
        common: Vec::new(),
        params,
        modifiers: Vec::new(),
    };
    let preset = |configs| Material {
        id: 3,
        configs,
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let tank = preset(vec![config(
        ShaderClass::Specular,
        "CSpecularShaderArgs",
        vec![
            (1, Param::Float(0.5)),
            (8, Param::Float(30.0)),
            (9, Param::Color(0xFF7F_7F7F)),
            (10, Param::Texture(TextureRef::None)),
            (11, Param::UvMap(0)),
            (20, Param::Color(0xFF7B_6840)),
            (21, tex("Body.tex")),
            (22, Param::UvMap(1)),
        ],
    )]);
    let (id, uv_map, _) = ids(&loader.material(Some(&tank)));
    assert_eq!(uv_map, Some(1), "the diffuse map's coordinates");
    let data = loader.materials[id as usize].clone();
    data.validate().unwrap();
    let names: Vec<String> = loader
        .texture_paths
        .iter()
        .map(|p| p.as_str().to_owned())
        .collect();
    // The plain base texture stays as a stand-in.
    assert_eq!(
        data.base_texture.map(|t| names[t as usize].as_str()),
        Some("body.tex")
    );
    let [first] = data.passes.as_slice() else {
        panic!("one pass: {:?}", data.passes);
    };
    assert!(first.replaces_base);
    assert_eq!(first.texture, data.base_texture);
    let PassProgram::Specular(s) = &first.program else {
        panic!("a specular pass: {first:?}");
    };
    assert_eq!(s.power, 30.0);
    assert_eq!(s.colour[0], 0x7B as f32 / 255.0);
    assert!(s.detail.is_none());

    // A reflection first, a shade config after it: the shade config is a pass over the reflection, though the
    // stand-in draws its texture.
    let chrome = preset(vec![
        config(
            ShaderClass::Reflection,
            "CReflectionShaderArgs",
            vec![
                (2, tex("Cube.tex")),
                (20, tex("Bump.tex")),
                (21, Param::UvMap(4)),
            ],
        ),
        config(
            ShaderClass::Shade,
            "CShadeShaderArgs",
            vec![(10, tex("Paint.tex")), (11, Param::UvMap(4))],
        ),
    ]);
    let (id, uv_map, _) = ids(&loader.material(Some(&chrome)));
    assert_eq!(uv_map, Some(4));
    let data = &loader.materials[id as usize];
    let kinds: Vec<(bool, &str)> = data
        .passes
        .iter()
        .map(|p| {
            let kind = match p.program {
                PassProgram::Shade(_) => "shade",
                PassProgram::Specular(_) => "specular",
                PassProgram::Reflection(_) => "reflection",
                PassProgram::NormalMapped(_) => "normal-mapped",
            };
            (p.replaces_base, kind)
        })
        .collect();
    assert_eq!(kinds, [(true, "reflection"), (false, "shade")]);

    // A shade config first keeps its plain draw: no pass replaces it.
    let plain = preset(vec![config(
        ShaderClass::Shade,
        "CShadeShaderArgs",
        vec![(10, tex("Paint.tex")), (11, Param::UvMap(4))],
    )]);
    let id = loader.material(Some(&plain)).material;
    assert!(loader.materials[id as usize].passes.is_empty());

    // T04-106, T04-134: a normal-mapped (pixelight) config after the first is a pass of its own program, on the mesh's
    // coordinates only.
    let windows = preset(vec![
        config(
            ShaderClass::Reflection,
            "CReflectionShaderArgs",
            vec![
                (2, tex("Cube.tex")),
                (20, tex("Bump.tex")),
                (21, Param::UvMap(4)),
            ],
        ),
        config(
            ShaderClass::PolyBump,
            "CPixelightShaderArgs",
            vec![
                (1, Param::Color(0xFF7F_7F7F)),
                (10, tex("Windows.tex")),
                (11, Param::UvMap(4)),
            ],
        ),
        config(
            ShaderClass::PolyBump,
            "CPixelightShaderArgs",
            vec![(10, tex("Elsewhere.tex")), (11, Param::UvMap(2))],
        ),
    ]);
    let id = loader.material(Some(&windows)).material;
    let kinds: Vec<(bool, &str)> = loader.materials[id as usize]
        .passes
        .iter()
        .map(|p| match p.program {
            PassProgram::Shade(_) => (p.replaces_base, "shade"),
            PassProgram::Specular(_) => (p.replaces_base, "specular"),
            PassProgram::Reflection(_) => (p.replaces_base, "reflection"),
            PassProgram::NormalMapped(_) => (p.replaces_base, "normal-mapped"),
        })
        .collect();
    assert_eq!(
        kinds,
        [(true, "reflection"), (false, "normal-mapped")],
        "the pixelight config on the mesh's map; the one on another map is left out"
    );
}

/// T04-134: a first normal-mapped config is drawn by its own program in place of the plain draw, with the original's
/// clamps and defaults, and with its modifiers.
#[test]
fn a_normal_mapped_config_is_drawn_by_its_own_program() {
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |n: &str| Param::Texture(TextureRef::External(n.into()));
    let material = |params: Vec<(u32, Param)>| Material {
        id: 3,
        physical: ss2_format_mtr::PhysicalMaterial::None,
        configs: vec![ShaderConfig {
            shader: ShaderClass::PolyBump,
            args_class: "CPixelightShaderArgs".into(),
            platform_mask: 1,
            params,
            common: vec![],
            modifiers: vec![],
        }],
    };
    let wall = material(vec![
        (5, Param::Float(3.0)),
        (10, tex("Wall.tex")),
        (11, Param::UvMap(4)),
        (20, tex("Wall_nm.tex")),
        (21, Param::UvMap(4)),
        (22, Param::Float(2.0)),
        (30, tex("Wall_h.tex")),
        (31, Param::Float(0.5)),
        (40, Param::Color(0xFFFF_0000)),
        (42, Param::Float(500.0)),
    ]);
    let (id, uv, _) = ids(&loader.material(Some(&wall)));
    assert_eq!(uv, Some(4));
    let [pass] = &loader.materials[id as usize].passes[..] else {
        panic!("one pass");
    };
    assert!(pass.replaces_base && pass.texture.is_some() && pass.is_valid());
    let PassProgram::NormalMapped(n) = &pass.program else {
        panic!("a normal-mapped pass, not {:?}", pass.program);
    };
    assert_eq!((n.bump_strength, n.power), (1.0, 127.0));
    assert_eq!(n.specular_colour, [1.0, 0.0, 0.0]);
    assert_eq!(n.normal.unwrap().uv, [2.0, 1.0, 0.0, 0.0]);
    let height = n.height.unwrap();
    assert!((height.scale - 0.02).abs() < 1e-6 && (height.bias + 0.01).abs() < 1e-6);
    assert_eq!(pass.textures().count(), 3);

    // Without a normal map there is nothing to bump or to offset.
    let plain = material(vec![
        (10, tex("Wall.tex")),
        (11, Param::UvMap(4)),
        (30, tex("Wall_h.tex")),
    ]);
    let id = loader.material(Some(&plain)).material;
    let PassProgram::NormalMapped(n) = &loader.materials[id as usize].passes[0].program else {
        panic!("a normal-mapped pass");
    };
    assert!(n.normal.is_none() && n.height.is_none() && n.animation.is_none());
    assert_eq!(n.power, 10.0);

    // T04-135: modifiers scroll its diffuse map and its normal map (a waterfall).
    let line = |target: &str| ss2_format_mtr::Modifier {
        class: "CFloatGraphShaderModifier".into(),
        value: None,
        target: target.into(),
        source: String::new(),
        period: Some(5.0),
        gradient: Vec::new(),
        graph: Some(ss2_format_mtr::Graph {
            kind: ss2_format_mtr::GraphKind::Linear { frequency: 1.0 },
            stretch: [1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, -1.0]],
        }),
    };
    let mut fall = wall;
    fall.configs[0].modifiers = vec![line("diffuse offset V"), line("normal offset V")];
    let id = loader.material(Some(&fall)).material;
    let data = &loader.materials[id as usize];
    assert!(data.shade.is_none());
    let PassProgram::NormalMapped(n) = &data.passes[0].program else {
        panic!("a normal-mapped pass");
    };
    let targets: Vec<ShadeTarget> = (n.animation.as_ref().unwrap().tracks.iter())
        .map(|t| t.target)
        .collect();
    let offset = |layer| ShadeTarget::Offset { layer, axis: 1 };
    assert_eq!(
        targets,
        [offset(ShadeLayer::Base), offset(ShadeLayer::Shade(0))]
    );
}

/// T04-083: a reflection config with a bump map and a height map (`.30`) is drawn by its parallax variant, with the
/// offset the bump power times the coefficient (`.31`, default 1) gives; without a bump map, or with a coefficient of
/// zero, it is the plain variant.
#[test]
fn a_reflection_with_a_height_map_is_the_parallax_variant() {
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    use ss2_render_api::scene_data::PassProgram;
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let reflection = |params: Vec<(u32, Param)>| ShaderConfig {
        shader: ShaderClass::Reflection,
        platform_mask: 0x3,
        args_class: "CReflectionShaderArgs".into(),
        common: Vec::new(),
        params,
        modifiers: Vec::new(),
    };
    let mut height_of = |params: Vec<(u32, Param)>| {
        let preset = Material {
            id: 3,
            configs: vec![reflection(params)],
            physical: ss2_format_mtr::PhysicalMaterial::None,
        };
        let id = loader.material(Some(&preset)).material;
        let data = loader.materials[id as usize].clone();
        let [pass] = data.passes.as_slice() else {
            panic!("one pass: {:?}", data.passes);
        };
        let PassProgram::Reflection(r) = &pass.program else {
            panic!("a reflection pass: {pass:?}");
        };
        r.height
    };
    let base = vec![
        (2, tex("Cube.tex")),
        (20, tex("Bump.tex")),
        (21, Param::UvMap(1)),
        (30, tex("Height.tex")),
    ];
    let h = height_of(base.clone()).expect("a height map");
    assert!((h.scale - 0.04).abs() < 1e-6 && (h.bias + 0.02).abs() < 1e-6);
    let mut strong = base.clone();
    strong.extend([(31, Param::Float(2.0)), (27, Param::Float(0.5))]);
    let h = height_of(strong).expect("a height map");
    assert!((h.scale - 0.04).abs() < 1e-6, "0.5 * 2 * 0.04");
    let mut none = base.clone();
    none.push((31, Param::Float(0.0)));
    assert!(height_of(none).is_none(), "a coefficient of zero");
    let no_bump: Vec<_> = base.into_iter().filter(|(m, _)| *m != 20).collect();
    assert!(height_of(no_bump).is_none(), "no bump map");
}

/// T04-119: a shade pass drawn after a specular first config whose base texture is on another UV map (the Prophecy
/// Stone of `1_1_jungle`: the painting `Prophecy_colors` on the `Drawing` map, laid over the stone's detail texture on
/// the `Stone` map) is drawn with the two exchanged: the detail texture is the pass's base on the mesh's own
/// coordinates and the painting a shade texture on the part's second ones.
#[test]
fn a_shade_pass_whose_base_is_on_another_map_swaps_with_its_layer_on_the_own_map() {
    use ss2_format_bmf::MaterialRef;
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    use ss2_render_api::scene_data::PassProgram;
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let specular = ShaderConfig {
        shader: ShaderClass::Shade,
        platform_mask: 3,
        args_class: "CSpecularShaderArgs".into(),
        common: vec![(1, Param::BlendType(500))],
        params: vec![
            (21, tex("Stone.tex")),
            (22, Param::UvMap(5)),
            (10, tex("Detail.tex")),
            (11, Param::UvMap(5)),
        ],
        modifiers: Vec::new(),
    };
    let painting = ShaderConfig {
        shader: ShaderClass::Shade,
        platform_mask: 3,
        args_class: "CShadeShaderArgs".into(),
        common: vec![(1, Param::BlendType(502))],
        params: vec![
            (10, tex("Painting.tex")),
            (11, Param::UvMap(3)),
            (20, tex("Detail.tex")),
            (21, Param::UvMap(5)),
            (22, Param::Float(10.0)),
            (23, Param::Float(10.0)),
        ],
        modifiers: Vec::new(),
    };
    let material = Material {
        id: 4,
        configs: vec![specular, painting],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let surface = Surface {
        indices: vec![0, 1, 2],
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 1.0, 0.0]; 3],
        tangents: None,
        uv_sets: vec![
            vec![[0.1, 0.1], [0.2, 0.2], [0.3, 0.3]],
            vec![[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]],
        ],
        uv_map_ids: vec![5, 3],
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    };
    let (parts, left_out) = loader.parts(std::slice::from_ref(&surface), &[Some(material)], None);
    assert!(left_out.is_empty(), "{left_out:?}");
    assert_eq!(
        parts[0].mask_uvs.as_deref(),
        Some(&[[0.0, 0.0], [0.0, 0.5], [0.0, 1.0]][..]),
        "the painting's coordinates are the part's second ones"
    );
    let data = &loader.materials[parts[0].material as usize];
    let [specular_pass, shade_pass] = &data.passes[..] else {
        panic!("a specular and a shade pass, not {:?}", data.passes);
    };
    assert!(specular_pass.replaces_base);
    let PassProgram::Shade(look) = &shade_pass.program else {
        panic!("a shade pass, not {:?}", shade_pass.program);
    };
    let path = |id: u32| loader.texture_paths[id as usize].as_str().to_string();
    assert!(path(shade_pass.texture.unwrap()).ends_with("detail.tex"));
    assert!(path(look.shades[0].as_ref().unwrap().texture).ends_with("painting.tex"));
    assert_eq!(look.second_uv, [true, false, false, false]);
    // The old base's mapping and the layer's exchange too: the detail's tiling is now the base's.
    assert_eq!(
        look.base_uv,
        ss2_render_api::scene_data::ShadeMaterial::mapping([10.0, 10.0], [0.0, 0.0], 0.0)
    );
}

#[test]
fn a_sky_whose_walls_stop_at_the_centre_shows_the_upper_half_of_its_images() {
    let image = |width, height| TextureData {
        width,
        height,
        format: TexelFormat::Rgba8,
        mips: vec![vec![0; (width * height * 4) as usize]],
        repeat_u: false,
        repeat_v: false,
        border: false,
        cube: false,
    };
    assert_eq!(sky_walls(1.0, Some(&image(64, 64))), (1.0, 1.0));
    assert_eq!(sky_walls(0.0, Some(&image(64, 64))), (0.0, 0.5));
    // A wide image already is the upper half.
    assert_eq!(sky_walls(0.0, Some(&image(128, 64))), (0.0, 1.0));
    assert_eq!(sky_walls(0.0, None), (0.0, 0.5));
    assert_eq!(sky_walls(f32::NAN, None), (1.0, 1.0));
}

/// The blend-layers class (T04-133): the `3_x` ground (a mask in the second place that also shades) as the first config,
/// and the `1_x` caves' (masks in the first and third place, on three UV maps) as a pass over a layered ground.
#[test]
fn a_blend_layers_config_keeps_every_texture_and_its_role() {
    use ss2_format_mtr::{Modifier, ShaderClass, ShaderConfig};
    use ss2_render_api::material_animation::{ShadeLayer, ShadeTarget};
    use ss2_render_api::particles::ParticleBlend;
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let tex = |path: &str| Param::Texture(TextureRef::External(path.into()));
    let slot = |group: u32, path: &str, map: u32, mask: bool, shade: bool, stretch: f32| {
        let at = if group == 40 { 42 } else { group + 4 };
        let mut out = vec![
            (group, tex(path)),
            (group + 1, Param::UvMap(map)),
            (at, Param::Float(stretch)),
            (at + 1, Param::Float(stretch)),
        ];
        if group < 40 {
            out.extend([
                (group + 2, Param::Bool(mask)),
                (group + 3, Param::Bool(shade)),
            ]);
        }
        out
    };
    let config = |class: &str, blend: u32, params: Vec<(u32, Param)>| ShaderConfig {
        shader: ShaderClass::Shade,
        platform_mask: 3,
        args_class: class.into(),
        common: vec![(1, Param::BlendType(blend))],
        params,
        modifiers: Vec::new(),
    };
    let material = |configs| Material {
        id: 4,
        configs,
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let mut ground = config(
        "CBlendShaderArgs",
        500,
        [
            vec![(1, Param::Color(0xFF3F_351F))],
            slot(10, "Grass.tex", 3, false, false, 10.0),
            slot(20, "Alpha.tex", 3, true, true, 0.8),
            slot(30, "Gravel.tex", 3, false, true, 5.0),
        ]
        .concat(),
    );
    ground.modifiers = vec![Modifier {
        class: "CFloatGraphShaderModifier".into(),
        value: None,
        target: "2 offset V".into(),
        source: String::new(),
        period: Some(2.0),
        gradient: Vec::new(),
        graph: Some(ss2_format_mtr::Graph {
            kind: ss2_format_mtr::GraphKind::Ramp,
            stretch: [1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, -1.0]],
        }),
    }];
    let (id, uv_map, second) = ids(&loader.material(Some(&material(vec![ground.clone()]))));
    assert_eq!((uv_map, second), (Some(3), None));
    let look = loader.materials[id as usize].shade.clone().expect("a look");
    let layers = look.layers.expect("blend layers");
    assert_eq!(layers.masks, [false, true, false]);
    // A shade flag counts only on a mask.
    assert_eq!(layers.mask_shades, [false, true, false]);
    assert_eq!(look.colour[0], 0x3F as f32 / 255.0);
    assert_eq!(look.base_uv, [10.0, 0.0, 0.0, 0.0, 10.0, 0.0]);
    assert_eq!(
        look.shades.map(|s| s.map(|l| l.uv[0])),
        [Some(0.8), Some(5.0), None]
    );
    let tracks = &look.animation.as_ref().expect("it scrolls").tracks;
    assert_eq!(
        tracks[0].target,
        ShadeTarget::Offset {
            layer: ShadeLayer::Shade(1),
            axis: 1
        }
    );
    // Without the texture its mask lays over, the grass alone, as before.
    ground.params.retain(|(m, _)| *m != 30);
    let id = loader.material(Some(&material(vec![ground]))).material;
    assert!(loader.materials[id as usize].shade.is_none());

    let terrain = config(
        "CTerrainShaderArgs",
        500,
        vec![
            (1, tex("Mask.tex")),
            (2, Param::UvMap(5)),
            (10, tex("Rock.tex")),
            (11, Param::UvMap(6)),
        ],
    );
    let over = config(
        "CBlendShaderArgs",
        501,
        [
            slot(10, "Alpha_01.tex", 5, true, true, 1.0),
            slot(20, "Rock_08.tex", 6, false, false, 0.5),
            slot(30, "Alpha_02.tex", 5, true, false, 1.0),
            slot(40, "Stones.tex", 3, false, false, 20.0),
        ]
        .concat(),
    );
    let drawn = loader.material(Some(&material(vec![terrain, over])));
    let (id, uv_map, second) = ids(&drawn);
    assert_eq!((uv_map, second), (Some(6), Some(5)));
    assert_eq!(drawn.third, Some(3));
    let data = &loader.materials[id as usize];
    assert!(data.layered.is_some());
    let [pass] = &data.passes[..] else {
        panic!("one pass, not {:?}", data.passes);
    };
    let PassProgram::Shade(look) = &pass.program else {
        panic!("a shade pass, not {:?}", pass.program);
    };
    assert_eq!(look.blend, ParticleBlend::Alpha);
    let layers = look.layers.expect("blend layers");
    assert_eq!(layers.masks, [true, false, true]);
    assert_eq!(layers.mask_shades, [true, false, false]);
    assert!(layers.base_second_uv && !layers.base_third_uv);
    assert_eq!(look.second_uv, [false, true, false, false]);
    assert_eq!(look.third_uv, [false, false, true, false]);
    assert_eq!(look.shades[2].unwrap().uv, [20.0, 20.0, 0.0, 0.0]);
    data.validate().unwrap();
}

/// T04-136: an empty texture slot is mid grey, as in the game, so that the material's colour is what shows.
#[test]
fn a_material_without_a_texture_keeps_its_colour() {
    use ss2_format_mtr::{ShaderClass, ShaderConfig};
    let vfs = MemoryVfs::new();
    let mut loader = Loader {
        vfs: &vfs,
        skipped: Vec::new(),
        materials: Vec::new(),
        material_ids: BTreeMap::new(),
        material_presets: BTreeMap::new(),
        texture_paths: Vec::new(),
        texture_ids: BTreeMap::new(),
        mtr_cache: BTreeMap::new(),
        skeleton_cache: BTreeMap::new(),
        anim_cache: BTreeMap::new(),
        report: LightmapReport::default(),
    };
    let config = |shader, class: &str, blend, params| ShaderConfig {
        shader,
        platform_mask: 0xFFFF_FFFF,
        args_class: class.into(),
        common: vec![(1, Param::BlendType(blend))],
        params,
        modifiers: Vec::new(),
    };
    let material = |id, config| Material {
        id,
        configs: vec![config],
        physical: ss2_format_mtr::PhysicalMaterial::None,
    };
    let lamp = material(
        1,
        config(
            ShaderClass::Shade,
            "CShadeShaderArgs",
            BLEND_NONE,
            vec![
                (1, Param::Color(0xFFFF_0000)),
                (10, Param::Texture(TextureRef::None)),
            ],
        ),
    );
    let id = loader.material(Some(&lamp)).material;
    let data = loader.materials[id as usize].clone();
    let grey = data.base_texture.expect("a grey texel");
    assert_eq!(loader.texture_paths[grey as usize].as_str(), MID_GREY);
    assert!(data.shade.is_some(), "it has its colour");
    // A flag: the water class, opaque, without a reflection image; the river's blend type is see-through.
    for (id, blend, opaque) in [(2, BLEND_NONE, true), (3, BLEND_NONE + 1, false)] {
        let flag = material(
            id,
            config(
                ShaderClass::Water,
                "CWaterShaderArgs",
                blend,
                vec![
                    (1, Param::Color(0xFF7F_7F7F)),
                    (2, Param::Texture(TextureRef::None)),
                ],
            ),
        );
        let id = loader.material(Some(&flag)).material;
        let water = loader.materials[id as usize].water.clone().unwrap();
        assert_eq!(water.reflection, grey);
        assert_eq!(water.opaque, opaque);
    }
    assert!(loader.skipped.is_empty(), "{:?}", loader.skipped);
}

/// Only a config that says "double sided" shows both its sides (T04-141).
#[test]
fn a_config_is_one_sided_unless_it_says_otherwise() {
    let config = |common| ShaderConfig {
        shader: ss2_format_mtr::ShaderClass::Shade,
        platform_mask: 3,
        args_class: "CShadeShaderArgs".into(),
        common,
        params: Vec::new(),
        modifiers: Vec::new(),
    };
    assert!(!double_sided(&config(Vec::new())));
    assert!(!double_sided(&config(vec![(7, Param::Bool(false))])));
    assert!(double_sided(&config(vec![(7, Param::Bool(true))])));
}

#[test]
fn a_scene_made_from_a_read_world_is_the_loaded_one_and_reads_no_world() {
    let vfs = CountingVfs::new(&all_files());
    let path = VfsPath::new(WLD).unwrap();
    let (loaded, _) = load(&vfs);
    let world = World::from_bytes(&vfs.read(&path).unwrap()).unwrap();
    let mut events = Vec::new();
    let scene = load_level_from_world(&vfs, &path, &world, &OPTIONS, &mut |p| events.push(p));
    assert!(!scene.instances.is_empty());
    assert_eq!(scene, loaded);
    assert!(events.iter().all(|p| p.stage != LoadStage::World));
}

/// The scene of `files` read by a crew of `helpers`, and what its load reported.
fn load_with(files: &[(&str, Vec<u8>)], helpers: usize) -> (LevelScene, Vec<LoadProgress>) {
    let vfs = CountingVfs::new(files);
    let loaded = Crew::new(helpers).scope(|| load(&vfs));
    // Whoever reads a file, it is read once.
    for (path, _) in files {
        assert!(vfs.reads(path) <= 1, "{path}");
    }
    loaded
}

/// T02-048: the crew changes who reads a file and when, never what comes of it: the order of the tables, the lines on
/// what is missing or broken, and the progress.
#[test]
fn a_scene_is_the_same_however_many_threads_read_it() {
    let mut broken_model = without(BOX_MDL);
    broken_model.push((BOX_MDL, b"not a model".to_vec()));
    let mut broken_texture = without(BODY_TEX);
    broken_texture.push((BODY_TEX, vec![7; 100]));
    let sets = [
        all_files(),
        sky_files(),
        lit_files(&zlib(&lightmap_pixels())),
        without(BOX_MDL),
        without(BOX_MTR),
        without(BODY_TEX),
        broken_model,
        broken_texture,
    ];
    for (n, files) in sets.iter().enumerate() {
        let alone = load_with(files, 0);
        for helpers in [1, 4] {
            assert_eq!(load_with(files, helpers), alone, "{n}, {helpers} helpers");
        }
    }
}

/// A [`MemoryVfs`] whose load is given up when it has read `left` files.
struct GivingUp {
    inner: MemoryVfs,
    crew: Crew,
    left: Mutex<usize>,
}

impl Vfs for GivingUp {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        self.inner.stat(path)
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        let mut left = self.left.lock().unwrap();
        *left = left.saturating_sub(1);
        if *left == 0 {
            self.crew.give_up();
        }
        self.inner.open(path)
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        self.inner.list(dir)
    }
}

/// A load that is given up ends at whatever file it is, without a panic over what it has not read.
#[test]
fn a_load_given_up_at_any_file_ends_there() {
    let files = sky_files();
    let files = MemoryVfs::from_files(files.iter().map(|(p, b)| (*p, b.as_slice()))).unwrap();
    for left in 1..8 {
        for helpers in [0, 3] {
            let crew = Crew::new(helpers);
            let vfs = GivingUp {
                inner: files.clone(),
                crew: crew.clone(),
                left: Mutex::new(left),
            };
            let path = VfsPath::new(WLD).unwrap();
            let load = || load_level(&vfs, &path, &OPTIONS, &mut |_| {}).unwrap();
            let ended = crew.run(load).is_err();
            // The world, its model and the model's material: a list follows each of them.
            assert!(ended || left > 3, "{left}, {helpers} helpers");
        }
    }
}

/// T02-049: a substitute is read once and is in the scene once, however many placements stand on it, and each of them is
/// the one a model read for it alone would give.
#[test]
fn placements_of_one_substitute_share_the_model_that_was_read() {
    let vfs = CountingVfs::new(&all_files());
    let (path, missing) = (
        VfsPath::new(BOX_MDL).unwrap(),
        VfsPath::new(MISSING_MDL).unwrap(),
    );
    let (mut each, _) = load(&vfs);
    let mut copied = each.clone();
    let before = vfs.reads(BOX_MDL);
    let at = |x| Transform {
        translation: Vec3::new(x, 0.0, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    let (models, textures) = (each.models.len(), each.textures.len());
    let mut read = SubstituteModels::read(
        &vfs,
        &[path.clone(), missing.clone(), path.clone()],
        &OPTIONS,
    );
    for n in 0..3 {
        copied
            .add_movable_substitute(&mut read, &path, at(n as f32), n)
            .unwrap();
    }
    assert_eq!(vfs.reads(BOX_MDL), before + 1);
    for n in 0..3 {
        each.add_movable_model(&vfs, &path, &OPTIONS, at(n as f32), n)
            .unwrap();
    }
    assert_eq!(copied.models.len(), models + 1, "one model for the three");
    assert_eq!(each.models.len(), models + 3);
    let one = (each.textures.len() - textures) / 3;
    assert_eq!(
        copied.textures.len(),
        textures + one,
        "and its textures once"
    );
    assert_eq!(copied.movable.instances.len(), 3);
    for (shared, own) in copied.movable.instances.iter().zip(&each.movable.instances) {
        assert_eq!(shared.model as usize, models);
        assert_eq!(
            Instance {
                model: own.model,
                ..*shared
            },
            *own
        );
        let (a, b) = (
            &copied.models[shared.model as usize],
            &each.models[own.model as usize],
        );
        assert_eq!(a.collision, b.collision);
        assert_eq!(a.parts.len(), b.parts.len());
        for (a, b) in a.parts.iter().zip(&b.parts) {
            assert_eq!(a.mesh, b.mesh);
        }
    }

    let why = |result: Result<()>| result.unwrap_err().to_string();
    assert_eq!(
        why(copied.add_movable_substitute(&mut read, &missing, at(0.0), 9)),
        why(each.add_movable_model(&vfs, &missing, &OPTIONS, at(0.0), 9))
    );
    assert_eq!(copied.movable.instances.len(), 3, "nothing was placed");
}

/// T09-907: every level of detail of a substitute has the materials of the substitute, not those the level happens to have
/// at the same place.
#[test]
fn the_coarser_levels_of_a_substitute_keep_their_materials() {
    let vfs = CountingVfs::new(&all_files());
    let (mut scene, _) = load(&vfs);
    let mut read = Apart::read(&vfs, &[VfsPath::new(BOX_MDL).unwrap()], &OPTIONS, &|_| {
        false
    });
    let model = read.models[0].as_mut().unwrap();
    model.lods = Lods {
        limits: vec![10.0, 20.0],
        coarser: vec![model.parts.clone()],
    };
    let own = read.materials.clone();
    let before = scene.materials.len();
    assert!(before > 0, "the level has materials of its own");
    let model = scene.append(read).pop().unwrap().unwrap();
    let model = &scene.models[model as usize];
    assert_eq!(scene.materials.len(), before + own.len());
    let coarser: Vec<u32> = model.lods.coarser[0].iter().map(|p| p.material).collect();
    let finest: Vec<u32> = model.parts.iter().map(|p| p.material).collect();
    assert_eq!(coarser, finest);
    assert!(coarser.iter().all(|&m| m as usize >= before));
}

/// T09-906: the animated build of a substitute is kept for those that ask for it, once, with the materials of the still one
/// and without being placed anywhere.
#[test]
fn a_substitute_that_moves_keeps_its_animated_build() {
    let vfs = CountingVfs::new(&all_files());
    let (mut scene, _) = load(&vfs);
    let path = [VfsPath::new(BOX_MDL).unwrap()];
    let mut read = Apart::read(&vfs, &path, &OPTIONS, &|_| true);
    assert_eq!(read.moving.len(), read.models.len());
    let mut bar = crate::scene::test_skinned_bar();
    bar.parts[0].material = 0;
    bar.lods = Lods {
        limits: vec![10.0, 20.0],
        coarser: vec![bar.parts.clone()],
    };
    read.moving[0] = Some(bar);
    let (placed, animated) = (scene.skinned_instances.len(), scene.skinned_models.len());
    let (still, moving) = scene.append_moving(read).pop().unwrap().unwrap();
    let moving = moving.expect("it was asked for");
    assert_eq!(moving as usize, animated);
    assert_eq!(scene.skinned_instances.len(), placed, "nothing is placed");
    let own = scene.models[still as usize].parts[0].material;
    let model = &scene.skinned_models[moving as usize];
    assert_eq!(model.parts[0].material, own);
    assert_eq!(model.lods.coarser[0][0].material, own);
    assert!(model.collision.is_none());
    // What moves by it is checked.
    let phase = |shake| crate::scene::Breakable {
        placement: crate::scene::PlacementRef::Static(0),
        phases: vec![still],
        moving: vec![Some(crate::scene::PhaseClips {
            model: moving,
            shake,
            sway: None,
        })],
    };
    scene.breakables = vec![phase(Some(0))];
    scene.validate().unwrap();
    scene.breakables = vec![phase(Some(99))];
    assert!(scene.validate().is_err(), "no such animation");
}
