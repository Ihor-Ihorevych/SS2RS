//! GPU tests of the 3D world pass: depth order, the overlay on top, textures, handles, device loss and a golden
//! image of the procedural test room. Every picture is made in code (no game content). They need a GPU adapter (a
//! software one is fine) and skip with a message when there is none; each takes `gpu_test_guard`.

use std::path::PathBuf;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::scene_data::{MeshData, MeshVertex, TexelFormat, TextureData};
use ss2_ui::{Color, DrawList, Quad, Rect};
use ss2_world::scene::LevelScene;

use crate::golden::{self, Mode, Tolerance};
use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, TextureHandle, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const SKY_PX: [u8; 4] = [51, 102, 153, 255];

fn offscreen(size: (u32, u32)) -> Option<Renderer> {
    match Renderer::new_offscreen(size) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

fn px(img: &ImageRgba8, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    img.pixels[i..i + 4].try_into().unwrap()
}

fn close<const N: usize>(a: [u8; N], b: [u8; N], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

/// A square facing +Z, 2 m wide, centred on the origin.
fn square() -> MeshData {
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [(x + 1.0) / 2.0, (1.0 - y) / 2.0],
    };
    MeshData {
        vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
        indices: vec![0, 1, 2, 0, 2, 3],
        lightmap_uvs: None,
        tangents: None,
    }
}

fn at(z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, 0.0, z))
}

fn batch(mesh: crate::MeshHandle, tint: [f32; 4], z: f32) -> WorldBatch {
    WorldBatch {
        mesh,
        texture: None,
        tint,
        alpha_cutoff: None,
        instances: vec![at(z)],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

/// The camera at the origin looking down -Z. The light comes from the camera, so a square facing it is lit at
/// 0.55 + 0.45 = 100 % and shows its colour exactly.
fn camera() -> Camera {
    Camera::default()
}

#[test]
fn the_nearer_surface_wins_whatever_the_draw_order() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    for order in [[(RED, -3.0), (GREEN, -6.0)], [(GREEN, -6.0), (RED, -3.0)]] {
        r.set_world(order.iter().map(|(c, z)| batch(mesh, *c, *z)).collect())
            .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        assert!(
            close(px(&img, 32, 32), [255, 0, 0, 255], 2),
            "{:?}",
            px(&img, 32, 32)
        );
        assert_eq!(px(&img, 0, 0), SKY_PX, "the clear colour around the square");
    }
}

#[test]
fn the_static_geometry_is_left_out_while_it_is_switched_off() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    r.set_draw_static(false);
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(px(&img, 32, 32), SKY_PX);
    r.set_draw_static(true);
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(close(px(&img, 32, 32), [255, 0, 0, 255], 2));
}

/// Multisampling (RFC 0013 amendment 34): the nearer surface still wins, the world's edge takes a share of the samples
/// (a pixel that is neither the sky nor the square), and the same edge without it is all or nothing.
#[test]
fn a_multisampled_world_blends_the_edge_of_a_square_and_keeps_the_depth_order() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh_edges = |r: &mut Renderer| {
        let mesh = r.create_mesh(&square()).unwrap();
        // Turned, so that its edges are not along the pixel grid.
        let turned = WorldBatch {
            instances: vec![at(-3.0) * Mat4::from_rotation_z(0.3)],
            ..batch(mesh, RED, -3.0)
        };
        r.set_world(vec![turned, batch(mesh, GREEN, -6.0)]).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        let mut between = 0;
        for y in 0..64 {
            for x in 0..64 {
                let p = px(&img, x, y);
                let known = [SKY_PX, [255, 0, 0, 255], [0, 255, 0, 255]];
                if !known.iter().any(|k| close(p, *k, 6)) {
                    between += 1;
                }
            }
        }
        (px(&img, 32, 32), between)
    };
    let (centre, hard) = mesh_edges(&mut r);
    assert!(close(centre, [255, 0, 0, 255], 2), "{centre:?}");
    assert_eq!(r.msaa(), 1);
    let used = r.set_msaa(4);
    assert_eq!(r.msaa(), used);
    if used < 2 {
        eprintln!("SKIPPED (no multisampling on this adapter)");
        return;
    }
    let (centre, soft) = mesh_edges(&mut r);
    assert!(close(centre, [255, 0, 0, 255], 2), "{centre:?}");
    assert!(
        soft > hard,
        "{soft} pixels between the colours with {used} samples, {hard} without"
    );
}

/// A full-bright additive shade surface (RFC 0013 amendment 17) adds its doubled colour to what is behind it, even
/// when it is given before that: blended surfaces are drawn after the opaque ones and write no depth.
#[test]
fn an_additive_shade_surface_adds_its_colour_to_what_is_behind() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let glow = WorldBatch {
        shade: Some(crate::ShadeLook {
            colour: [0.0, 0.25, 0.0, 1.0],
            full_bright: true,
            blend: ss2_render_api::particles::ParticleBlend::Additive,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            one_sided: false,
            layers: None,
            animation: None,
        }),
        passes: Vec::new(),
        ..batch(mesh, [1.0; 4], -3.0)
    };
    r.set_world(vec![glow, batch(mesh, RED, -6.0)]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 128, 0, 255], 3),
        "{:?}",
        px(&img, 32, 32)
    );
}

/// A full-bright shade look of the neutral colour over the white texel, its one shade texture (a black texel and a mid
/// grey one, side by side) read on the mesh's own or its second coordinates (RFC 0013 amendment 29).
fn shade_on(
    texture: TextureHandle,
    second: bool,
    blend: ss2_render_api::particles::ParticleBlend,
) -> crate::ShadeLook {
    crate::ShadeLook {
        colour: [0.5, 0.5, 0.5, 1.0],
        full_bright: true,
        blend,
        base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
        shades: [
            Some(crate::LayerTexture {
                texture,
                colour: [0.5; 4],
                uv: [1.0, 1.0, 0.0, 0.0],
            }),
            None,
            None,
        ],
        add: None,
        second_uv: [second, false, false, false],
        third_uv: [false; 4],
        one_sided: false,
        layers: None,
        animation: None,
    }
}

/// RFC 0013 amendment 42, T04-133: a blend-layers look combines its textures by its masks' alpha, as the game's
/// programs do: a mask in the second place lays the third texture over the first by the two alphas' product (and
/// shades both when it is told to), one in the first place cuts the second texture out.
#[test]
fn blend_layers_combine_by_their_masks() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::BlendLayers;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mut texel = |c: [u8; 4]| {
        r.create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![c.to_vec()],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
        .unwrap()
    };
    let (red, green) = (texel([200, 0, 0, 255]), texel([0, 200, 0, 255]));
    // Masks of alpha 0, one half and 1, in a dark colour of 64 (a shade of one half).
    let [none, half, all] = [0u8, 128, 255].map(|a| texel([64, 64, 64, a]));
    let mesh = r.create_mesh(&square()).unwrap();
    let mut shown = |textures: [TextureHandle; 3], masks, mask_shades, cutoff| {
        let layer = |texture| {
            Some(crate::LayerTexture {
                texture,
                colour: [0.5; 4],
                uv: [1.0, 1.0, 0.0, 0.0],
            })
        };
        let look = crate::ShadeLook {
            shades: [layer(textures[1]), layer(textures[2]), None],
            layers: Some(BlendLayers {
                masks,
                mask_shades,
                ..BlendLayers::default()
            }),
            ..shade_on(textures[0], false, ParticleBlend::Opaque)
        };
        r.set_world(vec![WorldBatch {
            texture: Some(textures[0]),
            alpha_cutoff: cutoff,
            shade: Some(look),
            ..batch(mesh, [1.0; 4], -3.0)
        }])
        .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    let second = [false, true, false];
    let off = [false; 3];
    let checks = [
        (
            "no mask",
            shown([red, none, green], second, off, None),
            [200, 0, 0, 255],
        ),
        (
            "half",
            shown([red, half, green], second, off, None),
            [100, 100, 0, 255],
        ),
        (
            "all",
            shown([red, all, green], second, off, None),
            [0, 200, 0, 255],
        ),
        (
            "shading",
            shown([red, all, green], second, second, None),
            [0, 100, 0, 255],
        ),
    ];
    for (name, got, want) in checks {
        assert!(close(got, want, 4), "{name}: {got:?}, not {want:?}");
    }
    // A mask in the first place, alpha tested: the second texture (times the third, a shade) or nothing.
    let first = [true, false, false];
    let kept = shown([all, green, half], first, off, Some(0.5));
    assert!(close(kept, [0, 100, 0, 255], 4), "{kept:?}");
    let cut = shown([none, green, half], first, off, Some(0.5));
    assert!(cut[1] != 100, "the mask cuts it out: {cut:?}");
}

/// T04-072: a shade texture on the mesh's second coordinates is read there, not at the base texture's: the square's
/// second coordinates all sit on the shade texture's black texel (left) or its grey one (right), so the whole square is
/// black or white (twice mid grey); a skinned draw or a mesh without second coordinates cannot be given one.
#[test]
fn a_shade_texture_is_read_on_the_mesh_s_second_coordinates() {
    use ss2_render_api::particles::ParticleBlend;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let shade = r
        .create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![0, 0, 0, 255, 128, 128, 128, 255]],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
        .unwrap();
    let plain = r.create_mesh(&square()).unwrap();
    for (u, want) in [(0.25, [0, 0, 0, 255]), (0.75, [255, 255, 255, 255])] {
        let mesh = r
            .create_shade_mesh(&square(), &[[u, 0.5]; 4], None)
            .unwrap();
        let surface = WorldBatch {
            shade: Some(shade_on(shade, true, ParticleBlend::Opaque)),
            ..batch(mesh, [1.0; 4], -3.0)
        };
        r.set_world(vec![surface]).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        for (x, y) in [(20, 20), (32, 32), (44, 44)] {
            assert!(
                close(px(&img, x, y), want, 3),
                "u {u} at {x},{y}: {:?}",
                px(&img, x, y)
            );
        }
    }
    let flat = WorldBatch {
        shade: Some(shade_on(shade, true, ParticleBlend::Opaque)),
        ..batch(plain, [1.0; 4], -3.0)
    };
    assert!(
        r.set_world(vec![flat]).is_err(),
        "a mesh without second coordinates"
    );
}

/// T04-086: a shade texture on the mesh's third coordinates is read there, not on its second ones: the square's second
/// coordinates sit on the shade texture's black texel and its third ones on the grey one, so a layer flagged third is
/// white and one flagged second is black; a mesh made without third coordinates cannot be given a third-flagged layer.
#[test]
fn a_shade_texture_is_read_on_the_mesh_s_third_coordinates() {
    use ss2_render_api::particles::ParticleBlend;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let shade = r
        .create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![0, 0, 0, 255, 128, 128, 128, 255]],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
        .unwrap();
    let third = |look: crate::ShadeLook| crate::ShadeLook {
        third_uv: [true, false, false, false],
        layers: None,
        ..look
    };
    let mesh = r
        .create_shade_mesh(&square(), &[[0.25, 0.5]; 4], Some(&[[0.75, 0.5]; 4][..]))
        .unwrap();
    for (look, want) in [
        (shade_on(shade, true, ParticleBlend::Opaque), [0, 0, 0, 255]),
        (
            third(shade_on(shade, false, ParticleBlend::Opaque)),
            [255; 4],
        ),
    ] {
        let surface = WorldBatch {
            shade: Some(look),
            ..batch(mesh, [1.0; 4], -3.0)
        };
        r.set_world(vec![surface]).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        assert!(
            close(px(&img, 32, 32), want, 3),
            "{:?} for {want:?}",
            px(&img, 32, 32)
        );
    }
    let second_only = r
        .create_shade_mesh(&square(), &[[0.25, 0.5]; 4], None)
        .unwrap();
    let flat = WorldBatch {
        shade: Some(third(shade_on(shade, false, ParticleBlend::Opaque))),
        ..batch(second_only, [1.0; 4], -3.0)
    };
    assert!(
        r.set_world(vec![flat]).is_err(),
        "a mesh without third coordinates"
    );
}

/// T04-072: alpha-blended shade surfaces are drawn back to front whatever order they are given in, so the nearer one
/// is laid over the farther one: half-see-through red in front of half-see-through green comes out mostly red.
#[test]
fn alpha_blended_shade_surfaces_are_drawn_back_to_front() {
    use ss2_render_api::particles::ParticleBlend;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let pane = |colour: [f32; 4], z: f32| WorldBatch {
        shade: Some(crate::ShadeLook {
            colour,
            full_bright: true,
            one_sided: false,
            blend: ParticleBlend::Alpha,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            layers: None,
            animation: None,
        }),
        ..batch(mesh, [1.0; 4], z)
    };
    let near = pane([0.5, 0.0, 0.0, 0.5], -3.0);
    let far = pane([0.0, 0.5, 0.0, 0.5], -6.0);
    let mut seen = Vec::new();
    for order in [vec![near.clone(), far.clone()], vec![far, near]] {
        r.set_world(order).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        let p = px(&img, 32, 32);
        assert!(p[0] > p[1] + 20, "red over green: {p:?}");
        seen.push(p);
    }
    assert!(close(seen[0], seen[1], 1), "{seen:?}");
}

/// T09-855: a see-through surface leaves the frame's alpha below 1; drawn at a lower render scale it must not come
/// out darker for that when the picture is scaled up to the window.
#[test]
fn a_see_through_surface_keeps_its_colour_when_upscaled() {
    use ss2_render_api::particles::ParticleBlend;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let pane = WorldBatch {
        shade: Some(crate::ShadeLook {
            colour: [0.5, 0.0, 0.0, 0.5],
            full_bright: true,
            one_sided: false,
            blend: ParticleBlend::Alpha,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            layers: None,
            animation: None,
        }),
        ..batch(mesh, [1.0; 4], -3.0)
    };
    r.set_world(vec![pane]).unwrap();
    let full = px(
        &r.render_world_to_image(&camera(), None, SKY).unwrap(),
        32,
        32,
    );
    r.set_render_scale(0.5);
    let scaled = px(
        &r.render_world_to_image(&camera(), None, SKY).unwrap(),
        32,
        32,
    );
    assert!(close(scaled, full, 3), "{scaled:?} against {full:?}");
    assert_eq!(full[3], 255, "a captured picture is not see-through");
}

/// T09-855: the options that make the world anew (and a lost device) keep what was set of it.
#[test]
fn a_world_made_anew_keeps_the_sky_fog_and_the_sampling() {
    use ss2_render_api::texture_sampling::WorldSampling;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    r.set_sky_fog(true);
    let low = WorldSampling {
        anisotropy: 2,
        skipped_mips: 1,
    };
    r.set_world_sampling(low);
    assert!(r.sky_fog_for_tests(), "after a change of sampling");
    r.destroy_device_for_tests();
    r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(r.stats().device_rebuilds, 1);
    assert!(r.sky_fog_for_tests(), "after a lost device");
    // The renderer still knows the sampling it draws with, so going back to the default is a change.
    let generation = r.world_generation();
    r.set_world_sampling(WorldSampling::default());
    assert_ne!(r.world_generation(), generation);
}

