//! GPU tests of the cull distance and fade-out (RFC 0013 amendment 53, T04-024c): a big red wall that fills the
//! picture is whole near, a share of its pixels in its last metres, and gone past its cull distance, for static
//! batches and skinned draws, with the placement's own distance and the quality bias. Every picture is made in code.
//! They need a GPU adapter (a software one is fine) and skip with a message when there is none; each takes
//! `gpu_test_guard`.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::model_cull::{MeshCull, PlacementCull, VisBox};
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{MeshData, MeshVertex, ReflectionMaterial};
use ss2_render_api::skinning::{
    BoneTransform, SkeletonBone, SkeletonData, SkinnedMeshData, SkinnedVertex,
};
use ss2_render_api::{Aabb, Camera, Projection};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{
    CrumbField, CrumbInstance, CrumbPart, CrumbRun, CrumbTile, ImageRgba8, RenderError, Renderer,
    SkinnedDraw, WorldBatch,
};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const SIZE: (u32, u32) = (64, 64);
/// Half the wall's width: a 90 degree view at 20 m sees 20 m each way, so the wall fills it.
const HALF: f32 = 60.0;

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

/// The share of the picture that is the wall (red), 0 to 1.
fn red_share(img: &ImageRgba8) -> f32 {
    let red = img
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    red as f32 / (img.width * img.height) as f32
}

fn wall() -> MeshData {
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.5, 0.5],
    };
    MeshData {
        vertices: vec![
            v(-HALF, -HALF),
            v(HALF, -HALF),
            v(HALF, HALF),
            v(-HALF, HALF),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        lightmap_uvs: None,
        tangents: None,
    }
}

/// The wall's model: culled at 30 m, fading over 10, with its box (a wall: no depth).
fn cull() -> MeshCull {
    MeshCull {
        cull: 30.0,
        fade_length: 10.0,
        object_cull: 1.0e9,
        bounds: Aabb::new(Vec3::new(-HALF, -HALF, 0.0), Vec3::new(HALF, HALF, 0.0)),
    }
}

fn camera() -> Camera {
    Camera {
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_2,
            near: 0.1,
        },
        ..Camera::default()
    }
}

fn at(z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, 0.0, z))
}

fn share(r: &mut Renderer) -> f32 {
    red_share(&r.render_world_to_image(&camera(), None, SKY).unwrap())
}

fn static_wall(r: &mut Renderer, place: Mat4) {
    static_wall_with(r, place, cull());
}

fn static_wall_with(r: &mut Renderer, place: Mat4, cull: MeshCull) {
    let mesh = r.create_mesh(&wall()).unwrap();
    r.set_mesh_cull(mesh, cull).unwrap();
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        instances: vec![place],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
}

/// T04-187: the eye's distance is nothing to a model of the sky, which is seen from the sky's viewer.
#[test]
fn a_wall_of_the_sky_is_whole_at_every_distance() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    for z in [-10.0, -25.0, -40.0] {
        r.set_sky_placements(Vec3::ZERO, &[]);
        static_wall(&mut r, at(z));
        let in_the_world = share(&mut r);
        assert_eq!(in_the_world > 0.99, z > -20.0, "{z}: {in_the_world}");
        r.set_sky_placements(Vec3::ZERO, &[at(z)]);
        static_wall(&mut r, at(z));
        let in_the_sky = share(&mut r);
        assert!(in_the_sky > 0.99, "{z}: {in_the_sky}");
    }
}

#[test]
fn a_static_wall_is_whole_then_fades_then_is_gone() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    static_wall(&mut r, at(-15.0));
    let near = share(&mut r);
    assert!(near > 0.99, "whole at 15 m: {near}");
    // 25 m: halfway through the fade, a share of the pixels about as large as what is left of it.
    static_wall(&mut r, at(-25.0));
    let half = share(&mut r);
    assert!((0.4..0.6).contains(&half), "half at 25 m: {half}");
    // 28 m: 0.2 of it is left.
    static_wall(&mut r, at(-28.0));
    let little = share(&mut r);
    assert!((0.1..0.3).contains(&little), "a fifth at 28 m: {little}");
    static_wall(&mut r, at(-31.0));
    assert_eq!(share(&mut r), 0.0, "gone at 31 m");
}

