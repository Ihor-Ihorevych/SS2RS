//! GPU test of the flare pass (T04-089): a flare shows where its source is seen, is hidden behind opaque world, and a
//! background one is hidden by any geometry. Skips with a message without a GPU adapter.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::flares::{FADE_INTENSITY, Flare, FlarePart};
use ss2_render_api::scene_data::{Fog, MeshData, MeshVertex, TexelFormat, TextureData};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, TextureHandle, WorldBatch};

const SKY: Color = Color([0.0, 0.0, 0.0, 1.0]);

fn red(img: &ImageRgba8, x: u32, y: u32) -> u8 {
    img.pixels[((y * img.width + x) * 4) as usize]
}

fn flare(texture: TextureHandle, position: Vec3, background: bool) -> Flare<TextureHandle> {
    Flare {
        position,
        background,
        color: 0xFFFF_FFFF,
        near: 100.0,
        far: 200.0,
        radius: 0.1,
        glare: 0.0,
        parts: vec![FlarePart {
            texture,
            color: 0xFFFF_0000,
            offset: 1.0,
            size: 0.25,
            aspect: 1.0,
            amplification: 1.0,
            desaturation: 0.0,
            falloff: 1.0,
            rotation: 0.0,
            flags: FADE_INTENSITY,
        }],
    }
}

#[test]
fn a_flare_is_hidden_behind_the_world() {
    let _gpu = gpu_test_guard();
    let mut r = match Renderer::new_offscreen((64, 64)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
    };
    let mesh = r
        .create_mesh(&MeshData {
            vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
            indices: vec![0, 1, 2, 0, 2, 3],
            lightmap_uvs: None,
            tangents: None,
        })
        .unwrap();
    let white = r
        .create_texture(&TextureData {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![255; 4]],
            cube: false,
            repeat_u: false,
            repeat_v: false,
            border: false,
        })
        .unwrap();
    // A black wall at 4 m covering the middle.
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: [0.0, 0.0, 0.0, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -4.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    for (at, background, shown) in [
        (-3.0, false, true),
        (-6.0, false, false),
        (-3.0, true, false),
    ] {
        r.set_flares(&[flare(white, Vec3::new(0.0, 0.0, at), background)])
            .unwrap();
        let img = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        let got = red(&img, 32, 32);
        assert_eq!(got > 200, shown, "at {at}, background {background}: {got}");
    }
    // T04-192: with the far plane of a haze the world's depth is another one, and a flare half a metre behind the wall shone through.
    let black = [0.0; 3];
    let (near, far, strength) = (1.0, 8.0, 0.0);
    for (at, shown) in [(-3.5, true), (-4.5, false), (-9.0, false)] {
        r.set_fog(Some(Fog {
            colour: black,
            near,
            far,
            strength,
            clip: Some(8.0),
        }))
        .unwrap();
        r.set_flares(&[flare(white, Vec3::new(0.0, 0.0, at), false)])
            .unwrap();
        let img = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        let got = red(&img, 32, 32);
        assert_eq!(got > 200, shown, "at {at} in a haze: {got}");
    }
}