/// A shade look's modifiers (RFC 0013 amendment 22) run at the clock `set_animation_time` gives: a gradient on the
/// colour turns the additive square in front of red from green at 0 s to blue at 1 s, half its 2 s cycle.
#[test]
fn a_shade_look_s_gradient_runs_at_the_animation_clock() {
    use ss2_render_api::material_animation::{
        MaterialCurve, ShadeAnimation, ShadeTarget, ShadeTrack,
    };
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let animation = ShadeAnimation {
        tracks: vec![ShadeTrack {
            target: ShadeTarget::Colour,
            period: 2.0,
            curve: MaterialCurve::Gradient(vec![
                (0.0, 0xFF00_8000),
                (0.5, 0xFF00_0080),
                (1.0, 0xFF00_8000),
            ]),
        }],
        base: ([1.0, 1.0], [0.0, 0.0], 0.0),
    };
    let glow = WorldBatch {
        shade: Some(crate::ShadeLook {
            colour: [0.0, 0.0, 0.0, 1.0],
            full_bright: true,
            blend: ss2_render_api::particles::ParticleBlend::Additive,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            one_sided: false,
            layers: None,
            animation: Some(std::sync::Arc::new(animation)),
        }),
        passes: Vec::new(),
        ..batch(mesh, [1.0; 4], -3.0)
    };
    r.set_world(vec![glow, batch(mesh, RED, -6.0)]).unwrap();
    let at = |r: &mut crate::Renderer, t: f64| {
        r.set_animation_time(t);
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    let start = at(&mut r, 0.0);
    let half = at(&mut r, 1.0);
    assert!(start[1] > 200 && start[2] < 20, "{start:?}");
    assert!(half[2] > 200 && half[1] < 20, "{half:?}");
}

/// With the level's lights (RFC 0013 amendment 19) a lit shade surface is the texel times four times its colour times
/// the light the coefficients give its normal: a grey sun facing it lights it, the same sun behind it leaves it nearly
/// black, and without lights the flat light is back.
#[test]
fn a_shade_surface_is_lit_by_the_level_s_sun_from_the_front_only() {
    use ss2_render_api::scene_data::{SceneLight, SceneLightKind};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let lit = WorldBatch {
        shade: Some(crate::ShadeLook {
            colour: [0.5, 0.5, 0.5, 1.0],
            full_bright: false,
            blend: ss2_render_api::particles::ParticleBlend::Opaque,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            one_sided: false,
            layers: None,
            animation: None,
        }),
        passes: Vec::new(),
        ..batch(mesh, [1.0; 4], -3.0)
    };
    // Towards the light is the light's +Z: the identity faces the square, a half turn faces away.
    let sun = |rotation: Quat| SceneLight {
        colour: 0x40_4040,
        ambient: 0,
        dark: false,
        intensity: 1.0,
        rotation,
        position: Vec3::ZERO,
        kind: SceneLightKind::Directional {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
            shadow: None,
        },
    };
    let mut shot = |lights: Option<Vec<SceneLight>>| {
        r.set_lights(lights).unwrap();
        r.set_world(vec![lit.clone()]).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    // 0x40 / 255 = 0.25 of light, times the colour 0.5, times 4: half.
    let front = shot(Some(vec![sun(Quat::IDENTITY)]));
    assert!(close(front, [128, 128, 128, 255], 3), "{front:?}");
    // Behind it, only what the nine coefficients spill round to the back: 1/17 of the light (0.25 x 4 x 0.5 / 17).
    let behind = shot(Some(vec![sun(Quat::from_rotation_y(std::f32::consts::PI))]));
    assert!(close(behind, [8, 8, 8, 255], 2), "{behind:?}");
    // The flat light: twice the colour, the light full on a square facing the camera.
    let flat = shot(None);
    assert!(close(flat, [255, 255, 255, 255], 2), "{flat:?}");
    // A light that does not pass its checks is refused.
    let mut bad = sun(Quat::IDENTITY);
    bad.intensity = f32::NAN;
    assert!(r.set_lights(Some(vec![bad])).is_err());
}

/// A material's later config (RFC 0013 amendment 26) lands on the pixels its first config drew: an additive shade pass
/// over a red square adds its green there, and a nearer square drawn either before or after hides both.
#[test]
fn a_later_config_lands_on_its_first_configs_pixels() {
    use ss2_render_api::particles::ParticleBlend;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let pass = crate::PassLook {
        texture: None,
        alpha_cutoff: None,
        program: crate::PassLookProgram::Shade(crate::ShadeLook {
            colour: [0.0, 0.25, 0.0, 1.0],
            full_bright: true,
            blend: ParticleBlend::Additive,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            one_sided: false,
            layers: None,
            animation: None,
        }),
        replaces_base: false,
        one_sided: false,
        lightmapped: false,
    };
    let red = WorldBatch {
        passes: vec![pass],
        ..batch(mesh, RED, -6.0)
    };
    r.set_world(vec![red.clone()]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 128, 0, 255], 3),
        "{:?}",
        px(&img, 32, 32)
    );
    assert_eq!(
        px(&img, 0, 0),
        SKY_PX,
        "nothing where the first config drew nothing"
    );
    let blue = [0.0, 0.0, 1.0, 1.0];
    for order in [
        vec![red.clone(), batch(mesh, blue, -3.0)],
        vec![batch(mesh, blue, -3.0), red.clone()],
    ] {
        r.set_world(order).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        assert!(
            close(px(&img, 32, 32), [0, 0, 255, 255], 2),
            "{:?}",
            px(&img, 32, 32)
        );
    }
}

/// A reflection pass (RFC 0013 amendment 26) shows its cube map in the direction the eye sees mirrored, in the game's
/// space against the cube's Direct3D faces: a square facing the camera mirrors the view straight back, towards the
/// game's +Z, which is the cube's -Z face; full bright its colour is halved and times four.
#[test]
fn a_reflection_pass_mirrors_the_view_into_its_cube_map() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::ReflectionMaterial;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // Faces +X, -X, +Y, -Y, +Z blue; -Z green.
    let mut faces = Vec::new();
    for face in 0..6 {
        faces.extend(if face == 5 {
            [0, 255, 0, 255]
        } else {
            [0, 0, 255, 255]
        });
    }
    let cube = r
        .create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![faces],
            repeat_u: false,
            repeat_v: false,
            border: false,
            cube: true,
        })
        .unwrap();
    let reflection = |cube: Option<TextureHandle>| crate::PassLook {
        texture: None,
        alpha_cutoff: None,
        program: crate::PassLookProgram::Reflection(ReflectionMaterial {
            colour: [0.25, 0.25, 0.25, 1.0],
            cube,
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
    };
    let mut shot = |pass: crate::PassLook| {
        r.set_world(vec![WorldBatch {
            passes: vec![pass],
            ..batch(mesh, RED, -3.0)
        }])
        .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    let mirrored = shot(reflection(Some(cube)));
    assert!(close(mirrored, [255, 128, 0, 255], 3), "{mirrored:?}");
    let white = shot(reflection(None));
    assert!(
        close(white, [255, 128, 128, 255], 3),
        "without a cube map a white one: {white:?}"
    );
}

/// Every pipeline can be made ready before it is drawn with, one at a time (T05-008).
#[test]
fn the_pipelines_are_made_ready_one_at_a_time() {
    let _gpu = gpu_test_guard();
    let Some(r) = offscreen((16, 16)) else {
        return;
    };
    let mut times = Vec::new();
    loop {
        let began = std::time::Instant::now();
        if !r.prepare_pipelines() {
            break;
        }
        times.push(began.elapsed().as_millis());
        assert!(times.len() <= 44);
    }
    eprintln!("milliseconds: {times:?}");
    // The 12 of the plain materials (T04-155), the 24 of the passes, and the 2 and 6 that draw one side alone (T04-167).
    assert_eq!(times.len(), 44);
    assert!(!r.prepare_pipelines());
}

/// The bump map of a static mesh's reflection is turned by the mesh's tangents (RFC 0013 amendment 44): a normal tilted
/// 45 degrees, 30 degrees off the coordinates' `u`, mirrors the view to the cube's +X; with tangents turned 40 degrees
/// further, to its -Y.
#[test]
fn a_static_meshs_tangents_turn_the_bump_map_of_a_reflection() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{ReflectionMaterial, TiledTexture};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mut texture = |texels: &[[u8; 4]], cube: bool| {
        r.create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![texels.concat()],
            repeat_u: !cube,
            repeat_v: !cube,
            border: false,
            cube,
        })
        .unwrap()
    };
    let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    let cube = texture(&[green, red, red, blue, red, red], true);
    let stored = |c: f32| ((c * 0.5 + 0.5) * 255.0).round() as u8;
    let (tilt, off) = (std::f32::consts::FRAC_1_SQRT_2, 30.0_f32.to_radians());
    let bump = texture(
        &[[
            stored(tilt * off.cos()),
            stored(tilt * off.sin()),
            stored(tilt),
            255,
        ]],
        false,
    );
    let mut seen = |tangents: Option<Vec<[f32; 4]>>| {
        let mesh = r
            .create_mesh(&MeshData {
                tangents,
                ..square()
            })
            .unwrap();
        r.set_world(vec![WorldBatch {
            passes: vec![crate::PassLook {
                texture: None,
                alpha_cutoff: None,
                program: crate::PassLookProgram::Reflection(ReflectionMaterial {
                    colour: [0.5, 0.5, 0.5, 1.0],
                    cube: Some(cube),
                    fresnel: [0.0, 1.0],
                    bump: Some(TiledTexture {
                        texture: bump,
                        uv: [1.0, 1.0, 0.0, 0.0],
                        second_uv: false,
                    }),
                    bump_power: 1.0,
                    shade: None,
                    shade_strength: 0.5,
                    height: None,
                    full_bright: true,
                    blend: ParticleBlend::Opaque,
                    animation: None,
                }),
                replaces_base: true,
                one_sided: false,
                lightmapped: false,
            }],
            ..batch(mesh, RED, -3.0)
        }])
        .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    let own = seen(None);
    // A cube of one texel a face blends its faces: the one looked at shows most.
    assert!(own[1] > 150 && own[2] < 100, "no tangents: {own:?}");
    let turn = -40.0_f32.to_radians();
    let turned = seen(Some(vec![[turn.cos(), turn.sin(), 0.0, 1.0]; 4]));
    assert!(
        turned[2] > 150 && turned[1] < 100,
        "turned tangents: {turned:?}"
    );
    assert!(own[0] < 20 && turned[0] < 20, "{own:?} {turned:?}");
}

/// A specular pass (RFC 0013 amendment 26) adds the highlight of the light around the model: a sun behind the camera
/// facing a square lights its centre, where the half vector is the normal, with its colour, half darkened without
/// gloss, times the neutral greys of the detail and shade maps; no highlight without lights.
#[test]
fn a_specular_pass_adds_the_highlight_of_the_average_light() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{SceneLight, SceneLightKind, SpecularMaterial};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let shiny = WorldBatch {
        passes: vec![crate::PassLook {
            texture: None,
            alpha_cutoff: None,
            program: crate::PassLookProgram::Specular(SpecularMaterial {
                colour: [0.0, 0.0, 0.0, 1.0],
                specular_colour: [1.0, 1.0, 1.0],
                power: 1.0,
                gloss: 0.0,
                full_bright: true,
                blend: ParticleBlend::Additive,
                base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
                detail: None,
                shade: None,
                animation: None,
            }),
            replaces_base: false,
            one_sided: false,
            lightmapped: false,
        }],
        ..batch(mesh, RED, -3.0)
    };
    let sun = SceneLight {
        colour: 0x20_2020,
        ambient: 0,
        dark: false,
        intensity: 1.0,
        rotation: Quat::IDENTITY,
        position: Vec3::ZERO,
        kind: SceneLightKind::Directional {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
            shadow: None,
        },
    };
    let mut shot = |lights: Option<Vec<SceneLight>>| {
        r.set_lights(lights).unwrap();
        r.set_world(vec![shiny.clone()]).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    // 0x20 / 255 of light, times 0.5 (no gloss), times the greys 0.502 x 16: about a half, added to the red square
    // (itself lit by the sun).
    let lit = shot(Some(vec![sun]));
    assert!(close([lit[1], lit[2]], [128, 128], 4), "{lit:?}");
    assert!(lit[0] > 128, "{lit:?}");
    let unlit = shot(None);
    assert!(close(unlit, [255, 0, 0, 255], 2), "{unlit:?}");
}

/// A normal-mapped material (RFC 0013 amendment 40): a square facing the sun is as bright with a flat normal map as
/// a model lit by the level is, darker where its normal map leans away from the light, and has a highlight when its
/// highlight's colour is not black.
#[test]
fn a_normal_map_turns_the_average_lights_part_of_the_light() {
    use ss2_render_api::material_animation::{
        MaterialCurve, ShadeAnimation, ShadeTarget, ShadeTrack,
    };
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{
        NormalMappedMaterial, SceneLight, SceneLightKind, ShadeMaterial, TiledTexture,
    };
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let mut texel = |rgba: [u8; 4]| {
        r.create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![rgba.to_vec()],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
        .unwrap()
    };
    let flat = texel([128, 128, 255, 255]);
    // 60 degrees off the surface's normal, along u.
    let leaning = texel([238, 128, 191, 255]);
    r.set_lights(Some(vec![SceneLight {
        colour: 0x40_4040,
        ambient: 0x10_1010,
        dark: false,
        intensity: 1.0,
        rotation: Quat::IDENTITY,
        position: Vec3::ZERO,
        kind: SceneLightKind::Directional {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
            shadow: None,
        },
    }]))
    .unwrap();
    let mut shot_at = |map: Option<TextureHandle>,
                       specular: f32,
                       animation: Option<std::sync::Arc<ShadeAnimation>>,
                       time: f64| {
        r.set_animation_time(time);
        let wall = WorldBatch {
            passes: vec![crate::PassLook {
                texture: None,
                alpha_cutoff: None,
                program: crate::PassLookProgram::NormalMapped(NormalMappedMaterial {
                    colour: [1.0; 4],
                    base_uv: ShadeMaterial::IDENTITY_UV,
                    normal: map.map(|texture| TiledTexture {
                        texture,
                        uv: [1.0, 1.0, 0.0, 0.0],
                        second_uv: false,
                    }),
                    bump_strength: 1.0,
                    specular_colour: [specular; 3],
                    power: 10.0,
                    height: None,
                    blend: ParticleBlend::Opaque,
                    animation,
                }),
                replaces_base: true,
                one_sided: false,
                lightmapped: false,
            }],
            ..batch(mesh, RED, -3.0)
        };
        r.set_world(vec![wall]).unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    // T04-135: its modifiers run at the animation clock (black at the start of the cycle, white half way).
    let glow = std::sync::Arc::new(ShadeAnimation {
        tracks: vec![ShadeTrack {
            target: ShadeTarget::Colour,
            period: 2.0,
            curve: MaterialCurve::Gradient(vec![
                (0.0, 0xFF00_0000),
                (0.5, 0xFFFF_FFFF),
                (1.0, 0xFF00_0000),
            ]),
        }],
        base: ([1.0, 1.0], [0.0, 0.0], 0.0),
    });
    // (0x40 + 0x10) / 255 of light, the grey diffuse 0.502, times 4: 161.
    let dark = shot_at(Some(flat), 0.0, Some(glow.clone()), 0.0);
    assert!(dark[0] < 6, "{dark:?}");
    let bright = shot_at(Some(flat), 0.0, Some(glow), 1.0);
    assert!(close(bright, [161, 161, 161, 255], 5), "{bright:?}");
    let mut shot = |map, specular| shot_at(map, specular, None, 0.0);
    let facing = shot(Some(flat), 0.0);
    assert!(close(facing, [161, 161, 161, 255], 4), "{facing:?}");
    let none = shot(None, 0.0);
    assert!(close(none, facing, 2), "{none:?}");
    // The sun's part at 60 degrees is a half: (0x20 + 0x10) / 255.
    let away = shot(Some(leaning), 0.0);
    assert!(close(away, [96, 96, 96, 255], 5), "{away:?}");
    let shiny = shot(Some(flat), 0.25);
    assert!(shiny[0] > facing[0] + 40, "{shiny:?}");
}

/// A material whose first config is a specular one (RFC 0013 amendment 27) is drawn by that pass in place of its draw:
/// the red stand-in is not seen, the pass's grey diffuse colour full bright is, and the pass writes depth as the draw
/// would (a farther square drawn after it stays hidden); blended, it lies over what is behind it instead.
#[test]
fn a_first_config_drawn_by_its_own_program_replaces_the_draw() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::SpecularMaterial;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let specular = |blend: ParticleBlend| crate::PassLook {
        texture: None,
        alpha_cutoff: None,
        program: crate::PassLookProgram::Specular(SpecularMaterial {
            colour: [0.5, 0.5, 0.5, 1.0],
            specular_colour: [0.0; 3],
            power: 1.0,
            gloss: 0.0,
            full_bright: true,
            blend,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            detail: None,
            shade: None,
            animation: None,
        }),
        replaces_base: true,
        one_sided: false,
        lightmapped: false,
    };
    let body = |blend| WorldBatch {
        passes: vec![specular(blend)],
        ..batch(mesh, RED, -3.0)
    };
    // The grey diffuse (0.502) times the half light, the colour 0.5, the greys of the detail and shade maps and 16:
    // about a half.
    r.set_world(vec![body(ParticleBlend::Opaque), batch(mesh, GREEN, -6.0)])
        .unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let centre = px(&img, 32, 32);
    assert!(close(centre, [128, 128, 128, 255], 4), "{centre:?}");
    // Blended additively, it adds that grey to the green behind it and hides nothing.
    r.set_world(vec![
        body(ParticleBlend::Additive),
        batch(mesh, GREEN, -6.0),
    ])
    .unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let centre = px(&img, 32, 32);
    assert!(close(centre, [128, 255, 128, 255], 4), "{centre:?}");
    // Only a draw's first pass can replace it.
    let mut twice = body(ParticleBlend::Opaque);
    twice.passes.push(specular(ParticleBlend::Opaque));
    assert!(r.set_world(vec![twice]).is_err());
}

