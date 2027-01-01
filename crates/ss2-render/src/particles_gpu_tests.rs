//! GPU tests of the particle pass (T04-013): the blend modes at known pixels, the depth test against the opaque world,
//! the drawing order and textures. Every picture is made in code; they need a GPU adapter (a software one is fine) and
//! skip with a message when there is none; each takes `gpu_test_guard`.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::particles::{ParticleBlend, ParticleFrame};
use ss2_render_api::scene_data::Fog;
use ss2_render_api::scene_data::{MeshData, MeshVertex, TexelFormat, TextureData};
use ss2_ui::Color;

use crate::gpu::{BackendChoice, GpuConfig, gpu_test_guard};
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

fn close(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

/// A camera-facing square of half-size `h` at depth `z` (the camera sits at the origin looking down -Z).
fn quad(
    frame: &mut ParticleFrame<TextureHandle>,
    texture: Option<TextureHandle>,
    blend: ParticleBlend,
    z: f32,
    h: f32,
    color: [u8; 4],
) {
    frame.push_quad(
        texture.as_ref(),
        blend,
        [[-h, h, z], [-h, -h, z], [h, -h, z], [h, h, z]],
        [0.0, 0.0, 1.0, 1.0],
        color,
    );
}

/// T04-186: the particles of the sky's own scene are seen from its viewer and not from where the camera is, lie behind
/// everything opaque however near they are, and take no fog.
#[test]
fn particles_of_the_sky_are_seen_from_its_viewer_behind_the_world() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let viewer = Vec3::new(0.0, -4000.0, 0.0);
    let mut frame = ParticleFrame::default();
    quad(
        &mut frame,
        None,
        ParticleBlend::Additive,
        -2.0,
        4.0,
        [0, 255, 0, 255],
    );
    for v in &mut frame.vertices {
        v.position[1] += viewer.y;
    }
    // A square 4 m ahead covers the middle of the view; the cloud is 2 m from its own viewer.
    let mesh = r.create_mesh(&square_mesh()).unwrap();
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: [1.0, 0.0, 0.0, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(70.0, 0.0, -4.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    r.set_fog(Some(Fog {
        colour: [0.0; 3],
        strength: 1.0,
        near: 0.0,
        far: 1.0,
        clip: None,
    }))
    .unwrap();
    let camera = Camera {
        position: Vec3::new(70.0, 0.0, 0.0),
        ..Camera::default()
    };
    let before = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert!(close(px(&before, 4, 32), SKY_PX, 2));
    r.set_sky_particles(&frame, viewer).unwrap();
    let after = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert_eq!(px(&after, 32, 32), px(&before, 32, 32), "the wall hides it");
    assert!(px(&after, 4, 32)[1] > 250, "{:?}", px(&after, 4, 32));
    r.set_sky_particles(&ParticleFrame::default(), viewer)
        .unwrap();
    let none = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert!(close(px(&none, 4, 32), SKY_PX, 2));
}

/// T04-187: a placement of the sky is drawn from the sky's viewer at any distance and not where it stands; the world
/// hides it however near the viewer it is, and a nearer one hides a farther one and the particles behind it.
#[test]
fn models_of_the_sky_are_seen_from_its_viewer_behind_the_world() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let viewer = Vec3::new(0.0, -40.0, -4.0);
    let mesh = r.create_mesh(&square_mesh()).unwrap();
    let batch = |tint: [f32; 4], place: Mat4| WorldBatch {
        mesh,
        texture: None,
        tint,
        alpha_cutoff: None,
        instances: vec![place],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    };
    // Two metres from the viewer and wider than the view; five metres away and farther still to the left.
    let near = Mat4::from_translation(viewer + Vec3::new(1.5, 0.0, -2.0))
        * Mat4::from_scale(Vec3::new(1.5, 4.0, 1.0));
    let far = Mat4::from_translation(viewer - Vec3::Z * 5.0) * Mat4::from_scale(Vec3::splat(20.0));
    let wall = Mat4::from_translation(Vec3::new(0.0, 2.0, -4.0));
    // A camera straight above the sky's place: what stands there is in its view when it is part of the world.
    let camera = Camera {
        position: Vec3::ZERO,
        ..Camera::default()
    };
    let (green, blue, red) = (
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    );
    let brightest = |p: [u8; 4]| (0..3).max_by_key(|&i| p[i]).unwrap();
    r.set_sky_placements(viewer, &[near, far]);
    // The far one is listed last: only its depth keeps it behind the near one.
    let level = vec![batch(red, wall), batch(green, near), batch(blue, far)];
    r.set_world(level.clone()).unwrap();
    let img = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert_eq!(brightest(px(&img, 32, 14)), 0, "the wall");
    assert_eq!(brightest(px(&img, 50, 40)), 1, "the near one");
    assert_eq!(brightest(px(&img, 10, 40)), 2, "the far one");
    // Particles of the sky behind the near one are hidden by it and seen beside it.
    let mut frame = ParticleFrame::default();
    quad(
        &mut frame,
        None,
        ParticleBlend::Additive,
        -3.0,
        8.0,
        [255, 255, 255, 255],
    );
    for v in &mut frame.vertices {
        v.position[1] += viewer.y;
        v.position[2] += viewer.z;
    }
    r.set_sky_particles(&frame, viewer).unwrap();
    let with = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert_eq!(px(&with, 50, 40), px(&img, 50, 40));
    assert_eq!(px(&with, 32, 14), px(&img, 32, 14));
    assert!(px(&with, 10, 40)[0] > 250);
    r.set_sky_particles(&ParticleFrame::default(), viewer)
        .unwrap();
    // Seen at their own place they are nowhere; as part of the world they are there.
    let there = Camera {
        position: viewer,
        ..camera
    };
    r.set_sky_placements(viewer, &[]);
    r.set_world(level).unwrap();
    let world = r.render_world_to_image(&camera, None, SKY).unwrap();
    assert!(close(px(&world, 10, 40), SKY_PX, 2));
    let world = r.render_world_to_image(&there, None, SKY).unwrap();
    assert_eq!(brightest(px(&world, 50, 40)), 1);
}

/// T04-188: OpenGL lost the depth of the sky's models that are far from its viewer, and with it the models (the skyline of
/// `7_1`). Both of these are kilometres away; the nearer one hides the other.
#[test]
fn far_models_of_the_sky_show_with_opengl_too() {
    let _gpu = gpu_test_guard();
    for backend in [BackendChoice::Auto, BackendChoice::Gl] {
        let config = GpuConfig {
            backend,
            ..GpuConfig::from_env()
        };
        let mut r = match Renderer::new_offscreen_with((64, 64), &config) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED {backend:?} (no GPU adapter): {reason}");
                continue;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let viewer = Vec3::new(0.0, -40.0, 0.0);
        let mesh = r.create_mesh(&square_mesh()).unwrap();
        let batch = |tint: [f32; 4], place: Mat4| WorldBatch {
            mesh,
            texture: None,
            tint,
            alpha_cutoff: None,
            instances: vec![place],
            lightmap: None,
            shade: None,
            passes: Vec::new(),
        };
        let near = Mat4::from_translation(viewer + Vec3::new(3000.0, 0.0, -3000.0))
            * Mat4::from_scale(Vec3::splat(3000.0));
        let far = Mat4::from_translation(viewer - Vec3::Z * 4000.0)
            * Mat4::from_scale(Vec3::splat(9000.0));
        r.set_sky_placements(viewer, &[near, far]);
        r.set_world(vec![
            batch([0.0, 1.0, 0.0, 1.0], near),
            batch([0.0, 0.0, 1.0, 1.0], far),
        ])
        .unwrap();
        let img = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        let brightest = |p: [u8; 4]| (0..3).max_by_key(|&i| p[i]).unwrap();
        let (right, left) = (px(&img, 50, 32), px(&img, 10, 32));
        assert_eq!(brightest(right), 1, "{backend:?}, the nearer: {right:?}");
        assert!(
            brightest(left) == 2 && !close(left, SKY_PX, 2),
            "{backend:?}, the farther: {left:?}"
        );
    }
}

fn square_mesh() -> MeshData {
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

#[test]
fn alpha_and_additive_blends_at_a_known_pixel() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // The source colour is the vertex colour doubled and clamped (the original's overbright).
    let cases: [(ParticleBlend, [u8; 4], [u8; 4]); 6] = [
        // src x a + dst x (1 - a), a = 128 / 255.
        (ParticleBlend::Alpha, [255, 0, 0, 128], [153, 51, 76, 255]),
        // src + dst: 2 x 50 added.
        (
            ParticleBlend::Additive,
            [0, 50, 0, 255],
            [51, 202, 153, 255],
        ),
        // Doubled past 1, clamped.
        (
            ParticleBlend::Additive,
            [0, 200, 0, 255],
            [51, 255, 153, 255],
        ),
        // src x a + dst: 2 x 100 x 128 / 255 added.
        (
            ParticleBlend::AdditiveAlpha,
            [100, 0, 0, 128],
            [151, 102, 153, 255],
        ),
        // dst x (1 - src), src = (1, 0, 0.5).
        (ParticleBlend::Darken, [128, 0, 64, 255], [0, 102, 76, 255]),
        // src x dst x 2, src = (1, 0.5, 0).
        (
            ParticleBlend::Modulate2x,
            [128, 64, 0, 255],
            [102, 102, 0, 255],
        ),
    ];
    for (blend, color, want) in cases {
        let mut frame = ParticleFrame::default();
        quad(&mut frame, None, blend, -3.0, 1.0, color);
        r.set_particles(&frame).unwrap();
        let img = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        let got = px(&img, 32, 32);
        // The target's alpha is left as it was (opaque).
        assert!(close(got, want, 3), "{blend:?}: {got:?}, want {want:?}");
        assert_eq!(px(&img, 0, 0), SKY_PX, "{blend:?}: outside the quad");
    }
}

#[test]
fn fog_fades_each_blend_the_way_it_can_take_it() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // Full fog from 2 m on, so a particle 3 m away is wholly in it; black, to tell it from the sky behind.
    r.set_fog(Some(Fog {
        colour: [0.0; 3],
        near: 1.0,
        far: 2.0,
        strength: 1.0,
        clip: None,
    }))
    .unwrap();
    for (blend, color) in [
        (ParticleBlend::Alpha, [255, 0, 0, 255]),
        (ParticleBlend::Additive, [0, 200, 0, 255]),
        (ParticleBlend::Darken, [128, 0, 64, 255]),
        (ParticleBlend::Modulate2x, [128, 64, 0, 255]),
    ] {
        let mut frame = ParticleFrame::default();
        quad(&mut frame, None, blend, -3.0, 1.0, color);
        r.set_particles(&frame).unwrap();
        let img = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        // Modulate2x's neutral 0.5 is not exact in eight bits.
        let got = px(&img, 32, 32);
        assert!(close(got, SKY_PX, 3), "{blend:?}: {got:?}");
    }
}

