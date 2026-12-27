//! GPU tests of the levels of detail by distance (RFC 0013 amendment 51, T04-024b): a model's two levels are two
//! meshes (red near, green far); the level the picture shows follows the distance, the bias, and the placement's
//! scale, for static batches and skinned draws. Every picture is made in code. They need a GPU adapter (a software
//! one is fine) and skip with a message when there is none; each takes `gpu_test_guard`.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::model_lod::{DistanceLods, MeshLod};
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_render_api::skinning::{
    BoneTransform, SkeletonBone, SkeletonData, SkinnedMeshData, SkinnedVertex,
};
use ss2_render_api::{Aabb, Camera, Projection};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, SkinnedDraw, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const RED_PX: [u8; 4] = [255, 0, 0, 255];
const GREEN_PX: [u8; 4] = [0, 255, 0, 255];
const SIZE: (u32, u32) = (64, 64);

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

fn centre(img: &ImageRgba8) -> [u8; 4] {
    let i = (((img.height / 2) * img.width + img.width / 2) * 4) as usize;
    img.pixels[i..i + 4].try_into().unwrap()
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

/// A square facing +Z, 2 m wide, centred on the origin.
fn square() -> MeshData {
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.5, 0.5],
    };
    MeshData {
        vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
        indices: vec![0, 1, 2, 0, 2, 3],
        lightmap_uvs: None,
        tangents: None,
    }
}

/// The model's levels: the first lasts to 10 m.
fn lods() -> DistanceLods {
    DistanceLods::new(vec![10.0, 1000.0]).unwrap()
}

fn batch(mesh: crate::MeshHandle, tint: [f32; 4], place: Mat4) -> WorldBatch {
    WorldBatch {
        mesh,
        texture: None,
        tint,
        alpha_cutoff: None,
        instances: vec![place],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }
}

/// A view 90 degrees wide, where the level choice's zoom factor is 1 (the picture is square).
fn camera() -> Camera {
    Camera {
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_2,
            near: 0.1,
        },
        ..Camera::default()
    }
}

fn shown(r: &mut Renderer) -> [u8; 4] {
    centre(&r.render_world_to_image(&camera(), None, SKY).unwrap())
}

fn at(z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, 0.0, z))
}

/// Both levels of a model placed at `place`, red the finest.
fn static_model(r: &mut Renderer, place: Mat4) {
    let near = r.create_mesh(&square()).unwrap();
    let far = r.create_mesh(&square()).unwrap();
    r.set_mesh_lod(near, MeshLod::new(lods(), 0).unwrap())
        .unwrap();
    r.set_mesh_lod(far, MeshLod::new(lods(), 1).unwrap())
        .unwrap();
    r.set_world(vec![batch(near, RED, place), batch(far, GREEN, place)])
        .unwrap();
}

#[test]
fn a_static_model_shows_the_level_of_its_distance() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    static_model(&mut r, at(-5.0));
    assert!(close(shown(&mut r), RED_PX), "5 m: the finest level");
    static_model(&mut r, at(-15.0));
    let p = shown(&mut r);
    assert!(close(p, GREEN_PX), "15 m: the next level {p:?}");
}

#[test]
fn the_quality_bias_moves_the_switch_and_zero_is_the_originals() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    assert_eq!(r.lod_bias(), 0.0);
    static_model(&mut r, at(-7.0));
    assert!(close(shown(&mut r), RED_PX), "7 m at the original's own");
    // Each +1 judges a model at twice its distance: 14 m is past the first level's 10.
    r.set_lod_bias(1.0);
    assert!(close(shown(&mut r), GREEN_PX));
    // And -1 at half: 15 m is judged at 7.5.
    r.set_lod_bias(-1.0);
    static_model(&mut r, at(-15.0));
    assert!(close(shown(&mut r), RED_PX));
    // Out of range and non-finite values are held to the setting's range.
    r.set_lod_bias(40.0);
    assert_eq!(r.lod_bias(), 4.0);
    r.set_lod_bias(f32::NAN);
    assert_eq!(r.lod_bias(), 4.0);
}