/// A shiny, a mirror-like and a plain pass that say so are darkened by the draw's lightmap, read on its own coordinates
/// (T04-142); one that does not say so is drawn as bright as without.
#[test]
fn a_pass_reads_the_draws_lightmap() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{ReflectionMaterial, SpecularMaterial};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // The lightmap's coordinates run against the mesh's: its dark left half is on the right.
    let mut data = square();
    data.lightmap_uvs = Some(
        data.vertices
            .iter()
            .map(|v| [1.0 - v.uv[0], v.uv[1]])
            .collect(),
    );
    let mesh = r.create_mesh(&data).unwrap();
    let mut texture = |texels: [u8; 2]| {
        let texel = |v: u8| [v, v, v, 255];
        r.create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![texels.into_iter().flat_map(texel).collect()],
            repeat_u: false,
            repeat_v: false,
            ..TextureData::solid([255; 4])
        })
        .unwrap()
    };
    let lightmap = texture([32, 128]);
    let grey = texture([128, 128]);
    let shiny = crate::PassLookProgram::Specular(SpecularMaterial {
        colour: [0.5, 0.5, 0.5, 1.0],
        specular_colour: [0.0; 3],
        power: 1.0,
        gloss: 0.0,
        full_bright: true,
        blend: ParticleBlend::Opaque,
        base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
        detail: None,
        shade: None,
        animation: None,
    });
    let mirror = crate::PassLookProgram::Reflection(ReflectionMaterial {
        colour: [0.25, 0.25, 0.25, 1.0],
        cube: None,
        fresnel: [0.0, 1.0],
        bump: None,
        bump_power: 1.0,
        shade: None,
        shade_strength: 1.0,
        height: None,
        full_bright: true,
        blend: ParticleBlend::Opaque,
        animation: None,
    });
    let plain = crate::PassLookProgram::Shade(shade_on(grey, false, ParticleBlend::Opaque));
    for (name, program) in [("shiny", shiny), ("mirror", mirror), ("plain", plain)] {
        let mut shot = |lightmapped| {
            r.set_world(vec![WorldBatch {
                lightmap: Some(lightmap),
                passes: vec![crate::PassLook {
                    texture: Some(grey),
                    alpha_cutoff: None,
                    program: program.clone(),
                    replaces_base: !matches!(program, crate::PassLookProgram::Shade(_)),
                    one_sided: false,
                    lightmapped,
                }],
                ..batch(mesh, RED, -3.0)
            }])
            .unwrap();
            let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
            [px(&img, 24, 32)[1], px(&img, 40, 32)[1]]
        };
        let [left, right] = shot(false);
        assert!(left.abs_diff(right) <= 2, "{name}: {left} {right}");
        let [lit, dark] = shot(true);
        assert!(lit.abs_diff(left) <= 12, "{name}: {lit} of {left}");
        assert!(dark < left / 2, "{name}: {dark} of {left}");
    }
}

/// RFC 0013 amendment 62 (T04-154): a specular, a reflection and a normal-mapped pass read a map that says so on the
/// mesh's second coordinates, on a static and an animated mesh, and a static one's lightmap beside it.
#[test]
fn a_pass_reads_a_map_on_the_second_coordinates() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{
        NormalMappedMaterial, ReflectionMaterial, SceneLight, SceneLightKind, SpecularMaterial,
        TiledTexture,
    };
    use ss2_render_api::skinning::{SkinnedMeshData, SkinnedVertex};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // The mesh's own coordinates all fall on the maps' first texel, the second ones run across both.
    let mut data = square();
    let across: Vec<[f32; 2]> = data.vertices.iter().map(|v| v.uv).collect();
    for v in &mut data.vertices {
        v.uv = [0.25, 0.5];
    }
    // The lightmap's run from the top to the bottom.
    data.lightmap_uvs = Some(across.iter().map(|uv| [uv[1], 0.5]).collect());
    let still = r.create_shade_mesh(&data, &across, None).unwrap();
    let plain = r.create_mesh(&data).unwrap();
    let three = r.create_shade_mesh(&data, &across, Some(&across)).unwrap();
    let skinned = SkinnedMeshData {
        vertices: data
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
        indices: data.indices.clone(),
        inverse_bind: vec![Mat4::IDENTITY],
        lightmap_uvs: None,
        shapes: Vec::new(),
    };
    let moving = r
        .create_skinned_mesh_with_second_uvs(&skinned, &across)
        .unwrap();
    let mut texture = |texels: [[u8; 4]; 2]| {
        r.create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![texels.concat()],
            repeat_u: false,
            repeat_v: false,
            ..TextureData::solid([255; 4])
        })
        .unwrap()
    };
    let grey = |v: u8| [v, v, v, 255];
    // Dark, then light; the normal map: 60 degrees off the surface's normal, then along it.
    let map = texture([grey(16), grey(128)]);
    let bumps = texture([[238, 128, 191, 255], [128, 128, 255, 255]]);
    let lightmap = texture([grey(128), grey(16)]);
    let middle = texture([grey(128), grey(128)]);
    let tiled = |texture, second_uv| {
        Some(TiledTexture {
            texture,
            uv: [1.0, 1.0, 0.0, 0.0],
            second_uv,
        })
    };
    let shiny = |detail, shade| {
        crate::PassLookProgram::Specular(SpecularMaterial {
            colour: [0.5, 0.5, 0.5, 1.0],
            specular_colour: [0.0; 3],
            power: 1.0,
            gloss: 0.0,
            full_bright: true,
            blend: ParticleBlend::Opaque,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            detail,
            shade,
            animation: None,
        })
    };
    let mirror = |second| {
        crate::PassLookProgram::Reflection(ReflectionMaterial {
            colour: [0.25, 0.25, 0.25, 1.0],
            cube: None,
            fresnel: [0.0, 1.0],
            bump: None,
            bump_power: 1.0,
            shade: tiled(map, second),
            shade_strength: 1.0,
            height: None,
            full_bright: true,
            blend: ParticleBlend::Opaque,
            animation: None,
        })
    };
    let bumpy = |second| {
        crate::PassLookProgram::NormalMapped(NormalMappedMaterial {
            colour: [1.0; 4],
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            normal: tiled(bumps, second),
            bump_strength: 1.0,
            specular_colour: [0.0; 3],
            power: 1.0,
            height: None,
            blend: ParticleBlend::Opaque,
            animation: None,
        })
    };
    let pass = |program, lightmapped| crate::PassLook {
        texture: Some(middle),
        alpha_cutoff: None,
        program,
        replaces_base: true,
        one_sided: false,
        lightmapped,
    };
    // For the normal map: a grey sun behind the eye.
    r.set_lights(Some(vec![SceneLight {
        colour: 0x40_4040,
        ambient: 0x10_1010,
        dark: false,
        intensity: 1.0,
        rotation: Quat::IDENTITY,
        position: Vec3::ZERO,
        kind: SceneLightKind::Directional {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
            shadow: None,
        },
    }]))
    .unwrap();
    let shot = |r: &mut Renderer, mesh, program, lit: bool, animated: bool| {
        let pass = pass(program, lit);
        r.set_skinned(Vec::new()).unwrap();
        r.set_world(Vec::new()).unwrap();
        if animated {
            r.set_skinned(vec![crate::SkinnedDraw {
                mesh: moving,
                texture: None,
                tint: RED,
                alpha_cutoff: None,
                transform: at(-3.0),
                palette: vec![Mat4::IDENTITY].into(),
                bounds: ss2_render_api::Aabb::new(
                    Vec3::new(-1.0, -1.0, 0.0),
                    Vec3::new(1.0, 1.0, 0.0),
                ),
                lightmap: None,
                shade: None,
                passes: vec![pass],
                refraction: None,
            }])
            .unwrap();
        } else {
            r.set_world(vec![WorldBatch {
                lightmap: lit.then_some(lightmap),
                passes: vec![pass],
                ..batch(mesh, RED, -3.0)
            }])
            .unwrap();
        }
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        // Left and right in the upper half, then right in the lower one.
        [
            px(&img, 24, 26)[1],
            px(&img, 40, 26)[1],
            px(&img, 40, 40)[1],
        ]
    };
    for animated in [false, true] {
        for (name, on, off) in [
            (
                "detail",
                shiny(tiled(map, true), None),
                shiny(tiled(map, false), None),
            ),
            (
                "shade",
                shiny(None, tiled(map, true)),
                shiny(None, tiled(map, false)),
            ),
            ("mirror", mirror(true), mirror(false)),
        ] {
            let [dark, light, _] = shot(&mut r, still, on, false, animated);
            assert!(
                light > 90 && dark < light / 3,
                "{name}: {dark} {light} (animated: {animated})"
            );
            let [left, right, _] = shot(&mut r, still, off, false, animated);
            assert!(
                left < 60 && left.abs_diff(right) <= 2,
                "{name} on its own coordinates: {left} {right}"
            );
        }
        let [away, facing, _] = shot(&mut r, still, bumpy(true), false, animated);
        assert!(
            facing > 140 && away < 110,
            "bumps: {away} {facing} (animated: {animated})"
        );
        let [left, right, _] = shot(&mut r, still, bumpy(false), false, animated);
        assert!(left.abs_diff(right) <= 2, "bumps: {left} {right}");
    }
    // The detail map on the second coordinates, under the lightmap on its own.
    let detailed = || shiny(tiled(map, true), None);
    let [dark, light, unlit] = shot(&mut r, still, detailed(), true, false);
    assert!(dark < light / 3, "the detail map: {dark} {light}");
    assert!(unlit < light / 3, "the lightmap: {unlit} {light}");
    // A mesh that has no such coordinates, or no room for the lightmap's beside them, is refused.
    for (mesh, lightmapped) in [(plain, false), (three, true)] {
        let refused = r.set_world(vec![WorldBatch {
            lightmap: Some(lightmap),
            passes: vec![pass(detailed(), lightmapped)],
            ..batch(mesh, RED, -3.0)
        }]);
        assert!(refused.is_err());
    }
}

/// RFC 0013 amendment 62: what a specular and a reflection material's modifiers move is moved at the animation clock:
/// the diffuse map scrolls by half its width, the reflection's colour goes from dark to light.
#[test]
fn a_passs_modifiers_run_at_the_animation_clock() {
    use ss2_render_api::material_animation::{
        GraphCurve, GraphKind, MaterialCurve, ShadeAnimation, ShadeLayer, ShadeTarget, ShadeTrack,
    };
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{ReflectionMaterial, SpecularMaterial};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let grey = |v: u8| [v, v, v, 255];
    let halves = r
        .create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![[grey(16), grey(128)].concat()],
            ..TextureData::solid([255; 4])
        })
        .unwrap();
    let moved = |target, curve| {
        Some(std::sync::Arc::new(ShadeAnimation {
            tracks: vec![ShadeTrack {
                target,
                period: 2.0,
                curve,
            }],
            base: ([1.0, 1.0], [0.0, 0.0], 0.0),
        }))
    };
    let belt = crate::PassLookProgram::Specular(SpecularMaterial {
        colour: [0.5, 0.5, 0.5, 1.0],
        specular_colour: [0.0; 3],
        power: 1.0,
        gloss: 0.0,
        full_bright: true,
        blend: ParticleBlend::Opaque,
        base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
        detail: None,
        shade: None,
        animation: moved(
            ShadeTarget::Offset {
                layer: ShadeLayer::Base,
                axis: 0,
            },
            MaterialCurve::Graph(GraphCurve {
                kind: GraphKind::Ramp,
                stretch: [1.0, 1.0],
                points: vec![[0.0, 0.0], [1.0, 1.0]],
            }),
        ),
    });
    let blinking = crate::PassLookProgram::Reflection(ReflectionMaterial {
        colour: [0.0, 0.0, 0.0, 1.0],
        cube: None,
        fresnel: [0.0, 1.0],
        bump: None,
        bump_power: 1.0,
        shade: None,
        shade_strength: 0.0,
        height: None,
        full_bright: true,
        blend: ParticleBlend::Opaque,
        animation: moved(
            ShadeTarget::Colour,
            MaterialCurve::Gradient(vec![(0.0, 0xFF08_0808), (0.5, 0xFF60_6060)]),
        ),
    });
    for (name, program) in [("belt", belt), ("blinking", blinking)] {
        r.set_world(vec![WorldBatch {
            passes: vec![crate::PassLook {
                texture: Some(halves),
                alpha_cutoff: None,
                program,
                replaces_base: true,
                one_sided: false,
                lightmapped: false,
            }],
            ..batch(mesh, RED, -3.0)
        }])
        .unwrap();
        let mut at = |t: f64| {
            r.set_animation_time(t);
            let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
            px(&img, 27, 32)[1]
        };
        let (start, half) = (at(0.0), at(1.0));
        assert!(half > 90 && start < half / 2, "{name}: {start} {half}");
    }
}

