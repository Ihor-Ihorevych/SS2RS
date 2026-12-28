//! GPU tests of the pipelines made for the plain opaque materials (T04-155, `world/pipelines.rs`): what they draw is what
//! the general pipeline draws, for every kind of material and placement they take and beside those they must leave alone.
//! Every picture is made in code. They need a GPU adapter (a software one is fine) and skip with a message when there is
//! none; each takes `gpu_test_guard`.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::model_cull::MeshCull;
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{
    MeshData, MeshVertex, SceneLight, SceneLightKind, ShadeMaterial, TexelFormat, TextureData,
};
use ss2_render_api::skinning::{SkinnedMeshData, SkinnedVertex};
use ss2_render_api::{Aabb, Camera};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, ShadeLook, SkinnedDraw, TextureHandle, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const SIZE: (u32, u32) = (160, 160);

fn offscreen() -> Option<Renderer> {
    match Renderer::new_offscreen(SIZE) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

/// A square facing +Z, 2 m wide, with lightmap coordinates.
fn square() -> MeshData {
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [(x + 1.0) / 2.0, (1.0 - y) / 2.0],
    };
    let vertices = vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)];
    MeshData {
        lightmap_uvs: Some(vertices.iter().map(|v| v.uv).collect()),
        vertices,
        indices: vec![0, 1, 2, 0, 2, 3],
        tangents: None,
    }
}

fn skinned_square() -> SkinnedMeshData {
    let flat = square();
    SkinnedMeshData {
        vertices: flat
            .vertices
            .iter()
            .map(|v| SkinnedVertex {
                position: v.position,
                normal: v.normal,
                uv: v.uv,
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
                tangent: [0.0; 4],
            })
            .collect(),
        indices: flat.indices,
        inverse_bind: vec![Mat4::IDENTITY],
        lightmap_uvs: None,
        shapes: Vec::new(),
    }
}

/// Four texels wide and high, each its own colour, their alpha rising from 0 to 1.
fn rising_alpha(r: &mut Renderer) -> TextureHandle {
    let texels = (0..16u8).flat_map(|i| [255 - i * 9, 80 + i * 10, i * 16, i * 17]);
    r.create_texture(&TextureData {
        width: 4,
        height: 4,
        format: TexelFormat::Rgba8,
        mips: vec![texels.collect()],
        repeat_u: true,
        repeat_v: true,
        border: false,
        cube: false,
    })
    .unwrap()
}

fn look(one_sided: bool, full_bright: bool) -> ShadeLook {
    ShadeLook {
        colour: [0.5, 0.45, 0.4, 1.0],
        full_bright,
        one_sided,
        blend: ParticleBlend::Opaque,
        base_uv: ShadeMaterial::IDENTITY_UV,
        shades: [None; 3],
        add: None,
        second_uv: [false; 4],
        third_uv: [false; 4],
        layers: None,
        animation: None,
    }
}

/// The place `(column, row)` of a grid of slightly turned squares that fills the view.
fn place(column: i32, row: i32) -> Mat4 {
    let at = Vec3::new(column as f32 * 2.4, row as f32 * 2.4, -7.0);
    Mat4::from_rotation_translation(Quat::from_rotation_z(0.2), at)
}

