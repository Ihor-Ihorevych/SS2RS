//! GPU test of FXAA (T04-029b): the stair-stepped edge of a turned square gains in-between pixels, flat colour is
//! left alone, it works together with the render scale, and turning it off gives the plain picture back. Skips when
//! there is no GPU adapter.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const SKY_PX: [u8; 4] = [51, 102, 153, 255];
const LIGHT_PX: [u8; 4] = [255, 255, 255, 255];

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

/// A turned white square on the sky: the picture, and how many pixels are neither the sky nor the white.
fn turned_square(r: &mut Renderer) -> (ImageRgba8, usize) {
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
    let turned = Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0)) * Mat4::from_rotation_z(0.3);
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: [1.0, 1.0, 1.0, 1.0],
        alpha_cutoff: None,
        instances: vec![turned],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    let between = (0..img.height)
        .flat_map(|y| (0..img.width).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = px(&img, x, y);
            !close(p, SKY_PX, 6) && !close(p, LIGHT_PX, 6)
        })
        .count();
    (img, between)
}

#[test]
fn fxaa_smooths_the_edge_of_a_square_and_leaves_flat_colour_alone() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let (plain, hard) = turned_square(&mut r);
    assert!(!r.fxaa());
    r.set_fxaa(true);
    assert!(r.fxaa());
    let (smooth, soft) = turned_square(&mut r);
    assert!(
        soft > hard,
        "{soft} pixels between the colours with FXAA, {hard} without"
    );
    assert!(
        close(px(&smooth, 32, 32), LIGHT_PX, 2),
        "the middle is white"
    );
    assert_eq!(px(&smooth, 0, 0), SKY_PX, "the corner is the sky");
    assert_eq!(px(&smooth, 63, 63), SKY_PX);
    // Together with the render scale the picture is still the square on the sky.
    r.set_render_scale(0.5);
    let (scaled, _) = turned_square(&mut r);
    assert!(
        close(px(&scaled, 32, 32), LIGHT_PX, 3),
        "{:?}",
        px(&scaled, 32, 32)
    );
    assert!(close(px(&scaled, 0, 0), SKY_PX, 3));
    // T04-151: the smoothing is done at the size the world was drawn at, a quarter of the pixels at half the size, and the
    // upscale carries the result.
    assert_eq!(r.fxaa_scene_size_for_tests(), Some((32, 32)));
    r.set_render_scale(1.0);
    let _ = turned_square(&mut r);
    assert_eq!(r.fxaa_scene_size_for_tests(), Some((64, 64)));
    r.set_render_scale(0.5);
    let _ = turned_square(&mut r);
    // Off again: exactly the plain picture.
    r.set_render_scale(1.0);
    r.set_fxaa(false);
    let (again, _) = turned_square(&mut r);
    assert_eq!(again.pixels, plain.pixels);
}