#[test]
fn the_overlay_is_drawn_over_the_world() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((1920, 1080)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    let mut ui = DrawList::default();
    ui.quads.push(Quad {
        rect: Rect {
            x: 950.0,
            y: 530.0,
            w: 20.0,
            h: 20.0,
        },
        color: Color([0.0, 0.0, 1.0, 1.0]),
    });
    let img = r.render_world_to_image(&camera(), Some(&ui), SKY).unwrap();
    assert_eq!(px(&img, 960, 540), [0, 0, 255, 255]);
    assert!(close(px(&img, 900, 540), [255, 0, 0, 255], 2));
}

/// Every map of a material wraps as its own texture says (T04-139): past the edge a bordered one is transparent black
/// (or holds its edge where the device has no borders), a clamped one its edge, a repeating one starts again.
#[test]
fn a_materials_maps_wrap_as_their_textures_say() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{ReflectionMaterial, TiledTexture};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let borders = r.has_texture_borders();
    let mesh = r.create_mesh(&square()).unwrap();
    // The left texel black, the right one white, both opaque.
    let mut map = |repeat_u: bool, border: bool| {
        r.create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![0, 0, 0, 255, 255, 255, 255, 255]],
            repeat_u,
            repeat_v: true,
            border,
            cube: false,
        })
        .unwrap()
    };
    let (repeating, clamped, bordered) = (map(true, false), map(false, false), map(false, true));
    // Every pixel reads the middle of the left texel, five images along.
    let past = |texture: TextureHandle| TiledTexture {
        texture,
        uv: [0.0, 0.0, 5.25, 0.5],
        second_uv: false,
    };
    let mut shot = |bump: Option<TiledTexture<TextureHandle>>,
                    shade: Option<TiledTexture<TextureHandle>>| {
        r.set_world(vec![WorldBatch {
            passes: vec![crate::PassLook {
                texture: None,
                alpha_cutoff: None,
                program: crate::PassLookProgram::Reflection(ReflectionMaterial {
                    colour: [0.25, 0.25, 0.25, 1.0],
                    cube: None,
                    fresnel: [0.0, 1.0],
                    bump,
                    bump_power: 0.0,
                    shade,
                    shade_strength: 1.0,
                    height: None,
                    full_bright: true,
                    blend: ParticleBlend::AdditiveAlpha,
                    animation: None,
                }),
                replaces_base: false,
                one_sided: false,
                lightmapped: false,
            }],
            ..batch(mesh, RED, -3.0)
        }])
        .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)[1]
    };
    assert!(shot(Some(past(repeating)), None) > 100, "starts again");
    assert!(shot(Some(past(clamped)), None) > 100, "holds its alpha");
    let gone = shot(Some(past(bordered)), None);
    assert_eq!(gone < 3, borders, "nothing past the border: {gone}");
    assert!(shot(None, Some(past(repeating))) < 3, "the black texel");
    assert!(shot(None, Some(past(clamped))) > 200, "the white edge");
}

#[test]
fn textures_are_sampled_and_tinted_and_cut_out() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // Left half opaque yellow, right half transparent; two texels each, so linear filtering inside a half
    // blends equal texels.
    let mut texels = Vec::new();
    for _y in 0..4 {
        texels.extend([255, 255, 0, 255, 255, 255, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    let tex = r
        .create_texture(&TextureData {
            width: 4,
            height: 4,
            format: TexelFormat::Rgba8,
            mips: vec![texels],
            repeat_u: false,
            repeat_v: false,
            border: false,
            cube: false,
        })
        .unwrap();
    let textured = |tint: [f32; 4], cutoff: Option<f32>, texture: TextureHandle| WorldBatch {
        texture: Some(texture),
        alpha_cutoff: cutoff,
        ..batch(mesh, tint, -3.0)
    };
    r.set_world(vec![textured([1.0, 0.5, 1.0, 1.0], Some(0.5), tex)])
        .unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 24, 32), [255, 128, 0, 255], 3),
        "{:?}",
        px(&img, 24, 32)
    );
    assert_eq!(px(&img, 40, 32), SKY_PX, "cut out");
}

/// A 4x4 BC1 texture of pure red with a three-level chain.
fn red_bc1() -> TextureData {
    // Both end colours pure red in RGB565, every index 0.
    let c = 0xF800u16.to_le_bytes();
    let red_block = vec![c[0], c[1], c[0], c[1], 0, 0, 0, 0];
    TextureData {
        width: 4,
        height: 4,
        format: TexelFormat::Bc1,
        mips: vec![red_block.clone(), red_block.clone(), red_block],
        repeat_u: true,
        repeat_v: true,
        border: false,
        cube: false,
    }
}

fn draws_red_with(r: &mut Renderer) {
    let tex = r.create_texture(&red_bc1()).unwrap();
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![WorldBatch {
        texture: Some(tex),
        ..batch(mesh, [1.0; 4], -3.0)
    }])
    .unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 0, 0, 255], 3),
        "{:?}",
        px(&img, 32, 32)
    );
}

#[test]
fn bc1_textures_upload_whether_or_not_the_adapter_samples_them() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    assert!(r.supports(TexelFormat::Bc1));
    draws_red_with(&mut r);
}

#[test]
fn bc1_textures_are_decoded_when_the_gpu_has_no_block_compression() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    r.force_decoded_textures_for_tests();
    assert!(!r.native_block_compression());
    draws_red_with(&mut r);
    let memory = r.texture_memory();
    assert_eq!(memory.decoded, 1);
    // 4x4 + 2x2 + 1x1 texels of 4 bytes.
    assert_eq!(memory.bytes, (16 + 4 + 1) * 4);
}

#[test]
fn bad_data_and_stale_handles_are_errors() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    let mut broken = square();
    broken.indices.push(7);
    assert!(r.create_mesh(&broken).is_err());
    let mut bad_tex = TextureData::solid([1, 2, 3, 4]);
    bad_tex.mips[0].pop();
    assert!(r.create_texture(&bad_tex).is_err());

    let mesh = r.create_mesh(&square()).unwrap();
    let tex = r
        .create_texture(&TextureData::solid([9, 9, 9, 255]))
        .unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    let mut bad = batch(mesh, RED, -3.0);
    bad.instances[0] = Mat4::from_cols_array(&[f32::NAN; 16]);
    assert!(r.set_world(vec![bad]).is_err(), "non-finite matrix");
    r.clear_world();
    assert!(
        r.set_world(vec![batch(mesh, RED, -3.0)]).is_err(),
        "mesh from before clear_world"
    );
    let fresh = r.create_mesh(&square()).unwrap();
    let stale_texture = WorldBatch {
        texture: Some(tex),
        ..batch(fresh, RED, -3.0)
    };
    assert!(
        r.set_world(vec![stale_texture]).is_err(),
        "texture from before clear_world"
    );
    // An empty world draws only the clear colour.
    r.set_world(Vec::new()).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(px(&img, 16, 16), SKY_PX);
}

#[test]
fn a_device_rebuild_drops_the_world_and_changes_the_generation() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    let generation = r.world_generation();
    r.destroy_device_for_tests();
    let img = r
        .render_world_to_image(&camera(), None, SKY)
        .expect("the frame rebuilds the device and draws");
    assert_eq!(r.stats().device_rebuilds, 1);
    assert_ne!(r.world_generation(), generation);
    assert_eq!(
        px(&img, 16, 16),
        SKY_PX,
        "the world is gone until it is uploaded again"
    );
    assert!(
        r.set_world(vec![batch(mesh, RED, -3.0)]).is_err(),
        "old handles are stale"
    );
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(close(px(&img, 16, 16), [255, 0, 0, 255], 2));
}

/// Upload a whole [`LevelScene`] the simple way: one mesh per model part, one batch per part with every instance
/// of its model.
fn upload(r: &mut Renderer, scene: &LevelScene) -> Vec<WorldBatch> {
    let textures: Vec<TextureHandle> = scene
        .textures
        .iter()
        .map(|t| r.create_texture(t).unwrap())
        .collect();
    let mut batches = Vec::new();
    for (m, model) in scene.models.iter().enumerate() {
        let instances: Vec<Mat4> = scene
            .instances
            .iter()
            .filter(|i| i.model as usize == m)
            .map(|i| i.transform.matrix())
            .collect();
        for part in &model.parts {
            let material = &scene.materials[part.material as usize];
            batches.push(WorldBatch {
                mesh: r.create_mesh(&part.mesh).unwrap(),
                texture: material.base_texture.map(|t| textures[t as usize]),
                tint: material.base_color,
                alpha_cutoff: None,
                instances: instances.clone(),
                lightmap: None,
                shade: None,
                passes: Vec::new(),
            });
        }
    }
    batches
}

#[test]
fn the_test_room_matches_its_golden_image() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((640, 360)) else {
        return;
    };
    let room = LevelScene::test_room();
    let batches = upload(&mut r, &room);
    r.set_world(batches).unwrap();
    let start = room.start();
    // From the spawn, a little above eye height, looking slightly down towards the steps.
    let cam = Camera {
        position: start.position + Vec3::new(0.0, 2.2, 0.0),
        rotation: Quat::from_rotation_y(start.yaw) * Quat::from_rotation_x(-0.25),
        ..Camera::default()
    };
    let img = r.render_world_to_image(&cam, None, SKY).unwrap();
    // Without the golden: the floor fills the bottom row, the sky does not show at the bottom.
    assert_ne!(px(&img, 320, 355), SKY_PX);
    let sky_pixels = img.pixels.chunks(4).filter(|p| *p == SKY_PX).count();
    assert!(
        sky_pixels < 640 * 360 / 2,
        "the room fills most of the view: {sky_pixels}"
    );

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/golden");
    let failures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-failures");
    let mode = Mode::from_env(failures);
    if let Err(e) = golden::check_golden(
        &dir,
        "world_test_room.png",
        &img,
        &Tolerance::default(),
        &mode,
    ) {
        panic!("{e}");
    }
}

// ---- the sky ----------------------------------------------------------------------------------------------------------

use crate::SkyBatch;
use ss2_core::math::{Mat4 as M4, Vec4};
use ss2_render_api::Projection;
use ss2_render_api::scene_data::CubeFace;
use ss2_world::scene::{test_sky_colour, test_sky_face};

/// Upload the test sky's six faces and set them as the renderer's sky.
fn test_sky(r: &mut Renderer) {
    let faces = CubeFace::ALL.map(|f| Some(r.create_texture(&test_sky_face(f)).unwrap()));
    r.set_sky(Some(SkyBatch {
        faces,
        tint: [1.0; 4],
        rotation: Quat::IDENTITY,
        size: 64.0,
        viewer_height: 0.0,
        wall_depth: 1.0,
        wall_v: 1.0,
    }))
    .unwrap();
}

/// A camera at `position` looking at `face` with its up along the face image's top.
fn facing(face: CubeFace, position: Vec3, fov_degrees: f32) -> Camera {
    let b = face.basis();
    let up = -b.down;
    let m = M4::from_cols(
        Vec4::from((b.right, 0.0)),
        Vec4::from((up, 0.0)),
        Vec4::from((-b.forward, 0.0)),
        Vec4::W,
    );
    Camera {
        position,
        rotation: Quat::from_mat4(&m),
        projection: Projection::Perspective {
            fov_y: fov_degrees.to_radians(),
            near: 0.1,
        },
    }
}

/// The pixel of a square image of `size` that shows the direction `forward + a right + b down` for a camera made by
/// [`facing`] with a field of view of `fov_degrees`.
fn pixel_towards(img: &ImageRgba8, a: f32, b: f32, fov_degrees: f32) -> [u8; 4] {
    let t = (fov_degrees.to_radians() / 2.0).tan();
    let (ndc_x, ndc_y) = (a / t, -b / t);
    let x = ((ndc_x + 1.0) / 2.0 * img.width as f32) as u32;
    let y = ((1.0 - ndc_y) / 2.0 * img.height as f32) as u32;
    px(img, x.min(img.width - 1), y.min(img.height - 1))
}

#[test]
fn every_sky_face_is_where_the_convention_puts_it_upright_and_not_mirrored() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((128, 128)) else {
        return;
    };
    test_sky(&mut r);
    let fov = 100.0;
    for face in CubeFace::ALL {
        let img = r
            .render_world_to_image(&facing(face, Vec3::ZERO, fov), None, SKY)
            .unwrap();
        let at = |a, b| pixel_towards(&img, a, b, fov);
        assert!(
            close(at(0.0, 0.0), test_sky_colour(face), 3),
            "{face:?} centre {:?}",
            at(0.0, 0.0)
        );
        assert!(
            close(at(0.0, -0.75), [255; 4], 3),
            "{face:?} top band {:?}",
            at(0.0, -0.75)
        );
        assert!(
            close(at(-0.8, -0.8), [0, 0, 0, 255], 3),
            "{face:?} top-left {:?}",
            at(-0.8, -0.8)
        );
        assert!(
            close(at(0.8, -0.8), [255; 4], 3),
            "{face:?} top-right (mirrored?) {:?}",
            at(0.8, -0.8)
        );
    }
}

#[test]
fn the_sky_is_behind_the_world_and_never_comes_closer() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    test_sky(&mut r);
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 0, 0, 255], 2),
        "the world in front"
    );
    let left = px(&img, 1, 32);
    assert!(
        close(left, test_sky_colour(CubeFace::NegZ), 3),
        "the sky around it: {left:?}"
    );
    // Far away, the sky looks the same: it moves with the camera.
    let far = Camera {
        position: Vec3::new(500.0, 80.0, -300.0),
        ..camera()
    };
    r.set_world(Vec::new()).unwrap();
    let img = r.render_world_to_image(&far, None, SKY).unwrap();
    assert!(close(px(&img, 1, 32), left, 2));
}

/// T04-074: a sky whose ring walls stop at the centre's height shows its upper halves only, and the floor is left open
/// below them.
#[test]
fn walls_that_stop_at_the_centre_leave_the_lower_half_of_the_view_open() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mut faces = CubeFace::ALL.map(|f| Some(r.create_texture(&test_sky_face(f)).unwrap()));
    faces[CubeFace::NegY.index()] = None;
    let sky = |wall_depth, wall_v| SkyBatch {
        faces,
        tint: [1.0; 4],
        rotation: Quat::IDENTITY,
        size: 64.0,
        viewer_height: 0.0,
        wall_depth,
        wall_v,
    };
    let fov = 90.0;
    let wall = test_sky_colour(CubeFace::NegZ);
    for (depth, v) in [(1.0, 1.0), (0.0, 0.5)] {
        r.set_sky(Some(sky(depth, v))).unwrap();
        let img = r
            .render_world_to_image(&facing(CubeFace::NegZ, Vec3::ZERO, fov), None, SKY)
            .unwrap();
        let above = pixel_towards(&img, -0.5, -0.2, fov);
        let below = pixel_towards(&img, -0.5, 0.3, fov);
        assert!(
            close(above, wall, 3),
            "above the horizon at {depth}: {above:?}"
        );
        if depth == 1.0 {
            assert!(
                close(below, wall, 3),
                "a plain cube goes on below: {below:?}"
            );
        } else {
            assert_eq!(below, SKY_PX, "the walls end at the horizon");
        }
    }
}