#[test]
fn particles_are_hidden_behind_opaque_world_and_drawn_in_front_of_it() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square_mesh()).unwrap();
    // A red wall at 4 m covering the middle.
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: [1.0, 0.0, 0.0, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -4.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    let mut frame = ParticleFrame::default();
    // Behind the wall, larger than it: shows only around it.
    quad(
        &mut frame,
        None,
        ParticleBlend::Additive,
        -8.0,
        4.0,
        [0, 0, 50, 255],
    );
    r.set_particles(&frame).unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 0, 0, 255], 2),
        "{:?}",
        px(&img, 32, 32)
    );
    assert!(
        close(px(&img, 12, 32), [51, 102, 253, 255], 3),
        "{:?}",
        px(&img, 12, 32)
    );
    assert_eq!(px(&img, 1, 32), SKY_PX, "beyond the particle");
    // In front of the wall it adds over it.
    let mut frame = ParticleFrame::default();
    quad(
        &mut frame,
        None,
        ParticleBlend::Additive,
        -2.0,
        0.5,
        [0, 50, 0, 255],
    );
    r.set_particles(&frame).unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 100, 0, 255], 2),
        "{:?}",
        px(&img, 32, 32)
    );
    // A particle never writes depth: a second one behind the first, drawn after it, still shows through.
    let mut frame = ParticleFrame::default();
    quad(
        &mut frame,
        None,
        ParticleBlend::Additive,
        -2.0,
        0.5,
        [0, 50, 0, 255],
    );
    quad(
        &mut frame,
        None,
        ParticleBlend::Additive,
        -3.0,
        0.5,
        [0, 0, 50, 255],
    );
    r.set_particles(&frame).unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(px(&img, 32, 32), [255, 100, 100, 255], 2),
        "{:?}",
        px(&img, 32, 32)
    );
}

