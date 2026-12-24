//! GPU test of the shader reload of the developer mode (T04-033b). Skips when there is no GPU
//! adapter.

use ss2_ui::{Color, Rect};

use crate::gpu::gpu_test_guard;
use crate::{RenderError, Renderer, UiFrame};

/// The colour of a white quad in the middle of a 64 x 64 picture.
fn pixel(r: &mut Renderer) -> [u8; 4] {
    let mut frame = UiFrame::new();
    frame.quad(
        Rect {
            x: 0.0,
            y: 0.0,
            w: 4000.0,
            h: 4000.0,
        },
        Color([1.0, 1.0, 1.0, 1.0]),
    );
    let out = r
        .render_frame_to_image(&frame, Color([0.0, 0.0, 0.0, 1.0]))
        .unwrap();
    let at = (32 * out.width as usize + 32) * 4;
    out.pixels[at..at + 4].try_into().unwrap()
}

#[test]
fn a_good_source_is_taken_and_a_bad_one_keeps_the_old() {
    let _gpu = gpu_test_guard();
    let mut r = match Renderer::new_offscreen((64, 64)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    let white = pixel(&mut r);
    assert_eq!(white, [255; 4]);
    let shader = include_str!("shader.wgsl");
    let generation = r.world_generation();

    let broken = r.reload_shader("shader.wgsl", "fn nonsense(".into());
    assert!(broken.unwrap_err().contains("error"));
    // Compiles, but has not the entry points the pipelines ask for.
    let other = r.reload_shader("shader.wgsl", "fn unused() {}".into());
    assert!(other.is_err(), "{other:?}");
    assert_eq!(r.world_generation(), generation);
    assert_eq!(pixel(&mut r), white);
    assert!(r.reload_shader("nothing.wgsl", String::new()).is_err());

    // Red in place of every colour the straight-alpha fragment returns.
    let start = shader.find("fn fs_main").unwrap();
    let body = start + shader[start..].find('{').unwrap() + 1;
    let red = format!(
        "{}\n    if true {{ return vec4<f32>(1.0, 0.0, 0.0, 1.0); }}{}",
        &shader[..body],
        &shader[body..]
    );
    r.reload_shader("shader.wgsl", red).unwrap();
    assert_eq!(pixel(&mut r), [255, 0, 0, 255]);
    assert!(r.world_generation() > generation);
    r.reload_shader("shader.wgsl", shader.into()).unwrap();
    assert_eq!(pixel(&mut r), white);
}