#[test]
fn a_face_without_a_texture_shows_the_tint_and_bad_skies_are_refused() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    r.set_sky(Some(SkyBatch {
        faces: [None; 6],
        tint: [0.2, 0.4, 0.6, 1.0],
        rotation: Quat::IDENTITY,
        size: 64.0,
        viewer_height: 0.0,
        wall_depth: 1.0,
        wall_v: 1.0,
    }))
    .unwrap();
    let img = r
        .render_world_to_image(&camera(), None, Color([0.0, 0.0, 0.0, 1.0]))
        .unwrap();
    assert!(
        close(px(&img, 16, 16), [51, 102, 153, 255], 2),
        "{:?}",
        px(&img, 16, 16)
    );
    assert!(
        r.set_sky(Some(SkyBatch {
            faces: [None; 6],
            tint: [f32::NAN, 0.0, 0.0, 1.0],
            rotation: Quat::IDENTITY,
            size: 64.0,
            viewer_height: 0.0,
            wall_depth: 1.0,
            wall_v: 1.0,
        }))
        .is_err()
    );
    let tex = r
        .create_texture(&TextureData::solid([1, 2, 3, 255]))
        .unwrap();
    r.clear_world();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(px(&img, 16, 16), SKY_PX, "clear_world drops the sky");
    assert!(
        r.set_sky(Some(SkyBatch {
            faces: [Some(tex), None, None, None, None, None],
            tint: [1.0; 4],
            rotation: Quat::IDENTITY,
            size: 64.0,
            viewer_height: 0.0,
            wall_depth: 1.0,
            wall_v: 1.0,
        }))
        .is_err(),
        "a texture from before clear_world"
    );
    r.set_sky(None).unwrap();
}

#[test]
fn the_test_room_under_its_sky_matches_its_golden_image() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((640, 360)) else {
        return;
    };
    let room = LevelScene::test_room();
    let batches = upload(&mut r, &room);
    r.set_world(batches).unwrap();
    test_sky(&mut r);
    let start = room.start();
    // From the spawn, looking up over the back wall and a little to the left, so three sky faces show.
    let cam = Camera {
        position: start.position + Vec3::new(0.0, 1.65, 0.0),
        rotation: Quat::from_rotation_y(0.5) * Quat::from_rotation_x(0.45),
        ..Camera::default()
    };
    let img = r.render_world_to_image(&cam, None, SKY).unwrap();
    assert!(
        !img.pixels.chunks(4).any(|p| p == SKY_PX),
        "the sky covers everything the room does not"
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/golden");
    let failures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-failures");
    let mode = Mode::from_env(failures);
    if let Err(e) = golden::check_golden(
        &dir,
        "world_test_room_sky.png",
        &img,
        &Tolerance::default(),
        &mode,
    ) {
        panic!("{e}");
    }
}

// ---- lightmaps --------------------------------------------------------------------------------------------------------

use ss2_world::scene::TEST_LIGHTMAP_TEXTURE;

/// The test room's floor alone, drawn with its lightmap, seen from 12 m straight above (the floor fills the view).
fn lit_floor(r: &mut Renderer) -> ImageRgba8 {
    let room = LevelScene::test_room();
    let floor = &room.instances[0];
    let part = &room.models[floor.model as usize].parts[0];
    let base = r
        .create_texture(
            &room.textures[room.materials[part.material as usize].base_texture.unwrap() as usize],
        )
        .unwrap();
    let lightmap = r
        .create_texture(&room.textures[TEST_LIGHTMAP_TEXTURE as usize])
        .unwrap();
    let mesh = r.create_mesh(&part.mesh).unwrap();
    r.set_world(vec![WorldBatch {
        mesh,
        texture: Some(base),
        tint: [1.0; 4],
        alpha_cutoff: None,
        instances: vec![floor.transform.matrix()],
        lightmap: Some(lightmap),
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    let above = Camera {
        position: Vec3::new(0.0, 12.0, 0.0),
        rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        ..Camera::default()
    };
    r.render_world_to_image(&above, None, SKY).unwrap()
}

#[test]
fn a_lightmapped_floor_is_full_bright_with_its_shadow_in_the_middle() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((128, 128)) else {
        return;
    };
    let img = lit_floor(&mut r);
    // From this high the floor's checker is minified to its average grey; the lightmap's shadow (60) and light (200)
    // multiply it with no light term, so the middle is 60/200 = 0.3 of the edge.
    let centre = px(&img, 64, 64);
    let edge = px(&img, 3, 64);
    let ratio = f32::from(centre[0]) / f32::from(edge[0]);
    assert!(
        (ratio - 0.3).abs() < 0.04,
        "shadow/light ratio {ratio}: {centre:?} vs {edge:?}"
    );
    assert!(
        edge[0] > 100,
        "the lit edge is bright (full bright, not the flat light): {edge:?}"
    );
    assert_eq!(centre[0], centre[1], "grey stays grey");
}

#[test]
fn the_lightmapped_floor_matches_its_golden_image() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((256, 256)) else {
        return;
    };
    let img = lit_floor(&mut r);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/golden");
    let failures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-failures");
    let mode = Mode::from_env(failures);
    if let Err(e) = golden::check_golden(
        &dir,
        "world_lightmapped_floor.png",
        &img,
        &Tolerance::default(),
        &mode,
    ) {
        panic!("{e}");
    }
}

/// The test sky placed with `rotation` and `viewer_height` (size 64).
fn placed_test_sky(r: &mut Renderer, rotation: Quat, viewer_height: f32) {
    let faces = CubeFace::ALL.map(|f| Some(r.create_texture(&test_sky_face(f)).unwrap()));
    r.set_sky(Some(SkyBatch {
        faces,
        tint: [1.0; 4],
        rotation,
        size: 64.0,
        viewer_height,
        wall_depth: 1.0,
        wall_v: 1.0,
    }))
    .unwrap();
}

#[test]
fn a_turned_sky_keeps_its_turn_in_the_world() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // Turned a quarter to the left (+90 degrees around +Y), the cube's +X face now lies towards -Z.
    placed_test_sky(
        &mut r,
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        0.0,
    );
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let centre = px(&img, 32, 40);
    assert!(
        close(centre, test_sky_colour(CubeFace::PosX), 3),
        "looking down -Z: {centre:?}"
    );
    // Not turned: the -Z face.
    placed_test_sky(&mut r, Quat::IDENTITY, 0.0);
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(close(px(&img, 32, 40), test_sky_colour(CubeFace::NegZ), 3));
    // A placement that is not a rotation is refused.
    let bad = SkyBatch {
        faces: [None; 6],
        tint: [1.0; 4],
        rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 2.0),
        size: 64.0,
        viewer_height: 0.0,
        wall_depth: 1.0,
        wall_v: 1.0,
    };
    assert!(r.set_sky(Some(bad)).is_err());
}

#[test]
fn a_viewer_high_in_the_cube_sees_the_ceiling_sooner() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // Looking 20 degrees up from facing -Z: from the centre the ray meets the -Z face; from 80 % of the way to the
    // ceiling (viewer height 0.8 x half-extent 64 = 51.2) it meets the ceiling first.
    let up = Camera {
        rotation: Quat::from_rotation_x(20f32.to_radians()),
        ..camera()
    };
    placed_test_sky(&mut r, Quat::IDENTITY, 0.0);
    let img = r.render_world_to_image(&up, None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), test_sky_colour(CubeFace::NegZ), 3),
        "{:?}",
        px(&img, 32, 32)
    );
    placed_test_sky(&mut r, Quat::IDENTITY, 51.2);
    let img = r.render_world_to_image(&up, None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), test_sky_colour(CubeFace::PosY), 3),
        "{:?}",
        px(&img, 32, 32)
    );
}

/// RFC 0013 amendment 47, T04-141: a one-sided surface is drawn from its front alone, and a mirrored placement's front
/// is still its front; every other surface from both sides.
#[test]
fn a_one_sided_surface_shows_its_front_alone() {
    use ss2_render_api::scene_data::SpecularMaterial;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let white = r.create_texture(&TextureData::solid([255; 4])).unwrap();
    let mesh = r.create_mesh(&square()).unwrap();
    let mut seen = |one_sided: bool, in_pass: bool, place: Mat4| {
        let look = crate::ShadeLook {
            shades: [None; 3],
            one_sided: one_sided && !in_pass,
            ..shade_on(
                white,
                false,
                ss2_render_api::particles::ParticleBlend::Opaque,
            )
        };
        let passes = if in_pass {
            vec![crate::PassLook {
                texture: None,
                alpha_cutoff: None,
                program: crate::PassLookProgram::Specular(SpecularMaterial {
                    colour: [0.5; 4],
                    specular_colour: [0.0; 3],
                    power: 1.0,
                    gloss: 0.0,
                    full_bright: true,
                    base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
                    detail: None,
                    shade: None,
                    blend: ss2_render_api::particles::ParticleBlend::Opaque,
                    animation: None,
                }),
                replaces_base: true,
                one_sided,
                lightmapped: false,
            }]
        } else {
            Vec::new()
        };
        r.set_world(vec![WorldBatch {
            texture: Some(white),
            shade: Some(look),
            instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0)) * place],
            passes,
            ..batch(mesh, [1.0; 4], -3.0)
        }])
        .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32) != SKY_PX
    };
    let turned = Mat4::from_rotation_y(std::f32::consts::PI);
    let mirrored = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    for in_pass in [false, true] {
        assert!(seen(true, in_pass, Mat4::IDENTITY), "the front");
        assert!(!seen(true, in_pass, turned), "the back");
        assert!(seen(true, in_pass, mirrored), "a mirrored front");
        assert!(!seen(true, in_pass, turned * mirrored), "a mirrored back");
        assert!(seen(false, in_pass, turned), "the back of a two-sided one");
    }
}

/// A see-through surface does not turn the fog's colour: it fades out by the squared share the fog leaves (T04-140).
#[test]
fn fog_fades_a_see_through_surface_out() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let white = r.create_texture(&TextureData::solid([255; 4])).unwrap();
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![WorldBatch {
        texture: Some(white),
        shade: Some(crate::ShadeLook {
            shades: [None; 3],
            ..shade_on(
                white,
                false,
                ss2_render_api::particles::ParticleBlend::Alpha,
            )
        }),
        ..batch(mesh, [1.0; 4], -3.0)
    }])
    .unwrap();
    let mut shot = |strength: f32| {
        r.set_fog(Some(ss2_render_api::scene_data::Fog {
            colour: [1.0, 0.0, 0.0],
            near: 0.1,
            far: 0.2,
            strength,
            clip: None,
        }))
        .unwrap();
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        px(&img, 32, 32)
    };
    let (clear, half, full) = (shot(0.0), shot(0.5), shot(1.0));
    assert_ne!(clear, SKY_PX);
    assert_eq!(full, SKY_PX, "nothing of it is left");
    // Half the fog leaves half of it, squared a quarter; blended in stored values, as the game does.
    let want = [0, 1, 2].map(|c| {
        let (sky, own) = (u32::from(SKY_PX[c]), u32::from(clear[c]));
        ((3 * sky + own) / 4) as u8
    });
    let want = [want[0], want[1], want[2], half[3]];
    assert!(close(half, want, 2), "{clear:?} {half:?}");
}

#[test]
fn fog_greys_out_the_far_surface_and_leaves_the_near_one_and_the_sky_alone() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let blue = ss2_render_api::scene_data::Fog {
        colour: [0.0, 0.0, 1.0],
        near: 10.0,
        far: 20.0,
        strength: 1.0,
        clip: None,
    };
    // A red square 3 m away is before the fog starts.
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    r.set_fog(Some(blue)).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 0, 0, 255], 2),
        "{:?}",
        px(&img, 32, 32)
    );
    // 30 m away (scaled to fill the same view) it is past the far distance: all fog.
    let mut far = batch(mesh, RED, -30.0);
    far.instances = vec![Mat4::from_scale_rotation_translation(
        Vec3::splat(10.0),
        Quat::IDENTITY,
        Vec3::new(0.0, 0.0, -30.0),
    )];
    r.set_world(vec![far]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [0, 0, 255, 255], 2),
        "{:?}",
        px(&img, 32, 32)
    );
    // Half strength: half way (the target is sRGB, so compare in linear terms loosely: neither pure colour).
    r.set_fog(Some(ss2_render_api::scene_data::Fog {
        strength: 0.5,
        clip: None,
        ..blue
    }))
    .unwrap();
    let mid = px(
        &r.render_world_to_image(&camera(), None, SKY).unwrap(),
        32,
        32,
    );
    assert!(mid[0] > 100 && mid[2] > 100, "{mid:?}");
    // No fog: the far square shows its own colour again.
    r.set_fog(None).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 0, 0, 255], 2),
        "{:?}",
        px(&img, 32, 32)
    );
    // The sky is never fogged.
    r.clear_world();
    r.set_fog(Some(blue)).unwrap();
    test_sky(&mut r);
    let fogged = r.render_world_to_image(&camera(), None, SKY).unwrap();
    r.set_fog(None).unwrap();
    let clear = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(fogged.pixels, clear.pixels);
    // A bad fog is refused and the old one kept.
    assert!(
        r.set_fog(Some(ss2_render_api::scene_data::Fog { far: 1.0, ..blue }))
            .is_err()
    );
}

/// The haze's far clip (RFC 0013 amendment 73, T04-145): what lies past it is not drawn, the sky stays, a far plane
/// beyond it changes nothing, and no clip leaves the picture as it was.
#[test]
fn the_hazes_far_clip_cuts_the_world_but_not_the_sky() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // A red square 30 m away (scaled to fill the same view); the fog itself is far past it.
    let mut far = batch(mesh, RED, -30.0);
    far.instances = vec![Mat4::from_scale_rotation_translation(
        Vec3::splat(10.0),
        Quat::IDENTITY,
        Vec3::new(0.0, 0.0, -30.0),
    )];
    r.set_world(vec![far]).unwrap();
    let fog = |clip: Option<f32>| ss2_render_api::scene_data::Fog {
        colour: [0.0, 0.0, 1.0],
        near: 1000.0,
        far: 2000.0,
        strength: 1.0,
        clip,
    };
    let mut shot = |clip: Option<f32>| {
        r.set_fog(Some(fog(clip))).unwrap();
        px(
            &r.render_world_to_image(&camera(), None, SKY).unwrap(),
            32,
            32,
        )
    };
    let (open, beyond, inside, on) = (
        shot(None),
        shot(Some(500.0)),
        shot(Some(20.0)),
        shot(Some(29.0)),
    );
    assert!(close(open, [255, 0, 0, 255], 2), "{open:?}");
    assert_eq!(beyond, open, "a far plane past it changes nothing");
    assert_eq!(inside, SKY_PX, "cut: the sky shows");
    assert_eq!(on, SKY_PX, "cut just short of it");
    // The sky is drawn as it was while the world is cut.
    r.clear_world();
    test_sky(&mut r);
    let clipped = {
        r.set_fog(Some(fog(Some(5.0)))).unwrap();
        r.render_world_to_image(&camera(), None, SKY).unwrap()
    };
    r.set_fog(Some(fog(None))).unwrap();
    let plain = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(clipped.pixels, plain.pixels);
}