#[test]
fn alpha_particles_keep_the_frames_order() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let blue = [0, 0, 255, 192];
    let red = [255, 0, 0, 192];
    let draw = |r: &mut Renderer, first: [u8; 4], second: [u8; 4]| {
        let mut frame = ParticleFrame::default();
        quad(&mut frame, None, ParticleBlend::Alpha, -6.0, 2.0, first);
        quad(&mut frame, None, ParticleBlend::Alpha, -3.0, 1.0, second);
        r.set_particles(&frame).unwrap();
        r.render_world_to_image(&Camera::default(), None, SKY)
            .unwrap()
    };
    // Back to front (the order the producer sorts to): the near red one covers most of the far blue one.
    let img = draw(&mut r, blue, red);
    let p = px(&img, 32, 32);
    assert!(p[0] > 180 && p[2] < 90, "{p:?}");
    // The other way round the far one, drawn last, wins although it is behind: the pass does not reorder.
    let img = draw(&mut r, red, blue);
    let p = px(&img, 32, 32);
    assert!(p[2] > 180 && p[0] < 90, "{p:?}");
}

#[test]
fn particles_sample_their_texture_and_atlas_frame() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // A 2x1 atlas: a white frame and a black one.
    let texture = r
        .create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![255, 255, 255, 255, 0, 0, 0, 255]],
            repeat_u: false,
            repeat_v: false,
            border: false,
            cube: false,
        })
        .unwrap();
    let mut frame = ParticleFrame::default();
    // The right frame only (u from 0.75 to 1: the black texel's centre region).
    frame.push_quad(
        Some(&texture),
        ParticleBlend::Additive,
        [
            [-1.0, 1.0, -3.0],
            [-1.0, -1.0, -3.0],
            [1.0, -1.0, -3.0],
            [1.0, 1.0, -3.0],
        ],
        [0.75, 0.0, 1.0, 1.0],
        [255, 255, 255, 255],
    );
    r.set_particles(&frame).unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(px(&img, 32, 32), SKY_PX, 3),
        "black adds nothing: {:?}",
        px(&img, 32, 32)
    );
    frame.clear();
    frame.push_quad(
        Some(&texture),
        ParticleBlend::Additive,
        [
            [-1.0, 1.0, -3.0],
            [-1.0, -1.0, -3.0],
            [1.0, -1.0, -3.0],
            [1.0, 1.0, -3.0],
        ],
        [0.0, 0.0, 0.25, 1.0],
        [50, 0, 0, 255],
    );
    r.set_particles(&frame).unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(px(&img, 32, 32), [151, 102, 153, 255], 3),
        "{:?}",
        px(&img, 32, 32)
    );
    // After the world is cleared the handle is stale and the frame is refused; the previous one stays.
    r.clear_world();
    assert!(r.set_particles(&frame).is_err());
    assert!(r.set_particles(&ParticleFrame::default()).is_ok());
}

