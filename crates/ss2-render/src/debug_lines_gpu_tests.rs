//! GPU tests of the debug-line pass (roadmap T04-018b): a line is drawn where it is expected, a depth-tested
//! line is hidden behind nearer world geometry, and an always-on-top one is not. They need a GPU adapter (a
//! software one is fine) and skip with a message when there is none; each takes `gpu_test_guard`.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_render_api::{Camera, DebugColor, DebugLine};

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, WorldBatch};

const SKY: ss2_ui::Color = ss2_ui::Color([0.2, 0.4, 0.6, 1.0]);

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

/// Whether some pixel within `radius` of `(cx, cy)` is close to `color` (a line is one physical pixel wide, so
/// its exact row/column depends on rasterization rounding this test does not need to predict).
fn drawn_near(img: &ImageRgba8, cx: u32, cy: u32, radius: u32, color: [u8; 4]) -> bool {
    let (x0, x1) = (cx.saturating_sub(radius), cx + radius);
    let (y0, y1) = (cy.saturating_sub(radius), cy + radius);
    (y0..=y1.min(img.height - 1))
        .any(|y| (x0..=x1.min(img.width - 1)).any(|x| close(px(img, x, y), color, 2)))
}

/// A square facing the camera, 2 m wide, centred on the origin, at depth `z`.
fn square() -> MeshData {
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
    };
    MeshData {
        vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
        indices: vec![0, 1, 2, 0, 2, 3],
        lightmap_uvs: None,
        tangents: None,
    }
}

fn red_line(depth_test: bool) -> DebugLine {
    // Through the world origin: at the exact centre of the view for a camera looking down -Z from the origin.
    DebugLine {
        from: Vec3::new(-1.0, 0.0, -6.0),
        to: Vec3::new(1.0, 0.0, -6.0),
        color: DebugColor::RED,
        depth_test,
    }
}

#[test]
fn a_line_is_drawn_near_its_projected_pixels_and_nowhere_else() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    r.set_debug_lines(&[red_line(true)]);
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        drawn_near(&img, 32, 32, 2, [255, 40, 40, 255]),
        "no red near the centre"
    );
    assert_eq!(
        px(&img, 2, 2),
        [51, 102, 153, 255],
        "the clear colour away from the line"
    );
    // Clearing the lines again draws nothing.
    r.set_debug_lines(&[]);
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(!drawn_near(&img, 32, 32, 4, [255, 40, 40, 255]));
}

#[test]
fn a_depth_tested_line_is_hidden_behind_nearer_geometry_but_an_always_on_top_one_is_not() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    // A green wall at z = -3, well in front of the red line drawn at z = -6.
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: [0.0, 1.0, 0.0, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();

    r.set_debug_lines(&[red_line(true)]);
    let depth_tested = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(px(&depth_tested, 32, 32), [0, 255, 0, 255], 2),
        "the depth-tested line is hidden behind the wall: {:?}",
        px(&depth_tested, 32, 32)
    );

    r.set_debug_lines(&[red_line(false)]);
    let always_on_top = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        drawn_near(&always_on_top, 32, 32, 2, [255, 40, 40, 255]),
        "the always-on-top line is drawn over the wall"
    );
}