#[test]
fn a_missing_floor_is_left_open_under_a_ceiling_and_tinted_without_one() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    let tint = [0.2, 0.4, 0.6, 1.0];
    let ceiling = r
        .create_texture(&TextureData::solid([255, 255, 255, 255]))
        .unwrap();
    let down = facing(CubeFace::NegY, Vec3::ZERO, 60.0);
    let black = Color([0.0, 0.0, 0.0, 1.0]);
    // Floor missing, ceiling present: looking straight down shows the clear colour (an open bottom).
    let mut faces = [None; 6];
    faces[CubeFace::PosY.index()] = Some(ceiling);
    r.set_sky(Some(SkyBatch {
        faces,
        tint,
        rotation: Quat::IDENTITY,
        size: 64.0,
        viewer_height: 0.0,
        wall_depth: 1.0,
        wall_v: 1.0,
    }))
    .unwrap();
    let img = r.render_world_to_image(&down, None, black).unwrap();
    assert_eq!(px(&img, 16, 16), [0, 0, 0, 255], "open bottom");
    // No ceiling either: the floor is drawn in the tint like every other face.
    r.set_sky(Some(SkyBatch {
        faces: [None; 6],
        tint,
        rotation: Quat::IDENTITY,
        size: 64.0,
        viewer_height: 0.0,
        wall_depth: 1.0,
        wall_v: 1.0,
    }))
    .unwrap();
    let img = r.render_world_to_image(&down, None, black).unwrap();
    assert!(
        close(px(&img, 16, 16), [51, 102, 153, 255], 2),
        "{:?}",
        px(&img, 16, 16)
    );
}

fn test_bloom(fade: f32, ramp: f32) -> ss2_render_api::scene_data::Bloom {
    ss2_render_api::scene_data::Bloom {
        colour: [1.0, 1.0, 1.0, 1.0],
        fade,
        strength: 1.0,
        blur: 1.0,
        balance: 1.0,
        // Everything passes the high-pass (k = 1), so the spread itself is visible.
        high_pass: 1.0,
        ramp,
    }
}

#[test]
fn a_bright_square_glows_past_its_edge_and_a_zero_fade_adds_nothing() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((256, 256)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // A white square 3 m away covers the middle of the view; the rest is black.
    r.set_world(vec![batch(mesh, [1.0; 4], -3.0)]).unwrap();
    let black = Color([0.0, 0.0, 0.0, 1.0]);
    let plain = r.render_world_to_image(&camera(), None, black).unwrap();
    // Find the square's left edge on the middle row, and look a few pixels outside it.
    let edge = (0..128)
        .find(|&x| px(&plain, x, 128)[0] > 200)
        .expect("the square is drawn");
    assert!(
        edge > 12,
        "there is black to the left of the square: {edge}"
    );
    // The 128-texel canvas the blur works on is two pixels a texel here.
    let outside = edge - 6;
    assert_eq!(px(&plain, outside, 128)[..3], [0, 0, 0]);

    r.set_blooms(&[test_bloom(1.0, 2.0)]).unwrap();
    let bloomed = r.render_world_to_image(&camera(), None, black).unwrap();
    let glow = px(&bloomed, outside, 128);
    assert!(glow[0] > 8, "the glow reaches past the edge: {glow:?}");
    assert!(
        px(&bloomed, 128, 128)[0] >= px(&plain, 128, 128)[0],
        "the square is not darkened"
    );

    // A bloom the camera is at the edge of (fade 0) adds nothing at all.
    r.set_blooms(&[test_bloom(0.0, 2.0)]).unwrap();
    let faded = r.render_world_to_image(&camera(), None, black).unwrap();
    assert_eq!(faded.pixels, plain.pixels);

    // Two blooms run in turn, each on the other's result: stronger than one, and the order matters.
    r.set_blooms(&[test_bloom(1.0, 2.0), test_bloom(1.0, 0.0)])
        .unwrap();
    let both = r.render_world_to_image(&camera(), None, black).unwrap();
    assert!(
        px(&both, outside, 128)[0] > glow[0],
        "{:?} vs {glow:?}",
        px(&both, outside, 128)
    );
    r.set_blooms(&[test_bloom(1.0, 0.0), test_bloom(1.0, 2.0)])
        .unwrap();
    let swapped = r.render_world_to_image(&camera(), None, black).unwrap();
    assert_ne!(
        both.pixels, swapped.pixels,
        "each bloom sees the one before it"
    );

    // T03-104: what a pass binds is kept from frame to frame, and takes the numbers of the frame it is in.
    r.set_blooms(&[test_bloom(1.0, 2.0)]).unwrap();
    let again = r.render_world_to_image(&camera(), None, black).unwrap();
    assert!(again.pixels == bloomed.pixels, "as the first time");
    r.set_blooms(&[test_bloom(1.0, 0.0), test_bloom(1.0, 2.0)])
        .unwrap();

    // A bad bloom is refused and the old ones are kept; an empty list turns bloom off.
    let mut bad = test_bloom(1.0, 1.0);
    bad.fade = 2.0;
    assert!(r.set_blooms(&[bad]).is_err());
    r.set_blooms(&[]).unwrap();
    let off = r.render_world_to_image(&camera(), None, black).unwrap();
    assert_eq!(off.pixels, plain.pixels);
}

/// T04-156: a bloom added onto the texture the world was drawn into (the render-scale target, the picture FXAA reads) is the
/// picture of the old way, an intermediate texture and a copy of it.
#[test]
fn a_bloom_added_onto_the_picture_is_the_one_that_was_copied() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((256, 256)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, [1.0; 4], -3.0)]).unwrap();
    r.set_blooms(&[test_bloom(1.0, 2.0), test_bloom(0.7, 0.0)])
        .unwrap();
    let black = Color([0.0, 0.0, 0.0, 1.0]);
    // Each way of drawing that has a texture of its own to draw the world into: the render scale, FXAA, both.
    for (scale, fxaa) in [(0.5, false), (1.0, true), (0.75, true)] {
        r.set_render_scale(scale);
        r.set_fxaa(fxaa);
        r.set_bloom_copies_for_tests(true);
        let copied = r.render_world_to_image(&camera(), None, black).unwrap();
        r.set_bloom_copies_for_tests(false);
        let onto = r.render_world_to_image(&camera(), None, black).unwrap();
        assert!(
            copied.pixels == onto.pixels,
            "scale {scale}, fxaa {fxaa}: the same picture"
        );
        let plain = {
            r.set_blooms(&[]).unwrap();
            let p = r.render_world_to_image(&camera(), None, black).unwrap();
            r.set_blooms(&[test_bloom(1.0, 2.0), test_bloom(0.7, 0.0)])
                .unwrap();
            p
        };
        assert_ne!(plain.pixels, onto.pixels, "the bloom is in it");
    }
}

#[test]
fn with_the_sky_fog_option_the_sky_takes_the_flat_fog_colour_only_while_there_is_fog() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    test_sky(&mut r);
    let blue = ss2_render_api::scene_data::Fog {
        colour: [0.0, 0.0, 1.0],
        near: 10.0,
        far: 20.0,
        strength: 1.0,
        clip: None,
    };
    let clear = r.render_world_to_image(&camera(), None, SKY).unwrap();
    // The option alone changes nothing without fog.
    r.set_sky_fog(true);
    assert_eq!(
        r.render_world_to_image(&camera(), None, SKY)
            .unwrap()
            .pixels,
        clear.pixels
    );
    // With fog the whole sky is the fog colour, whatever its faces show.
    r.set_fog(Some(blue)).unwrap();
    let fogged = r.render_world_to_image(&camera(), None, SKY).unwrap();
    for (x, y) in [(5, 5), (32, 32), (60, 50)] {
        assert!(
            close(px(&fogged, x, y), [0, 0, 255, 255], 2),
            "{:?}",
            px(&fogged, x, y)
        );
    }
    // Off again: the sky is clear even in fog.
    r.set_sky_fog(false);
    assert_eq!(
        r.render_world_to_image(&camera(), None, SKY)
            .unwrap()
            .pixels,
        clear.pixels
    );
}

// ---- render scale (roadmap T04-020b) ---------------------------------------------------------------------

#[test]
fn render_scale_is_clamped_and_ignores_non_finite_values() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    assert_eq!(r.render_scale(), 1.0, "1.0 by default");
    r.set_render_scale(0.1);
    assert_eq!(r.render_scale(), 0.5, "clamped to the minimum");
    r.set_render_scale(2.0);
    assert_eq!(r.render_scale(), 1.0, "clamped to the maximum");
    r.set_render_scale(0.75);
    assert_eq!(r.render_scale(), 0.75);
    r.set_render_scale(f32::NAN);
    assert_eq!(r.render_scale(), 0.75, "a non-finite value is ignored");
}

#[test]
fn a_changed_world_sampling_drops_the_world_and_an_unchanged_one_does_not() {
    use ss2_render_api::texture_sampling::WorldSampling;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let start = r.world_generation();
    let same = r.set_world_sampling(WorldSampling::default());
    assert_eq!(same, WorldSampling::default());
    assert_eq!(r.world_generation(), start, "nothing changed");
    let low = r.set_world_sampling(WorldSampling {
        anisotropy: 4,
        skipped_mips: 1,
    });
    assert_eq!((low.anisotropy, low.skipped_mips), (4, 1));
    assert_ne!(r.world_generation(), start, "the world is uploaded again");
}

/// A grey checker of `size` squared texels, squares of `size / 8`, with its whole mip chain (box filtered).
fn checker_with_mips(size: u32) -> TextureData {
    let mut level: Vec<u8> = (0..size * size)
        .flat_map(|i| {
            let (x, y) = (i % size, i / size);
            let v = if ((x * 8 / size) + (y * 8 / size)).is_multiple_of(2) {
                230
            } else {
                25
            };
            [v, v, v, 255]
        })
        .collect();
    let mut mips = vec![level.clone()];
    let mut side = size;
    while side > 1 {
        let half = side / 2;
        level = (0..half * half)
            .flat_map(|i| {
                let (x, y) = (i % half, i / half);
                let at = |dx: u32, dy: u32| {
                    u32::from(level[(((y * 2 + dy) * side + x * 2 + dx) * 4) as usize])
                };
                let v = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4) as u8;
                [v, v, v, 255]
            })
            .collect();
        mips.push(level.clone());
        side = half;
    }
    TextureData {
        width: size,
        height: size,
        format: TexelFormat::Rgba8,
        mips,
        repeat_u: false,
        repeat_v: false,
        ..TextureData::solid([255; 4])
    }
}

/// T05-010: a lightmap is read without anisotropy whatever the quality setting says (the original sets a lightmap's
/// anisotropy to 1; its `lmp_bAllowAnisotropy` is 0 at every quality level), while a base texture follows the setting.
/// A big floor seen at a grazing angle with a checker as its lightmap looks the same at 16x and at 1x.
#[test]
fn a_lightmap_is_read_without_anisotropy_whatever_the_quality_says() {
    use ss2_render_api::texture_sampling::WorldSampling;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((128, 128)) else {
        return;
    };
    let mut data = square();
    data.lightmap_uvs = Some(data.vertices.iter().map(|v| v.uv).collect());
    let floor = Mat4::from_scale_rotation_translation(
        Vec3::splat(20.0),
        Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        Vec3::ZERO,
    );
    let camera = Camera {
        position: Vec3::new(0.0, 0.4, 4.0),
        rotation: Quat::from_rotation_x(-0.02),
        ..Camera::default()
    };
    let mut shot = |anisotropy: u8, lightmapped: bool| {
        r.set_world_sampling(WorldSampling {
            anisotropy,
            skipped_mips: 0,
        });
        let mesh = r.create_mesh(&data).unwrap();
        let checker = r.create_texture(&checker_with_mips(64)).unwrap();
        r.set_world(vec![WorldBatch {
            mesh,
            texture: (!lightmapped).then_some(checker),
            tint: [1.0; 4],
            alpha_cutoff: None,
            instances: vec![floor],
            lightmap: lightmapped.then_some(checker),
            shade: None,
            passes: Vec::new(),
        }])
        .unwrap();
        r.render_world_to_image(&camera, None, SKY).unwrap()
    };
    let (sharp, plain) = (shot(16, true), shot(1, true));
    assert!(
        sharp.pixels == plain.pixels,
        "a lightmap's anisotropy follows the quality setting"
    );
    // The checker is there to see (the picture is not one flat colour).
    let first = px(&sharp, 64, 80);
    assert!(
        (0..128).any(|y| px(&sharp, 64, y) != first),
        "the lightmap's checker shows"
    );
    // A base texture does follow it where the adapter filters anisotropically (a software one may not).
    let (base_sharp, base_plain) = (shot(16, false), shot(1, false));
    eprintln!(
        "base texture differs between 16x and 1x: {}",
        base_sharp.pixels != base_plain.pixels
    );
}

#[test]
fn a_render_at_half_scale_uses_a_half_size_intermediate_and_a_full_size_final_image() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    r.set_render_scale(0.5);
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(
        (img.width, img.height),
        (64, 64),
        "the final image is always full size"
    );
    assert_eq!(
        r.scaled_target_size_for_tests(),
        Some((32, 32)),
        "the world was rendered into a half-size intermediate"
    );
    // The square still shows, upscaled (bilinearly, so a looser tolerance than the full-scale pixel checks
    // elsewhere in this file).
    assert!(
        close(px(&img, 32, 32), [255, 0, 0, 255], 60),
        "{:?}",
        px(&img, 32, 32)
    );
    assert_eq!(
        px(&img, 0, 0),
        SKY_PX,
        "the clear colour around the square, still full size"
    );
}

/// T04-177: the pass of the interface begins with the smaller picture of the world, and only when there is a world.
#[test]
fn the_interface_lies_over_an_upscaled_world_and_the_next_picture_without_one_forgets_it() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    r.set_render_scale(0.5);
    let mut ui = DrawList::default();
    // The left half of the canvas, half see-through, so that what lies under it counts.
    ui.quads.push(Quad {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: 960.0,
            h: 1080.0,
        },
        color: Color([0.0, 0.0, 1.0, 0.5]),
    });
    let plain = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let both = r.render_world_to_image(&camera(), Some(&ui), SKY).unwrap();
    let (left, right) = (px(&both, 28, 32), px(&both, 36, 32));
    assert!(close(left, [128, 0, 128, 255], 60), "{left:?}");
    assert_eq!(right, px(&plain, 36, 32), "the world beside it");
    let alone = r.render_to_image(&ui, SKY).unwrap();
    assert_eq!(px(&alone, 36, 32), SKY_PX, "no world, none shown");
}

#[test]
fn render_scale_at_1_0_renders_straight_into_the_target_with_no_intermediate() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    assert_eq!(r.scaled_target_size_for_tests(), None, "none made yet");
    let _ = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(
        r.scaled_target_size_for_tests(),
        None,
        "the default scale never allocates an intermediate target"
    );
}

#[test]
fn render_scale_golden_images_are_unchanged_at_scale_1_0() {
    // render_scale defaults to 1.0, so every golden image elsewhere in this file already covers this; this
    // test only pins down that turning the scale down and back up again changes nothing at 1.0.
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![batch(mesh, RED, -3.0)]).unwrap();
    let before = r.render_world_to_image(&camera(), None, SKY).unwrap();
    r.set_render_scale(0.5);
    let _ = r.render_world_to_image(&camera(), None, SKY).unwrap();
    r.set_render_scale(1.0);
    let after = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert_eq!(before.pixels, after.pixels, "1.0 is pixel-identical again");
}

