//! GPU tests of the objects a driver may refuse (T04-153): one pipeline or texture made invalid on purpose
//! ([`crate::guarded::refuse`]) beside healthy ones must leave the rest of the picture as it is. Every picture is made in code.
//! They skip without an adapter and take `gpu_test_guard`.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, MeshHandle, RenderError, Renderer, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const SIZE: (u32, u32) = (96, 64);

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

/// A batch of the square, `x` metres to the right, 3 m ahead.
fn square_at(mesh: MeshHandle, tint: [f32; 4], x: f32) -> WorldBatch {
    WorldBatch {
        mesh,
        texture: None,
        tint,
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(x, 0.0, -3.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }
}

/// A renderer with the game's error handler (a refused picture is skipped, not a panic), or `None` without an adapter.
fn renderer() -> Option<Renderer> {
    match Renderer::new_offscreen(SIZE) {
        Ok(r) => {
            crate::gpu_errors::go_on_after_errors(
                r.device_for_tests(),
                &crate::gpu::LostSignal::new(),
            );
            Some(r)
        }
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

/// The picture of `scene` (given the renderer and a mesh of a square) with the objects labelled `refused` refused
/// by the driver from the renderer's start on.
fn picture(refused: Option<&str>, scene: Scene<'_>) -> Option<ImageRgba8> {
    let _refusal = refused.map(crate::guarded::refuse);
    let mut r = renderer()?;
    let mesh = r.create_mesh(&square()).unwrap();
    let batches = scene(&mut r, mesh);
    r.set_world(batches).unwrap();
    Some(
        r.render_world_to_image(&Camera::default(), None, SKY)
            .unwrap(),
    )
}

fn px(img: &ImageRgba8, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    img.pixels[i..i + 4].try_into().unwrap()
}

/// The centre of the left square.
const LEFT: (u32, u32) = (SIZE.0 / 4, SIZE.1 / 2);

type Scene<'a> = &'a dyn Fn(&mut Renderer, MeshHandle) -> Vec<WorldBatch>;

/// `with` is a picture with something in it that a driver may refuse (`label`), `without` the same picture without it.
/// Refused, `with` must come out as `without`, with the healthy red square on the left still there; and with nothing
/// refused the two must differ, or the test means nothing.
fn leaves_the_rest_scenes(label: &str, with: Scene<'_>, without: Scene<'_>) {
    let _gpu = gpu_test_guard();
    let Some(shown) = picture(None, with) else {
        return;
    };
    let reference = picture(None, without).unwrap();
    assert_ne!(
        shown.pixels, reference.pixels,
        "{label}: the object must show for this test to mean anything"
    );
    let refused = picture(Some(label), with).unwrap();
    assert_eq!(
        px(&refused, LEFT.0, LEFT.1),
        [255, 0, 0, 255],
        "{label}: the healthy square is still there"
    );
    assert!(
        refused.pixels == reference.pixels,
        "{label}: refused, the picture is the one without what used it"
    );
}

/// A healthy red square on the left and a batch on the right.
fn leaves_the_rest(
    label: &str,
    right: impl Fn(&mut Renderer, MeshHandle) -> WorldBatch,
    without: impl Fn(&mut Renderer, MeshHandle) -> WorldBatch,
) {
    leaves_the_rest_scenes(
        label,
        &|r, mesh| vec![square_at(mesh, RED, -1.5), right(r, mesh)],
        &|r, mesh| vec![square_at(mesh, RED, -1.5), without(r, mesh)],
    );
}

/// A full-bright additive look of a half green.
fn additive_green() -> crate::ShadeLook {
    crate::ShadeLook {
        colour: [0.0, 0.5, 0.0, 1.0],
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
    }
}

#[test]
fn a_blended_surface_whose_pipeline_is_refused_is_left_out_and_the_rest_is_drawn() {
    leaves_the_rest(
        "world blended",
        |_, mesh| WorldBatch {
            shade: Some(additive_green()),
            ..square_at(mesh, [1.0; 4], 1.5)
        },
        |_, mesh| square_at(mesh, [1.0; 4], 99.0),
    );
}

#[test]
fn a_specular_pass_whose_pipeline_is_refused_leaves_its_draw_as_it_is() {
    let shiny = |_: &mut Renderer, mesh| WorldBatch {
        passes: vec![crate::PassLook {
            texture: None,
            alpha_cutoff: None,
            program: crate::PassLookProgram::Shade(additive_green()),
            replaces_base: false,
            one_sided: false,
            lightmapped: false,
        }],
        ..square_at(mesh, BLUE, 1.5)
    };
    leaves_the_rest("material pass", shiny, |_, mesh| square_at(mesh, BLUE, 1.5));
}

#[test]
fn a_particle_blend_whose_pipeline_is_refused_is_left_out() {
    use ss2_render_api::particles::ParticleFrame;
    leaves_the_rest_scenes(
        "particles",
        &|r, mesh| {
            let mut frame = ParticleFrame::default();
            let h = 0.5;
            frame.push_quad(
                None,
                ParticleBlend::Additive,
                [
                    [1.0 - h, h, -3.0],
                    [1.0 - h, -h, -3.0],
                    [1.0 + h, -h, -3.0],
                    [1.0 + h, h, -3.0],
                ],
                [0.0, 0.0, 1.0, 1.0],
                [0, 200, 0, 255],
            );
            r.set_particles(&frame).unwrap();
            vec![square_at(mesh, RED, -1.5)]
        },
        &|_, mesh| vec![square_at(mesh, RED, -1.5)],
    );
}

#[test]
fn debug_lines_whose_pipeline_is_refused_are_left_out() {
    use ss2_render_api::{DebugColor, DebugLine};
    leaves_the_rest_scenes(
        "debug lines (always on top)",
        &|r, mesh| {
            r.set_debug_lines(&[DebugLine {
                from: Vec3::new(0.2, -1.0, -3.0),
                to: Vec3::new(1.5, 1.0, -3.0),
                color: DebugColor::RED,
                depth_test: false,
            }]);
            vec![square_at(mesh, RED, -1.5)]
        },
        &|_, mesh| vec![square_at(mesh, RED, -1.5)],
    );
}

/// A texture the driver refuses is a mid-grey one; what uses another texture, and the rest of the picture, are as they were.
#[test]
fn a_texture_that_cannot_be_made_is_drawn_grey_and_the_rest_is_as_it_was() {
    use ss2_render_api::scene_data::{TexelFormat, TextureData};
    let _gpu = gpu_test_guard();
    let with_texture = |refused: bool| {
        let _refusal = refused.then(|| crate::guarded::refuse("world texture"));
        let mut r = renderer()?;
        let mesh = r.create_mesh(&square()).unwrap();
        let texel = |r: &mut Renderer, c: [u8; 4]| {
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
        // The one that is made before the refusal began would be fine; both are made inside it here, so the red
        // square on the left uses a texture that is refused too, and the test looks at the right one only.
        let blue = texel(&mut r, [0, 0, 255, 255]);
        let batch = WorldBatch {
            texture: Some(blue),
            ..square_at(mesh, [1.0; 4], 1.5)
        };
        r.set_world(vec![square_at(mesh, RED, -1.5), batch])
            .unwrap();
        Some(
            r.render_world_to_image(&Camera::default(), None, SKY)
                .unwrap(),
        )
    };
    let Some(healthy) = with_texture(false) else {
        return;
    };
    let refused = with_texture(true).unwrap();
    let at = (SIZE.0 * 3 / 4, SIZE.1 / 2);
    let [r, g, b, a] = px(&refused, at.0, at.1);
    assert_eq!(
        px(&healthy, at.0, at.1)[..3],
        [0, 0, 255],
        "the texture shows when it is made"
    );
    assert!(
        r == g && g == b && (50..=200).contains(&r) && a == 255,
        "a mid-grey stand-in, not {:?}",
        [r, g, b, a]
    );
    assert_eq!(
        px(&refused, LEFT.0, LEFT.1),
        [255, 0, 0, 255],
        "the healthy square is there"
    );
}

/// FXAA that cannot be made (its pipeline or the texture it draws into): the picture goes on without it.
#[test]
fn fxaa_that_cannot_be_made_leaves_the_plain_picture() {
    for label in ["fxaa", "fxaa scene"] {
        let _gpu = gpu_test_guard();
        let plain =
            |_r: &mut Renderer, mesh| vec![square_at(mesh, RED, -1.5), square_at(mesh, BLUE, 1.5)];
        let Some(without) = picture(None, &plain) else {
            return;
        };
        let refused = picture(Some(label), &|r, mesh| {
            r.set_fxaa(true);
            plain(r, mesh)
        })
        .unwrap();
        assert!(
            refused.pixels == without.pixels,
            "{label}: not the plain picture"
        );
    }
}

/// Bloom that cannot be made (a pipeline, the scene it works on, a step): the plain picture.
#[test]
fn a_bloom_that_cannot_be_made_leaves_the_plain_picture() {
    for label in ["bloom copy", "bloom add", "bloom scene", "bloom step"] {
        let _gpu = gpu_test_guard();
        let bloom = ss2_render_api::scene_data::Bloom {
            colour: [1.0, 1.0, 1.0, 1.0],
            fade: 1.0,
            strength: 1.0,
            blur: 1.0,
            balance: 1.0,
            high_pass: 1.0,
            ramp: 2.0,
        };
        let scene = |_: &mut Renderer, mesh| {
            vec![square_at(mesh, [1.0; 4], -1.5), square_at(mesh, BLUE, 1.5)]
        };
        let Some(without) = picture(None, &scene) else {
            return;
        };
        let healthy = picture(None, &|r, mesh| {
            r.set_blooms(&[bloom]).unwrap();
            scene(r, mesh)
        })
        .unwrap();
        assert_ne!(healthy.pixels, without.pixels, "{label}: the bloom shows");
        let refused = picture(Some(label), &|r, mesh| {
            r.set_blooms(&[bloom]).unwrap();
            scene(r, mesh)
        })
        .unwrap();
        assert!(
            refused.pixels == without.pixels,
            "{label}: not the plain picture"
        );
    }
}

/// A gamma ramp that cannot be made: the picture is the one the identity ramp gives.
#[test]
fn a_gamma_ramp_that_cannot_be_made_leaves_the_plain_picture() {
    for label in ["gamma ramp", "gamma scene"] {
        let _gpu = gpu_test_guard();
        let scene =
            |_r: &mut Renderer, mesh| vec![square_at(mesh, RED, -1.5), square_at(mesh, BLUE, 1.5)];
        let ramp = crate::gamma::GammaRamp {
            gamma: 2.0,
            ..Default::default()
        };
        let Some(without) = picture(None, &scene) else {
            return;
        };
        let healthy = picture(None, &|r, mesh| {
            r.set_gamma_ramp(ramp);
            scene(r, mesh)
        })
        .unwrap();
        assert_ne!(healthy.pixels, without.pixels, "{label}: the ramp shows");
        let refused = picture(Some(label), &|r, mesh| {
            r.set_gamma_ramp(ramp);
            scene(r, mesh)
        })
        .unwrap();
        assert!(
            refused.pixels == without.pixels,
            "{label}: not the plain picture"
        );
    }
}

/// What the guarded creations caught is counted by [`Renderer::checked`] (an error scope around them does not see it).
#[test]
fn a_refused_object_inside_checked_is_counted() {
    use ss2_render_api::scene_data::{TexelFormat, TextureData};
    let _gpu = gpu_test_guard();
    let _refusal = crate::guarded::refuse("world texture");
    let Some(mut r) = renderer() else {
        return;
    };
    assert_eq!(r.gpu_problems(), 0);
    let made = r.checked("loading a texture", |r| {
        r.create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![1, 2, 3, 255]],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
    });
    assert!(made.is_ok(), "the handle is good: it names the stand-in");
    assert_eq!(r.gpu_problems(), 1);
}