#[test]
fn a_bigger_placement_keeps_its_finer_level_farther() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    // 15 m away but twice the size: judged at 7.5 m.
    static_model(&mut r, at(-15.0) * Mat4::from_scale(Vec3::splat(2.0)));
    assert!(close(shown(&mut r), RED_PX));
}

#[test]
fn a_mesh_that_is_no_level_is_drawn_at_every_distance_and_stale_handles_are_refused() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // Far beyond the first level's 10 m, and drawn: no level says otherwise.
    r.set_world(vec![batch(mesh, RED, at(-30.0))]).unwrap();
    assert!(close(shown(&mut r), RED_PX));
    let stale = mesh;
    r.clear_world();
    assert!(
        r.set_mesh_lod(stale, MeshLod::new(lods(), 0).unwrap())
            .is_err()
    );
}

// ---- skinned -----------------------------------------------------------------------------------------

fn one_bone() -> SkeletonData {
    SkeletonData::new(vec![SkeletonBone::at_rest(
        1,
        None,
        BoneTransform::new(Quat::IDENTITY, Vec3::ZERO),
        Mat4::IDENTITY,
    )])
    .unwrap()
}

fn skinned_square(s: &SkeletonData) -> SkinnedMeshData {
    let v = |x: f32, y: f32| SkinnedVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.5, 0.5],
        joints: [0, 0, 0, 0],
        weights: [1.0, 0.0, 0.0, 0.0],
        tangent: [0.0; 4],
    };
    SkinnedMeshData {
        vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
        indices: vec![0, 1, 2, 0, 2, 3],
        inverse_bind: s.inverse_binds(),
        lightmap_uvs: None,
        shapes: Vec::new(),
    }
}

fn skinned_draw(mesh: crate::SkinnedMeshHandle, tint: [f32; 4], z: f32) -> SkinnedDraw {
    SkinnedDraw {
        mesh,
        texture: None,
        tint,
        alpha_cutoff: None,
        transform: at(z),
        palette: vec![Mat4::IDENTITY].into(),
        bounds: Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)),
        lightmap: None,
        shade: None,
        passes: Vec::new(),
        refraction: None,
    }
}

#[test]
fn a_skinned_model_shows_the_level_of_its_distance_and_moves_between_levels() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = one_bone();
    let near = r.create_skinned_mesh(&skinned_square(&s)).unwrap();
    let far = r.create_skinned_mesh(&skinned_square(&s)).unwrap();
    r.set_skinned_mesh_lod(near, MeshLod::new(lods(), 0).unwrap())
        .unwrap();
    r.set_skinned_mesh_lod(far, MeshLod::new(lods(), 1).unwrap())
        .unwrap();
    // Both levels' draws are given, as the app gives them; only the level of the distance shows.
    r.set_skinned(vec![
        skinned_draw(near, RED, -5.0),
        skinned_draw(far, GREEN, -5.0),
    ])
    .unwrap();
    assert!(close(shown(&mut r), RED_PX), "5 m");
    // Moving both draws out moves them to the next level (the app moves every draw of a puppet).
    for i in 0..2 {
        r.set_skinned_transform(i, at(-15.0)).unwrap();
    }
    assert!(close(shown(&mut r), GREEN_PX), "15 m");
    r.set_lod_bias(-1.0);
    assert!(close(shown(&mut r), RED_PX), "15 m at a finer bias");
}

#[test]
fn a_zoomed_view_judges_models_nearer() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    static_model(&mut r, at(-15.0));
    assert!(close(shown(&mut r), GREEN_PX), "15 m in a 90 degree view");
    // 45 degrees wide: the same 15 m is judged at 6.2 m.
    let zoomed = Camera {
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_4,
            near: 0.1,
        },
        ..Camera::default()
    };
    let img = r.render_world_to_image(&zoomed, None, SKY).unwrap();
    assert!(close(centre(&img), RED_PX), "{:?}", centre(&img));
}