/// A refracting surface (RFC 0013 amendment 25, T04-078) shows the picture behind it moved by its bump map: with a
/// mid-grey colour and no mask it passes the picture through unchanged, and a bump map that points along +x moves it
/// right in crop units by a tenth of the ripple times the square of the angle term (per vertex, as the game's
/// program). Behind it the left half is red and the right half green, so a point just
/// left of the middle shows green once moved.
#[test]
fn a_refracting_surface_shows_the_picture_behind_moved_by_its_bump_map() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((128, 128)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // Each half: a square 20 m wide whose inner edge is on the middle of the screen.
    let half = |x: f32, tint| WorldBatch {
        instances: vec![
            Mat4::from_translation(Vec3::new(x, 0.0, -6.0)) * Mat4::from_scale(Vec3::splat(10.0)),
        ],
        ..batch(mesh, tint, -6.0)
    };
    r.set_world(vec![half(-10.0, RED), half(10.0, GREEN)])
        .unwrap();
    let pane = square();
    let layered = r
        .create_layered_mesh(&pane, &vec![[0.0; 2]; pane.vertices.len()])
        .unwrap();
    // Every texel (255, 128): the bump points along +x.
    let bump = r
        .create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![255, 128, 128, 255]],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
        .unwrap();
    // The 2 m square 3 m away: 58 % of the screen across, at full strength; its corners' angle term is 0.82.
    let refraction = |ripple: f32| crate::RefractionBatch {
        mesh: layered,
        bounds: ss2_render_api::Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        look: crate::RefractionLook {
            bump: Some((bump, [1.0, 1.0, 0.0, 0.0])),
            mask: None,
            colour: [0.5, 0.5, 0.5, 1.0],
            distortion: 0.0,
            ripple,
            two_sided: false,
            animation: None,
        },
        instances: vec![at(-3.0)],
    };
    // No ripple: the picture as it is.
    r.set_refraction(vec![refraction(0.0)]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 58, 64), [255, 0, 0, 255], 3),
        "{:?}",
        px(&img, 58, 64)
    );
    assert!(
        close(px(&img, 70, 64), [0, 255, 0, 255], 3),
        "{:?}",
        px(&img, 70, 64)
    );
    // A ripple of 2: moved by 0.2 x 0.82 x 0.58 of the screen, about 12 pixels; outside the square nothing moves.
    r.set_refraction(vec![refraction(2.0)]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 58, 64), [0, 255, 0, 255], 3),
        "{:?}",
        px(&img, 58, 64)
    );
    assert!(
        close(px(&img, 48, 64), [255, 0, 0, 255], 3),
        "{:?}",
        px(&img, 48, 64)
    );
    assert!(
        close(px(&img, 10, 64), [255, 0, 0, 255], 3),
        "{:?}",
        px(&img, 10, 64)
    );

    // Move the pane off-center. Its right edge projects to x=123, with a blue stripe from x=125 onward.
    // The ripple carries x=118 past that edge, where it should still see the last green texel of the crop.
    r.set_world(vec![
        half(3.3 - 10.0, GREEN),
        half(3.3 + 10.0, [0.0, 0.0, 1.0, 1.0]),
    ])
    .unwrap();
    let mut pane = refraction(2.0);
    pane.instances = vec![Mat4::from_translation(Vec3::new(0.6, 0.0, -3.0))];
    r.set_refraction(vec![pane.clone()]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(close(px(&img, 126, 64), [0, 0, 255, 255], 3));
    assert!(
        close(px(&img, 118, 64), [0, 255, 0, 255], 3),
        "the displaced sample saw past the crop: {:?}",
        px(&img, 118, 64)
    );

    // The second pane reuses the exact same crop size. It should see the first pane's tint in the current frame.
    pane.look.ripple = 0.0;
    let mut tinted = pane.clone();
    tinted.look.colour[1] = 0.25;
    r.set_refraction(vec![tinted.clone()]).unwrap();
    let first = r.render_world_to_image(&camera(), None, SKY).unwrap();
    r.set_refraction(vec![tinted, pane]).unwrap();
    let both = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(px(&first, 86, 64)[1] < 200);
    assert!(
        close(px(&both, 86, 64), px(&first, 86, 64), 3),
        "the second pane lost the first pane's tint: {:?}",
        px(&both, 86, 64)
    );
}

/// What flies about refracts too (RFC 0013 amendment 41, T04-087): its batches are drawn after the level's, and
/// replacing either list leaves the other alone.
#[test]
fn moving_glass_is_drawn_with_the_levels_and_goes_away_alone() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((128, 128)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![WorldBatch {
        instances: vec![
            Mat4::from_translation(Vec3::new(0.0, 0.0, -6.0)) * Mat4::from_scale(Vec3::splat(10.0)),
        ],
        ..batch(mesh, GREEN, -6.0)
    }])
    .unwrap();
    let pane = square();
    let layered = r
        .create_layered_mesh(&pane, &vec![[0.0; 2]; pane.vertices.len()])
        .unwrap();
    // A pane that darkens what is behind it, left or right of the middle.
    let at_x = |x: f32| crate::RefractionBatch {
        mesh: layered,
        bounds: ss2_render_api::Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        look: crate::RefractionLook {
            bump: None,
            mask: None,
            colour: [0.5, 0.0, 0.5, 1.0],
            distortion: 0.0,
            ripple: 0.0,
            two_sided: false,
            animation: None,
        },
        instances: vec![Mat4::from_translation(Vec3::new(x, 0.0, -4.0))],
    };
    let dark = |r: &mut Renderer| {
        let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
        [px(&img, 40, 64)[1] < 220, px(&img, 88, 64)[1] < 220]
    };
    assert_eq!(dark(&mut r), [false, false]);
    r.set_moving_refraction(&[at_x(1.2)]).unwrap();
    assert_eq!(dark(&mut r), [false, true], "the moving one alone");
    r.set_refraction(vec![at_x(-1.2)]).unwrap();
    assert_eq!(
        dark(&mut r),
        [true, true],
        "the level's keeps the moving one"
    );
    r.set_moving_refraction(&[]).unwrap();
    assert_eq!(dark(&mut r), [true, false], "the moving one is gone");
    r.set_moving_refraction(&[at_x(1.2)]).unwrap();
    r.set_refraction(Vec::new()).unwrap();
    assert_eq!(dark(&mut r), [false, true], "the level's is gone");
}

#[test]
fn refraction_filters_the_stored_picture_colors_on_an_srgb_target() {
    let _gpu = gpu_test_guard();
    let Some(mut r) =
        crate::ui_gpu_tests::renderer_with_format(wgpu::TextureFormat::Rgba8UnormSrgb, (128, 128))
    else {
        return;
    };
    let camera = Camera {
        projection: Projection::Orthographic {
            height: 128.0,
            near: 0.1,
            far: 10.0,
        },
        ..camera()
    };
    let quad = square();
    let mesh = r.create_mesh(&quad).unwrap();
    let pane = r
        .create_layered_mesh(&quad, &vec![[0.0; 2]; quad.vertices.len()])
        .unwrap();
    let placed = |x, z, half_width, half_height| {
        Mat4::from_translation(Vec3::new(x, 0.0, z))
            * Mat4::from_scale(Vec3::new(half_width, half_height, 1.0))
    };
    // White begins at x=65. At mip 1 the scratch width is 32, so its middle two texels read solid black and white.
    r.set_world(vec![WorldBatch {
        instances: vec![placed(33.0, -6.0, 32.0, 64.0)],
        ..batch(mesh, [1.0; 4], -6.0)
    }])
    .unwrap();
    r.set_refraction_mip(1);
    r.set_refraction(vec![crate::RefractionBatch {
        mesh: pane,
        bounds: ss2_render_api::Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        look: crate::RefractionLook {
            bump: None,
            mask: None,
            colour: [0.5, 0.5, 0.5, 1.0],
            distortion: 0.0,
            ripple: 0.0,
            two_sided: false,
            animation: None,
        },
        instances: vec![placed(0.5, -3.0, 32.5, 48.0)],
    }])
    .unwrap();
    let img = r
        .render_world_to_image(&camera, None, Color([0.0, 0.0, 0.0, 1.0]))
        .unwrap();
    // The crop runs from x=32 to x=97, so pixel x=64 samples exactly halfway between those scratch texels.
    assert!(
        close(px(&img, 64, 64), [128, 128, 128, 255], 3),
        "{:?}",
        px(&img, 64, 64)
    );
}

/// T04-080: a skinned draw with a refraction look bends and tints what is behind it where it stands now, and its own
/// plain draw (here opaque red) is not made.
#[test]
fn a_refracting_skinned_draw_follows_its_transform() {
    use ss2_render_api::skinning::{SkinnedMeshData, SkinnedVertex};
    let Some(mut r) = offscreen((128, 128)) else {
        return;
    };
    let quad = square();
    let mesh = r.create_mesh(&quad).unwrap();
    r.set_world(vec![batch(mesh, [1.0; 4], -6.0)]).unwrap();
    let skinned = r
        .create_skinned_mesh(&SkinnedMeshData {
            vertices: quad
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
            indices: quad.indices.clone(),
            inverse_bind: vec![Mat4::IDENTITY],
            lightmap_uvs: None,
            shapes: Vec::new(),
        })
        .unwrap();
    r.set_skinned(vec![crate::SkinnedDraw {
        mesh: skinned,
        texture: None,
        tint: [1.0, 0.0, 0.0, 1.0],
        alpha_cutoff: None,
        transform: at(-3.0),
        palette: vec![Mat4::IDENTITY].into(),
        bounds: ss2_render_api::Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        lightmap: None,
        shade: None,
        passes: Vec::new(),
        refraction: Some(crate::RefractionLook {
            bump: None,
            mask: None,
            colour: [0.5, 0.25, 0.5, 1.0],
            distortion: 0.0,
            ripple: 0.0,
            two_sided: false,
            animation: None,
        }),
    }])
    .unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let through = px(&img, 64, 64);
    assert!(
        through[0] > 200 && through[1] < 200 && through[2] > 200,
        "the white wall seen through the pane, its green halved: {through:?}"
    );
    r.set_skinned_transform(0, Mat4::from_translation(Vec3::new(50.0, 0.0, -3.0)))
        .unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(
        close(px(&img, 64, 64), [255, 255, 255, 255], 3),
        "moved away: {:?}",
        px(&img, 64, 64)
    );
}

/// T09-280: a list that holds the looks of the one before builds only the ones that are new, and draws as a renderer
/// that was never given another list does: textured, lightmapped, animated, two-pass and blended batches among them,
/// lit by the level's lights, moved, reordered, dropped, doubled and changed.
#[test]
fn a_new_list_keeps_the_looks_it_holds_and_draws_as_a_full_build_does() {
    use ss2_render_api::material_animation::{
        MaterialCurve, ShadeAnimation, ShadeTarget, ShadeTrack,
    };
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{SceneLight, SceneLightKind, ShadeMaterial, SpecularMaterial};

    let _gpu = gpu_test_guard();
    let (Some(mut kept), Some(mut full)) = (offscreen((96, 96)), offscreen((96, 96))) else {
        return;
    };
    // The same handles on both: made in the same order on two new renderers.
    let resources = |r: &mut Renderer| {
        r.set_lights(Some(vec![SceneLight {
            colour: 0x00C0_C0C0,
            ambient: 0x0040_4040,
            dark: false,
            intensity: 1.0,
            rotation: Quat::IDENTITY,
            position: Vec3::ZERO,
            kind: SceneLightKind::Directional {
                min: Vec3::splat(-100.0),
                max: Vec3::splat(100.0),
                shadow: None,
            },
        }]))
        .unwrap();
        let mut texture = |mips: Vec<u8>| {
            r.create_texture(&TextureData {
                width: 2,
                height: 1,
                format: TexelFormat::Rgba8,
                mips: vec![mips],
                repeat_u: true,
                repeat_v: true,
                border: false,
                cube: false,
            })
            .unwrap()
        };
        let stripes = texture(vec![255, 255, 255, 255, 96, 96, 96, 255]);
        let dim = texture(vec![128, 64, 255, 255, 128, 64, 255, 255]);
        (r.create_mesh(&square()).unwrap(), stripes, dim)
    };
    let (mesh, stripes, dim) = resources(&mut kept);
    assert_eq!(resources(&mut full), (mesh, stripes, dim));

    let at = |x: f32, y: f32, z: f32| vec![Mat4::from_translation(Vec3::new(x, y, z))];
    let placed = |x: f32, y: f32, z: f32| WorldBatch {
        instances: at(x, y, z),
        ..batch(mesh, [1.0; 4], z)
    };
    let shade = |colour: [f32; 4], blend, animation| crate::ShadeLook {
        colour,
        full_bright: true,
        blend,
        base_uv: ShadeMaterial::IDENTITY_UV,
        shades: [None; 3],
        add: None,
        second_uv: [false; 4],
        third_uv: [false; 4],
        one_sided: false,
        layers: None,
        animation,
    };
    let pulse = std::sync::Arc::new(ShadeAnimation {
        tracks: vec![ShadeTrack {
            target: ShadeTarget::Colour,
            period: 2.0,
            curve: MaterialCurve::Gradient(vec![
                (0.0, 0xFF00_8000),
                (0.5, 0xFF00_0080),
                (1.0, 0xFF00_8000),
            ]),
        }],
        base: ([1.0, 1.0], [0.0, 0.0], 0.0),
    });
    let specular = |colour: [f32; 4]| crate::PassLook {
        texture: None,
        alpha_cutoff: None,
        program: crate::PassLookProgram::Specular(SpecularMaterial {
            colour,
            specular_colour: [0.0; 3],
            power: 1.0,
            gloss: 0.0,
            full_bright: true,
            blend: ParticleBlend::Additive,
            base_uv: ShadeMaterial::IDENTITY_UV,
            detail: None,
            shade: None,
            animation: None,
        }),
        replaces_base: false,
        one_sided: false,
        lightmapped: false,
    };

    let textured = WorldBatch {
        texture: Some(stripes),
        alpha_cutoff: Some(0.25),
        ..placed(-2.5, 1.5, -8.0)
    };
    let lightmapped = WorldBatch {
        texture: Some(stripes),
        lightmap: Some(dim),
        ..placed(0.0, 1.5, -8.0)
    };
    let pulsing = WorldBatch {
        shade: Some(shade(
            [0.0, 0.0, 0.0, 1.0],
            ParticleBlend::Opaque,
            Some(pulse),
        )),
        ..placed(2.5, 1.5, -8.0)
    };
    let two_pass = WorldBatch {
        tint: RED,
        passes: vec![specular([0.0, 0.0, 0.25, 1.0])],
        ..placed(-2.5, -1.5, -8.0)
    };
    let pane = |colour, x: f32, z: f32| WorldBatch {
        shade: Some(shade(colour, ParticleBlend::Alpha, None)),
        ..placed(x, -1.5, z)
    };
    let red_pane = pane([0.5, 0.0, 0.0, 0.5], 0.0, -7.0);
    let green_pane = pane([0.0, 0.5, 0.0, 0.5], 0.3, -9.0);

    let first = vec![
        textured.clone(),
        lightmapped.clone(),
        pulsing.clone(),
        two_pass.clone(),
        red_pane.clone(),
        green_pane.clone(),
    ];
    kept.set_world(first.clone()).unwrap();
    assert_eq!(kept.batch_looks_built(), 6);
    let picture = |r: &mut Renderer, time: f64| {
        r.set_animation_time(time);
        r.render_world_to_image(&camera(), None, SKY).unwrap()
    };
    let before = picture(&mut kept, 0.0);
    kept.set_world(first).unwrap();
    assert_eq!(kept.batch_looks_built(), 6, "nothing is new");
    assert!(picture(&mut kept, 0.0).pixels == before.pixels);

    // Moved, reordered, one gone, one drawn twice; and three looks that differ from held ones only in what the
    // search does not go by: a pane's colour, a pass's colour and a tint.
    let second = vec![
        green_pane,
        WorldBatch {
            instances: at(-2.0, 2.0, -8.0),
            ..textured
        },
        lightmapped,
        pulsing,
        two_pass.clone(),
        WorldBatch {
            passes: vec![specular([0.0, 0.25, 0.0, 1.0])],
            instances: at(2.5, -1.5, -8.0),
            ..two_pass.clone()
        },
        WorldBatch {
            instances: at(2.5, 0.0, -8.0),
            ..two_pass
        },
        pane([0.0, 0.0, 0.5, 0.5], 0.0, -7.0),
        WorldBatch {
            tint: GREEN,
            ..placed(-2.5, 0.0, -8.0)
        },
    ];
    kept.set_world(second.clone()).unwrap();
    assert_eq!(kept.batch_looks_built(), 9, "only the three new looks");
    full.set_world(second).unwrap();
    for time in [0.0, 1.0] {
        let a = picture(&mut kept, time);
        let b = picture(&mut full, time);
        assert!(a.pixels == b.pixels, "as a full build at {time}");
        assert!(a.pixels != before.pixels, "the list did change");
    }
    assert!(
        picture(&mut kept, 0.0).pixels != picture(&mut kept, 1.0).pixels,
        "a kept look still animates"
    );

    // A refused list changes nothing.
    let held = picture(&mut kept, 0.0);
    let bad = WorldBatch {
        tint: [f32::NAN; 4],
        ..batch(mesh, RED, -3.0)
    };
    assert!(kept.set_world(vec![batch(mesh, RED, -3.0), bad]).is_err());
    assert!(picture(&mut kept, 0.0).pixels == held.pixels);
    assert_eq!(kept.batch_looks_built(), 9);
}