/// The GPU cost of a frame of 5,000 particles at 1280x720 (half of them alpha, half additive, each about 30 pixels
/// across, overlapping): the time of a captured frame with them minus one without (run with `cargo test --release -p
/// ss2-render particle_frame_cost -- --ignored --nocapture`, and with `SS2_FORCE_SOFTWARE_ADAPTER=1`).
#[test]
#[ignore = "a timing, not a check"]
fn particle_frame_cost() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((1280, 720)) else {
        return;
    };
    let mut frame = ParticleFrame::default();
    for i in 0..5000u32 {
        let x = (i % 100) as f32 * 0.16 - 8.0;
        let y = (i / 100) as f32 * 0.18 - 4.5;
        let blend = if i % 2 == 0 {
            ParticleBlend::Alpha
        } else {
            ParticleBlend::Additive
        };
        frame.push_quad(
            None,
            blend,
            [
                [x - 0.2, y + 0.2, -10.0],
                [x - 0.2, y - 0.2, -10.0],
                [x + 0.2, y - 0.2, -10.0],
                [x + 0.2, y + 0.2, -10.0],
            ],
            [0.0, 0.0, 1.0, 1.0],
            [200, 120, 40, 100],
        );
    }
    let time = |r: &mut Renderer| {
        let _ = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        let t = std::time::Instant::now();
        for _ in 0..20 {
            let _ = r
                .render_world_to_image(&Camera::default(), None, SKY)
                .unwrap();
        }
        t.elapsed().as_secs_f64() * 1e3 / 20.0
    };
    r.set_particles(&ParticleFrame::default()).unwrap();
    let empty = time(&mut r);
    // The worst case (the blend mode changes every quad) and the usual one (a few emitters, a batch each).
    let mut grouped = ParticleFrame::default();
    for blend in [ParticleBlend::Alpha, ParticleBlend::Additive] {
        for (q, b) in frame.vertices.chunks(6).zip(frame.batches.iter()) {
            if b.blend == blend {
                let c = |i: usize| q[i].position;
                grouped.push_quad(
                    None,
                    blend,
                    [c(0), c(1), c(2), c(5)],
                    [0.0, 0.0, 1.0, 1.0],
                    q[0].color,
                );
            }
        }
    }
    for f in [&frame, &grouped] {
        r.set_particles(f).unwrap();
        let full = time(&mut r);
        eprintln!(
            "5,000 particles ({} batches): {full:.2} ms a captured frame, {empty:.2} ms without: {:.2} ms for the particles",
            f.batches.len(),
            full - empty
        );
    }
}