fn pictures(samples: u32) -> Option<(ImageRgba8, ImageRgba8, usize)> {
    let mut r = offscreen()?;
    if r.set_msaa(samples) != samples {
        eprintln!("SKIPPED: the adapter has no {samples} samples per pixel");
        return None;
    }
    r.set_lights(Some(vec![SceneLight {
        colour: 0x00C0_B0A0,
        ambient: 0x0040_4850,
        dark: false,
        intensity: 1.0,
        rotation: Quat::from_rotation_y(0.4),
        position: Vec3::ZERO,
        kind: SceneLightKind::Directional {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
            shadow: None,
        },
    }]))
    .unwrap();
    let texture = rising_alpha(&mut r);
    let mesh = r.create_mesh(&square()).unwrap();
    // One that fades out between 4 and 12 metres.
    let fading = r.create_mesh(&square()).unwrap();
    r.set_mesh_cull(
        fading,
        MeshCull {
            cull: 12.0,
            fade_length: 8.0,
            object_cull: 1.0e9,
            bounds: Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        },
    )
    .unwrap();
    let round = Mat4::from_rotation_y(std::f32::consts::PI);
    let mirrored = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let batch =
        |look: Option<ShadeLook>, alpha_cutoff: Option<f32>, instances: Vec<Mat4>| WorldBatch {
            mesh,
            texture: Some(texture),
            tint: [1.0; 4],
            alpha_cutoff,
            instances,
            lightmap: None,
            shade: look,
            passes: Vec::new(),
        };
    r.set_world(vec![
        // The plain ones: solid, cut out, one-sided from the front, from the back (not seen) and mirrored, lightmapped.
        batch(
            Some(look(false, true)),
            None,
            vec![place(-2, 2), place(-1, 2) * round],
        ),
        batch(Some(look(false, false)), Some(0.5), vec![place(0, 2)]),
        batch(
            Some(look(true, false)),
            None,
            vec![place(1, 2), place(2, 2) * round],
        ),
        batch(
            Some(look(true, false)),
            Some(0.4),
            vec![place(-2, 1) * mirrored, place(-1, 1) * round * mirrored],
        ),
        WorldBatch {
            lightmap: Some(texture),
            ..batch(Some(look(false, false)), None, vec![place(0, 1)])
        },
        // Left to the general pipeline: turned round in one placement alone, fading, a screen-door and no shade look.
        batch(
            Some(look(true, true)),
            None,
            vec![place(1, 1), place(2, 1) * mirrored],
        ),
        WorldBatch {
            mesh: fading,
            ..batch(Some(look(false, true)), None, vec![place(-2, 0)])
        },
        batch(Some(look(false, true)), Some(-1.0), vec![place(-1, 0)]),
        batch(None, Some(0.5), vec![place(0, 0)]),
    ])
    .unwrap();
    let skinned = r.create_skinned_mesh(&skinned_square()).unwrap();
    let draw = |one_sided: bool, alpha_cutoff: Option<f32>, transform: Mat4| SkinnedDraw {
        mesh: skinned,
        texture: Some(texture),
        tint: [1.0; 4],
        alpha_cutoff,
        transform,
        palette: vec![Mat4::IDENTITY].into(),
        bounds: Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        lightmap: None,
        shade: Some(look(one_sided, false)),
        passes: Vec::new(),
        refraction: None,
    };
    r.set_skinned(vec![
        draw(false, None, place(1, 0)),
        draw(false, Some(0.5), place(2, 0) * round),
        draw(true, None, place(-2, -1)),
        draw(true, Some(0.5), place(-1, -1) * round),
        draw(true, None, place(0, -1) * mirrored),
        draw(true, Some(0.5), place(1, -1) * mirrored * round),
    ])
    .unwrap();
    let camera = Camera::default();
    let general = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert_eq!(r.drawn_as_plain(), 0, "none is built yet");
    while r.prepare_pipelines() {}
    let plain = r.render_world_to_image(&camera, None, SKY).unwrap();
    Some((general, plain, r.drawn_as_plain()))
}

/// The pipelines of the plain materials draw what the general one does, and the materials they are not made for are left to
/// it: the same picture before they are built and after, with one sample per pixel and with several.
#[test]
fn a_plain_materials_own_pipeline_draws_the_same_picture() {
    let _gpu = gpu_test_guard();
    for samples in [1, 4] {
        let Some((general, plain, count)) = pictures(samples) else {
            continue;
        };
        assert_eq!(count, 5 + 6, "the batches and the draws of plain materials");
        let sky = &general.pixels[..4];
        let drawn = general.pixels.chunks(4).filter(|p| *p != sky).count();
        assert!(drawn > 5000, "the squares are in view: {drawn}");
        let worst = general.pixels.iter().zip(&plain.pixels);
        let worst = worst.map(|(a, b)| a.abs_diff(*b)).max();
        assert!(worst <= Some(1), "{samples} samples: {worst:?} apart");
    }
}