/// T03-095: a texture asked for twice is stored once; another one, or a new world, is not mistaken for it.
#[test]
fn the_same_texture_is_uploaded_once() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    r.clear_world();
    let red = TextureData::solid([255, 0, 0, 255]);
    let first = r.create_texture(&red).unwrap();
    assert_eq!(r.create_texture(&red).unwrap(), first);
    assert_eq!(r.texture_memory().textures, 1);
    let blue = TextureData::solid([0, 0, 255, 255]);
    assert_ne!(r.create_texture(&blue).unwrap(), first);
    let clamped = TextureData {
        repeat_u: false,
        ..red.clone()
    };
    assert_ne!(
        r.create_texture(&clamped).unwrap(),
        first,
        "read another way"
    );
    assert_eq!(r.texture_memory().textures, 3);
    r.clear_world();
    assert_ne!(r.create_texture(&red).unwrap(), first, "a new world");
    assert_eq!(r.texture_memory().textures, 1);
}

/// T03-046: a list that starts as the last one did keeps what was made for that start, and draws what a renderer draws
/// that is given the list for the first time: with lights, a pane among the kept, one of the kept half faded out, and
/// a part that joins a kept model and leaves it.
#[test]
fn a_list_that_starts_the_same_keeps_its_start_and_draws_as_a_new_one() {
    use ss2_render_api::Aabb;
    use ss2_render_api::model_cull::MeshCull;
    use ss2_render_api::scene_data::{SceneLight, SceneLightKind};
    let _gpu = gpu_test_guard();
    let size = (160, 120);
    let Some(mut kept) = offscreen(size) else {
        return;
    };
    let cull = MeshCull {
        cull: 10.0,
        fade_length: 4.0,
        object_cull: 100.0,
        bounds: Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
    };
    let resources = |r: &mut Renderer| {
        r.set_lights(Some(vec![SceneLight {
            colour: 0x00C0_C0C0,
            ambient: 0x0020_2020,
            dark: false,
            intensity: 1.0,
            rotation: Quat::IDENTITY,
            position: Vec3::new(-2.0, 1.0, -5.0),
            kind: SceneLightKind::Point {
                hot_spot: 1.0,
                fall_off: 9.0,
                cone: 7.0,
                soft: 7.0,
            },
        }]))
        .unwrap();
        let plain = r.create_mesh(&square()).unwrap();
        let mut far = square();
        for v in &mut far.vertices {
            v.position[0] += 3.0;
        }
        let far = r.create_mesh(&far).unwrap();
        let fading = r.create_mesh(&square()).unwrap();
        r.set_mesh_cull(fading, cull.clone()).unwrap();
        (plain, far, fading)
    };
    let (mesh, far, fading) = resources(&mut kept);
    let place = |mesh, tint, x: f32, y: f32| WorldBatch {
        instances: vec![Mat4::from_translation(Vec3::new(x, y, -8.0))],
        ..batch(mesh, tint, 0.0)
    };
    let mut pane = place(mesh, [1.0; 4], 0.5, 0.3);
    pane.shade = Some(crate::ShadeLook {
        colour: [0.0, 0.4, 0.0, 0.5],
        full_bright: true,
        blend: ss2_render_api::particles::ParticleBlend::Alpha,
        base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
        shades: [None; 3],
        add: None,
        second_uv: [false; 4],
        third_uv: [false; 4],
        one_sided: false,
        layers: None,
        animation: None,
    });
    let level = vec![
        place(mesh, RED, -2.0, 1.5),
        place(fading, [1.0; 4], 0.0, 1.5),
        WorldBatch {
            instances: Vec::new(),
            ..place(mesh, RED, 0.0, 0.0)
        },
        pane,
        place(mesh, [1.0; 4], -2.0, -1.5),
    ];
    let with = |rest: Vec<WorldBatch>| {
        let mut all = level.clone();
        all.extend(rest);
        all
    };
    let crowd = (0..200)
        .map(|i| place(mesh, GREEN, i as f32 * 0.01, -2.0))
        .collect();
    // What follows the level in each frame, and how many instances are made for it.
    let frames: Vec<(Vec<WorldBatch>, u64)> = vec![
        (Vec::new(), 4),
        (vec![place(mesh, GREEN, 1.0, -1.0)], 1),
        (vec![place(mesh, GREEN, 1.2, -1.0)], 1),
        // A part of the last kept model: that one is made again with it, and again when it is gone.
        (vec![place(far, GREEN, -2.0, -1.5)], 2),
        (vec![place(mesh, GREEN, 1.4, -1.0)], 2),
        (
            vec![place(mesh, GREEN, 1.4, -1.0), place(far, RED, -1.0, 0.0)],
            1,
        ),
        // More than there is room for: everything is made.
        (crowd, 204),
        (vec![place(mesh, GREEN, 1.0, -1.0)], 1),
        (Vec::new(), 0),
    ];
    let mut pictures = Vec::new();
    // T03-104: the same when the level is given once and only what follows it in each frame.
    let mut told = offscreen(size).unwrap();
    assert_eq!(resources(&mut told), (mesh, far, fading));
    told.set_world(level.clone()).unwrap();
    let serial = told.world_serial();
    for (i, (rest, made)) in frames.into_iter().enumerate() {
        let before = told.instances_made();
        told.set_world_after(5, rest.clone()).unwrap();
        let expected = if i == 0 { 0 } else { made };
        assert_eq!(told.instances_made() - before, expected, "frame {i}");
        let list = with(rest);
        let before = kept.instances_made();
        kept.set_world(list.clone()).unwrap();
        assert_eq!(kept.instances_made() - before, made, "frame {i}");
        let mut fresh = offscreen(size).unwrap();
        assert_eq!(resources(&mut fresh), (mesh, far, fading));
        fresh.set_world(list).unwrap();
        let a = kept.render_world_to_image(&camera(), None, SKY).unwrap();
        let b = fresh.render_world_to_image(&camera(), None, SKY).unwrap();
        assert!(a.pixels == b.pixels, "frame {i} as a new renderer draws it");
        let c = told.render_world_to_image(&camera(), None, SKY).unwrap();
        assert!(a.pixels == c.pixels, "frame {i} of the rest alone");
        pictures.push(a.pixels);
    }
    assert!(pictures[1] != pictures[2] && pictures[2] != pictures[3]);
    assert!(pictures[0] == pictures[8]);
    assert_eq!(told.world_serial(), serial);
    // A model read in play changes nothing of the level; one the level draws does.
    let late = told.create_mesh(&square()).unwrap();
    for (changed, made) in [(late, 1), (mesh, 5)] {
        told.set_mesh_cull(changed, cull.clone()).unwrap();
        let before = told.instances_made();
        told.set_world_after(5, vec![place(late, RED, 0.2, 0.0)])
            .unwrap();
        assert_eq!(told.instances_made() - before, made);
        told.set_world_after(5, Vec::new()).unwrap();
    }
}

/// T03-046: a pane with nothing behind it but the sky shows the sky, which is drawn after the opaque world and before
/// what blends over it; a surface far away still hides the sky.
#[test]
fn a_pane_shows_the_sky_behind_it_and_a_far_wall_hides_it() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    test_sky(&mut r);
    let mesh = r.create_mesh(&square()).unwrap();
    let mut pane = batch(mesh, [1.0; 4], -3.0);
    pane.shade = Some(crate::ShadeLook {
        colour: [0.0, 0.0, 0.0, 0.5],
        full_bright: true,
        blend: ss2_render_api::particles::ParticleBlend::Alpha,
        base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
        shades: [None; 3],
        add: None,
        second_uv: [false; 4],
        third_uv: [false; 4],
        one_sided: false,
        layers: None,
        animation: None,
    });
    r.set_world(vec![pane]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    let (through, sky) = (px(&img, 32, 32), px(&img, 1, 32));
    assert!(close(sky, test_sky_colour(CubeFace::NegZ), 3), "{sky:?}");
    let sum = |c: [u8; 4]| c[..3].iter().map(|v| u32::from(*v)).sum::<u32>();
    assert!(
        sum(through) > 0 && sum(through) < sum(sky),
        "a black pane darkens the sky behind it: {through:?} over {sky:?}"
    );
    // Far past the sky cube's own size.
    let mut wall = batch(mesh, RED, 0.0);
    wall.instances = vec![Mat4::from_scale_rotation_translation(
        Vec3::splat(2000.0),
        Quat::IDENTITY,
        Vec3::new(0.0, 0.0, -3000.0),
    )];
    r.set_world(vec![wall]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    assert!(close(px(&img, 32, 32), [255, 0, 0, 255], 2));
}

/// T03-046: the instances of a batch that the view cannot show are left out of its draws, whatever their order, and
/// those it shows a corner of are kept.
#[test]
fn what_the_view_cannot_show_is_not_drawn() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    let place = |x: f32, z: f32| Mat4::from_translation(Vec3::new(x, 0.0, z));
    let mut many = batch(mesh, RED, 0.0);
    many.instances = vec![
        place(0.0, 5.0),
        place(0.0, -5.0),
        place(1.0, -5.0),
        place(60.0, -5.0),
        // Its near edge reaches into the view.
        place(-3.5, -5.0),
        place(0.0, 40.0),
    ];
    let behind = batch(mesh, GREEN, 9.0);
    r.set_world(vec![many, behind]).unwrap();
    let seen = |camera: &Camera| -> Vec<Vec<(u32, u32)>> {
        let ends = |run: std::ops::Range<u32>| (run.start, run.end);
        let batches = r.runs_seen(camera).into_iter();
        batches
            .map(|runs| runs.into_iter().map(ends).collect())
            .collect()
    };
    assert_eq!(seen(&camera()), [vec![(1, 3), (4, 5)], vec![]]);
    // Turned round, the others.
    let back = Camera {
        rotation: Quat::from_rotation_y(std::f32::consts::PI),
        ..camera()
    };
    assert_eq!(seen(&back), [vec![(0, 1), (5, 6)], vec![(6, 7)]]);
}

/// T03-046: where a cut-out surface's first config draws nothing, its blended later config is laid on what is behind the
/// surface, be it the sky or a wall that comes later in the list (the soft edges of icicles).
#[test]
fn a_blended_later_config_lies_on_the_sky_and_on_a_wall_drawn_after_it() {
    use ss2_render_api::particles::ParticleBlend;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    test_sky(&mut r);
    let mesh = r.create_mesh(&square()).unwrap();
    let icicle = WorldBatch {
        // Every texel of the first config is cut out.
        tint: [1.0, 1.0, 1.0, 0.2],
        alpha_cutoff: Some(0.5),
        passes: vec![crate::PassLook {
            texture: None,
            alpha_cutoff: None,
            program: crate::PassLookProgram::Shade(crate::ShadeLook {
                colour: [0.0, 0.0, 0.0, 0.5],
                full_bright: true,
                blend: ParticleBlend::Alpha,
                base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
                shades: [None; 3],
                add: None,
                second_uv: [false; 4],
                third_uv: [false; 4],
                one_sided: false,
                layers: None,
                animation: None,
            }),
            replaces_base: false,
            one_sided: false,
            lightmapped: false,
        }],
        ..batch(mesh, RED, -3.0)
    };
    let mut wall = batch(mesh, GREEN, 0.0);
    wall.instances = vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -3.1))];
    let sum = |c: [u8; 4]| c[..3].iter().map(|v| u32::from(*v)).sum::<u32>();
    for rest in [Vec::new(), vec![wall]] {
        let mut middle = |list: Vec<WorldBatch>| {
            r.set_world(list).unwrap();
            let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
            sum(px(&img, 32, 32))
        };
        let bare = middle(rest.clone());
        let mut list = vec![icicle.clone()];
        list.extend(rest);
        let covered = middle(list);
        assert!(
            covered > 0 && covered * 10 < bare * 9,
            "darkened: {covered} from {bare}"
        );
    }
}

/// T03-046: a batch with a later config of another shader, drawn in two runs because the instance between them is past
/// its cull distance: each run is drawn with the first config's own material (the graphics library stopped the game).
#[test]
fn a_batch_with_later_configs_is_drawn_in_several_runs() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::SpecularMaterial;
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_mesh_cull(
        mesh,
        ss2_render_api::model_cull::MeshCull {
            cull: 20.0,
            fade_length: 0.0,
            object_cull: 100.0,
            bounds: ss2_render_api::Aabb::new(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
        },
    )
    .unwrap();
    let place = |x: f32, z: f32| Mat4::from_translation(Vec3::new(x, 0.0, z));
    let shiny = WorldBatch {
        instances: vec![place(-1.5, -5.0), place(0.0, -60.0), place(1.5, -5.0)],
        passes: vec![crate::PassLook {
            texture: None,
            alpha_cutoff: None,
            program: crate::PassLookProgram::Specular(SpecularMaterial {
                colour: [0.0, 0.0, 0.0, 1.0],
                specular_colour: [0.0; 3],
                power: 1.0,
                gloss: 0.0,
                full_bright: true,
                blend: ParticleBlend::Additive,
                base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
                detail: None,
                shade: None,
                animation: None,
            }),
            replaces_base: false,
            one_sided: false,
            lightmapped: false,
        }],
        ..batch(mesh, RED, 0.0)
    };
    r.set_world(vec![shiny]).unwrap();
    let img = r.render_world_to_image(&camera(), None, SKY).unwrap();
    for x in [18, 46] {
        let c = px(&img, x, 32);
        assert!(c[0] > 100 && c[1] < 20 && c[2] < 20, "at {x}: {c:?}");
    }
    let between = px(&img, 32, 32);
    assert!(between[0] < 100, "nothing between them: {between:?}");
}
