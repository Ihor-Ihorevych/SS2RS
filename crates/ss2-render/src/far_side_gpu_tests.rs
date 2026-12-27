//! GPU tests of the two sides of a see-through surface (T04-167, `world/pipelines.rs`): the side turned away from the eye
//! is drawn first and the one turned to it over it, in whatever order the mesh lists its triangles. The pictures are
//! made in code. They need a GPU adapter (a software one is fine) and skip with a message when there is none; each takes
//! `gpu_test_guard`.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{
    MeshData, MeshVertex, ShadeMaterial, SpecularMaterial, TexelFormat, TextureData,
};
use ss2_render_api::skinning::{SkinnedMeshData, SkinnedVertex};
use ss2_render_api::{Aabb, Camera};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{
    PassLook, PassLookProgram, RenderError, Renderer, ShadeLook, SkinnedDraw, TextureHandle,
    ViewModel, WorldBatch,
};

const SKY: Color = Color([0.0, 0.0, 0.0, 1.0]);
const SIZE: (u32, u32) = (32, 32);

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

/// A slab of two squares 1 m apart, each facing outwards: the one facing +Z has the texture's left half, the other one
/// its right half. `front_first`: which of the two the mesh lists first.
fn slab(front_first: bool) -> MeshData {
    let sheet = |z: f32, u: f32| {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| MeshVertex {
            position: [x, y, z],
            normal: [0.0, 0.0, z.signum()],
            uv: [u, 0.5],
        })
    };
    let (front, back) = ([0, 1, 2, 0, 2, 3], [4, 6, 5, 4, 7, 6]);
    MeshData {
        vertices: [sheet(0.5, 0.25), sheet(-0.5, 0.75)].concat(),
        indices: if front_first {
            [front, back].concat()
        } else {
            [back, front].concat()
        },
        lightmap_uvs: None,
        tangents: None,
    }
}

fn skinned(flat: MeshData) -> SkinnedMeshData {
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

/// Red on the left and blue on the right, both three quarters opaque.
fn red_and_blue(r: &mut Renderer) -> TextureHandle {
    r.create_texture(&TextureData {
        width: 2,
        height: 1,
        format: TexelFormat::Rgba8,
        mips: vec![vec![255, 0, 0, 192, 0, 0, 255, 192]],
        repeat_u: false,
        repeat_v: false,
        border: false,
        cube: false,
    })
    .unwrap()
}

fn shade() -> ShadeLook {
    ShadeLook {
        colour: [1.0; 4],
        full_bright: true,
        one_sided: false,
        blend: ParticleBlend::Alpha,
        base_uv: ShadeMaterial::IDENTITY_UV,
        shades: [None; 3],
        add: None,
        second_uv: [false; 4],
        third_uv: [false; 4],
        layers: None,
        animation: None,
    }
}

/// The same surface as a specular config drawn in place of the draw.
fn pass(texture: TextureHandle) -> PassLook {
    PassLook {
        texture: Some(texture),
        alpha_cutoff: None,
        program: PassLookProgram::Specular(SpecularMaterial {
            colour: [1.0; 4],
            specular_colour: [0.0; 3],
            power: 1.0,
            gloss: 0.0,
            full_bright: true,
            base_uv: ShadeMaterial::IDENTITY_UV,
            detail: None,
            shade: None,
            blend: ParticleBlend::Alpha,
            animation: None,
        }),
        replaces_base: true,
        one_sided: false,
        lightmapped: false,
    }
}

/// Every way the slab is drawn in.
#[derive(Clone, Copy, Debug)]
struct Way {
    in_pass: bool,
    skinned: bool,
    in_hand: bool,
}

/// The middle of the picture of the slab at `place`.
fn middle(r: &mut Renderer, way: Way, front_first: bool, place: Mat4) -> [u8; 4] {
    let texture = red_and_blue(r);
    let passes = if way.in_pass {
        vec![pass(texture)]
    } else {
        Vec::new()
    };
    let transform = Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0)) * place;
    if way.skinned {
        let mesh = r.create_skinned_mesh(&skinned(slab(front_first))).unwrap();
        let draw = SkinnedDraw {
            mesh,
            texture: Some(texture),
            tint: [1.0; 4],
            alpha_cutoff: None,
            lightmap: None,
            transform,
            palette: vec![Mat4::IDENTITY].into(),
            bounds: Aabb {
                min: Vec3::splat(-1.0),
                max: Vec3::splat(1.0),
            },
            shade: Some(shade()),
            passes,
            refraction: None,
        };
        r.set_world(Vec::new()).unwrap();
        if way.in_hand {
            r.set_skinned(Vec::new()).unwrap();
            r.set_viewmodel(Some(ViewModel {
                draws: vec![draw],
                fov_x_at_4_3: 1.2,
                near: 0.05,
            }))
            .unwrap();
        } else {
            r.set_viewmodel(None).unwrap();
            r.set_skinned(vec![draw]).unwrap();
        }
    } else {
        let mesh = r.create_mesh(&slab(front_first)).unwrap();
        r.set_skinned(Vec::new()).unwrap();
        r.set_world(vec![WorldBatch {
            mesh,
            texture: Some(texture),
            tint: [1.0; 4],
            alpha_cutoff: None,
            instances: vec![transform],
            lightmap: None,
            shade: Some(shade()),
            passes,
        }])
        .unwrap();
    }
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    let at = ((SIZE.1 / 2 * img.width + SIZE.0 / 2) * 4) as usize;
    img.pixels[at..at + 4].try_into().unwrap()
}

/// The near side lies over the far one, whichever the mesh lists first, from both sides and in a mirrored placement.
#[test]
fn the_near_side_of_a_see_through_surface_lies_over_the_far_one() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    while r.prepare_pipelines() {}
    let turned = Mat4::from_rotation_y(std::f32::consts::PI);
    let mirrored = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let way = |in_pass, skinned, in_hand| Way {
        in_pass,
        skinned,
        in_hand,
    };
    for way in [
        way(false, false, false),
        way(true, false, false),
        way(false, true, false),
        way(true, true, false),
        way(false, true, true),
        way(true, true, true),
    ] {
        for (place, red_is_near) in [
            (Mat4::IDENTITY, true),
            (turned, false),
            (mirrored, true),
            (turned * mirrored, false),
        ] {
            let a = middle(&mut r, way, true, place);
            let b = middle(&mut r, way, false, place);
            assert_eq!(a, b, "{way:?}, red near: {red_is_near}");
            let (near, far) = if red_is_near {
                (a[0], a[2])
            } else {
                (a[2], a[0])
            };
            assert!(
                near > far && far > 0,
                "{way:?}, red near: {red_is_near}: {a:?}"
            );
        }
    }
}