#[test]
fn the_fade_follows_the_eye_between_frames_without_a_new_world() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    static_wall(&mut r, at(-25.0));
    let img = |r: &mut Renderer, z: f32| {
        let camera = Camera {
            position: Vec3::new(0.0, 0.0, z),
            ..camera()
        };
        red_share(&r.render_world_to_image(&camera, None, SKY).unwrap())
    };
    // The wall is at z = -25: an eye at 0 is 25 m away; at -10 it is 15 m; at 3 it is 28 m; at 10 it is 35 m.
    let halfway = img(&mut r, 0.0);
    assert!((0.4..0.6).contains(&halfway), "{halfway}");
    assert!(img(&mut r, -10.0) > 0.99);
    let little = img(&mut r, 3.0);
    assert!((0.1..0.3).contains(&little), "{little}");
    assert_eq!(img(&mut r, 10.0), 0.0);
    // And back again: the share written for the last frame does not stick.
    assert!(img(&mut r, -10.0) > 0.99);
}

#[test]
fn a_placement_with_its_own_distance_is_culled_there_and_the_bias_moves_it() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let place = at(-15.0);
    r.set_placement_culls(&[(
        place,
        PlacementCull {
            cull: Some(12.0),
            fade_length: Some(0.0),
        },
    )]);
    static_wall(&mut r, place);
    assert_eq!(share(&mut r), 0.0, "its own 12 m, with no fade, hides 15 m");
    // Another placement is not touched.
    r.set_placement_culls(&[(
        at(-16.0),
        PlacementCull {
            cull: Some(12.0),
            fade_length: None,
        },
    )]);
    static_wall(&mut r, place);
    assert!(share(&mut r) > 0.99);
    // The wall's box is 170 m across: a big thing, which a lower quality level does not cut nearer (T04-183).
    r.set_lod_bias(2.0);
    r.set_view_distance(0.6);
    assert!(share(&mut r) > 0.99, "a big wall keeps its distance on Low");
    // A bias of 2 (the Low preset) halves every cull distance of a small thing, and the option's 0.6 shortens it
    // again: 15 m is past 30 * 0.6 / 2 = 9.
    let small = MeshCull {
        bounds: Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5)),
        ..cull()
    };
    static_wall_with(&mut r, place, small.clone());
    assert_eq!(share(&mut r), 0.0);
    r.set_view_distance(1.0);
    static_wall_with(&mut r, at(-16.0), small.clone());
    assert_eq!(share(&mut r), 0.0, "16 m is past 30 / 2");
    // Ultra's -0.5 keeps it 19 % farther: 33 m is still drawn (a bit of it), small or big.
    r.set_lod_bias(-0.5);
    static_wall_with(&mut r, at(-33.0), small);
    assert!(share(&mut r) > 0.0);
    static_wall(&mut r, at(-33.0));
    assert!(share(&mut r) > 0.0);
}

/// T04-190: the view-distance option moves the distance at which each crumb ends, not only the one at which a tile is left out.
#[test]
fn the_view_distance_option_moves_where_the_crumbs_end() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let mesh = r.create_mesh(&wall()).unwrap();
    // One tile from the eye to 40 m with one crumb in it, a red square of 6 m.
    let mut seen = |z: f32, option: f32| {
        let transform = at(z) * Mat4::from_scale(Vec3::splat(3.0 / HALF));
        r.set_crumbs(vec![CrumbField {
            vis_box: None,
            max_distance: 30.0,
            fade_length: 0.0,
            light: None,
            models: vec![vec![CrumbPart {
                mesh,
                texture: None,
                tint: RED,
                alpha_cutoff: None,
                full_bright: true,
            }]],
            tiles: vec![CrumbTile {
                bounds: Aabb::new(Vec3::new(-3.0, -3.0, -40.0), Vec3::new(3.0, 3.0, 0.0)),
                runs: vec![CrumbRun {
                    model: 0,
                    instances: 0..1,
                }],
            }],
            instances: vec![CrumbInstance {
                transform,
                colour: [1.0; 3],
            }],
        }])
        .unwrap();
        r.set_view_distance(option);
        share(&mut r) > 0.0
    };
    for (z, option, drawn) in [
        (-25.0, 1.0, true),
        (-35.0, 1.0, false),
        (-10.0, 0.5, true),
        (-25.0, 0.5, false),
        (-35.0, 1.5, true),
    ] {
        assert_eq!(seen(z, option), drawn, "{z} m with the option at {option}");
    }
}

fn one_bone() -> SkeletonData {
    SkeletonData::new(vec![SkeletonBone::at_rest(
        1,
        None,
        BoneTransform::new(Quat::IDENTITY, Vec3::ZERO),
        Mat4::IDENTITY,
    )])
    .unwrap()
}

fn skinned_wall(s: &SkeletonData) -> SkinnedMeshData {
    let v = |x: f32, y: f32| SkinnedVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.5, 0.5],
        joints: [0, 0, 0, 0],
        weights: [1.0, 0.0, 0.0, 0.0],
        tangent: [0.0; 4],
    };
    SkinnedMeshData {
        vertices: vec![
            v(-HALF, -HALF),
            v(HALF, -HALF),
            v(HALF, HALF),
            v(-HALF, HALF),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        inverse_bind: s.inverse_binds(),
        lightmap_uvs: None,
        shapes: Vec::new(),
    }
}

#[test]
fn a_skinned_wall_fades_and_is_gone_and_comes_back_when_moved() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = one_bone();
    let mesh = r.create_skinned_mesh(&skinned_wall(&s)).unwrap();
    r.set_skinned_mesh_cull(mesh, cull()).unwrap();
    r.set_skinned(vec![SkinnedDraw {
        mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        transform: at(-15.0),
        palette: vec![Mat4::IDENTITY].into(),
        bounds: Aabb::new(Vec3::new(-HALF, -HALF, -1.0), Vec3::new(HALF, HALF, 1.0)),
        lightmap: None,
        shade: None,
        passes: Vec::new(),
        refraction: None,
    }])
    .unwrap();
    assert!(share(&mut r) > 0.99, "whole at 15 m");
    r.set_skinned_transform(0, at(-25.0)).unwrap();
    let half = share(&mut r);
    assert!((0.4..0.6).contains(&half), "half at 25 m: {half}");
    r.set_skinned_transform(0, at(-31.0)).unwrap();
    assert_eq!(share(&mut r), 0.0, "gone at 31 m");
    r.set_skinned_transform(0, at(-15.0)).unwrap();
    assert!(share(&mut r) > 0.99, "whole again");
}

/// A green shine added by a later config, drawn by its own program.
fn shine() -> crate::PassLook {
    crate::PassLook {
        texture: None,
        alpha_cutoff: None,
        program: crate::PassLookProgram::Reflection(ReflectionMaterial {
            colour: [0.0, 0.25, 0.0, 1.0],
            cube: None,
            fresnel: [0.0, 1.0],
            bump: None,
            bump_power: 1.0,
            shade: None,
            shade_strength: 0.5,
            height: None,
            full_bright: true,
            blend: ParticleBlend::Additive,
            animation: None,
        }),
        replaces_base: false,
        one_sided: false,
        lightmapped: false,
    }
}

/// The share of the picture that shows the plain background.
fn sky_share(r: &mut Renderer) -> f32 {
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let pixels = img.pixels.as_chunks::<4>().0;
    let sky = pixels.iter().filter(|p| p[..3] == [51, 102, 153]).count();
    sky as f32 / pixels.len() as f32
}

/// T09-855: a later config of a fading placement leaves out the pixels the first one does; it shone at full strength
/// over the background until the placement was gone.
#[test]
fn a_later_config_fades_with_its_wall() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let mesh = r.create_mesh(&wall()).unwrap();
    r.set_mesh_cull(mesh, cull()).unwrap();
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        instances: vec![at(-25.0)],
        lightmap: None,
        shade: None,
        passes: vec![shine()],
    }])
    .unwrap();
    let left = sky_share(&mut r);
    assert!((0.4..0.6).contains(&left), "static, half at 25 m: {left}");

    r.set_world(Vec::new()).unwrap();
    let s = one_bone();
    let mesh = r.create_skinned_mesh(&skinned_wall(&s)).unwrap();
    r.set_skinned_mesh_cull(mesh, cull()).unwrap();
    r.set_skinned(vec![SkinnedDraw {
        mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        transform: at(-25.0),
        palette: vec![Mat4::IDENTITY].into(),
        bounds: Aabb::new(Vec3::new(-HALF, -HALF, -1.0), Vec3::new(HALF, HALF, 1.0)),
        lightmap: None,
        shade: None,
        passes: vec![shine()],
        refraction: None,
    }])
    .unwrap();
    let left = sky_share(&mut r);
    assert!((0.4..0.6).contains(&left), "skinned, half at 25 m: {left}");
}

#[test]
fn a_mesh_with_no_cull_distance_is_drawn_everywhere_and_stale_handles_are_refused() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let mesh = r.create_mesh(&wall()).unwrap();
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        instances: vec![at(-500.0)],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    let far = Camera {
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_2,
            near: 0.1,
        },
        ..Camera::default()
    };
    let img = r.render_world_to_image(&far, None, SKY).unwrap();
    assert!(red_share(&img) > 0.0);
    let stale = mesh;
    r.clear_world();
    assert!(r.set_mesh_cull(stale, cull()).is_err());
}

/// T04-195: glass, water and layered ground are gone with the rest of their model, past its cull distance, and with their
/// placement's vis group; a surface that is moved is judged where it stands.
#[test]
fn glass_water_and_ground_go_with_their_model() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let reflection = r
        .create_texture(&ss2_render_api::scene_data::TextureData::solid([
            255, 0, 0, 255,
        ]))
        .unwrap();
    let mesh = r.create_layered_mesh(&wall(), &[[0.5, 0.5]; 4]).unwrap();
    r.set_mesh_cull(mesh, cull()).unwrap();
    let water = |z: f32| crate::WaterBatch {
        mesh,
        reflection,
        bump: None,
        bump_rotation: 0.0,
        scattering: 0.0,
        mask: None,
        colour: [1.0, 0.0, 0.0, 1.0],
        fresnel: 0.0,
        ripple: 0.0,
        waves: [[0.0, 1.0, 0.0, 0.0]; 4],
        wave_strength: 0.0,
        flatness: 1.0,
        full_bright: true,
        opaque: true,
        one_sided: false,
        animation: None,
        instances: vec![at(z)],
    };
    let layer = crate::LayerTexture {
        texture: reflection,
        colour: [1.0; 4],
        uv: [1.0, 1.0, 0.0, 0.0],
    };
    let ground = |z: f32| crate::LayeredBatch {
        mesh,
        layers: [Some(layer), None, None, None, None],
        shades: [None, None],
        mask: layer,
        turns: [0.0; 2],
        lightmap: None,
        animation: None,
        instances: vec![at(z)],
    };
    let glass = |z: f32| crate::RefractionBatch {
        mesh,
        bounds: cull().bounds,
        look: crate::RefractionLook {
            bump: None,
            mask: None,
            colour: [1.0, 0.0, 0.0, 1.0],
            distortion: 0.0,
            ripple: 0.0,
            two_sided: true,
            animation: None,
        },
        instances: vec![at(z)],
    };
    let empty = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let changed = |r: &mut Renderer| {
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        img.pixels != empty.pixels
    };
    type Put<'a> = Box<dyn Fn(&mut Renderer, Option<f32>) + 'a>;
    let puts: [(&str, Put<'_>); 3] = [
        (
            "water",
            Box::new(|r, z| r.set_water(z.map(water).into_iter().collect()).unwrap()),
        ),
        (
            "ground",
            Box::new(|r, z| r.set_layered(z.map(ground).into_iter().collect()).unwrap()),
        ),
        (
            "glass",
            Box::new(|r, z| {
                r.set_refraction(z.map(glass).into_iter().collect())
                    .unwrap()
            }),
        ),
    ];
    for (name, put) in &puts {
        put(&mut r, Some(-29.0));
        assert!(changed(&mut r), "{name} at 29 m");
        put(&mut r, Some(-31.0));
        assert!(!changed(&mut r), "{name} at 31 m");
        // The placement's own distance, and the group's.
        let own = PlacementCull {
            cull: Some(10.0),
            fade_length: None,
        };
        r.set_placement_culls(&[(at(-15.0), own)]);
        put(&mut r, Some(-15.0));
        assert!(!changed(&mut r), "{name} past its placement's distance");
        r.set_placement_culls(&[]);
        let near = VisBox {
            rotation: Quat::IDENTITY,
            center: Vec3::new(0.0, 0.0, -15.0),
            half: Vec3::ONE,
            cull: Some(5.0),
            parent: None,
        };
        r.set_vis_boxes(&[near], &[(at(-15.0), Some(0))], &[]);
        put(&mut r, Some(-15.0));
        assert!(!changed(&mut r), "{name} of a group that is not drawn");
        r.set_vis_boxes(&[], &[], &[]);
        put(&mut r, None);
        assert!(!changed(&mut r), "{name} taken away");
    }
    // What a mover carries is judged where it is now.
    r.set_water(vec![water(-31.0)]).unwrap();
    r.set_water_transform(0, 0, at(-15.0)).unwrap();
    assert!(changed(&mut r), "water that came near");
    r.set_water(Vec::new()).unwrap();
    r.set_layered(vec![ground(-15.0)]).unwrap();
    r.set_layered_transform(0, 0, at(-31.0)).unwrap();
    assert!(!changed(&mut r), "ground that went away");
}
