//! GPU test of the error scopes (T04-001b): a validation error made on purpose inside `Renderer::checked` is caught
//! and counted instead of panicking, and the renderer works afterwards. Skips without an adapter.

use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{RenderError, Renderer};

#[test]
fn a_refused_resource_inside_checked_is_logged_and_counted_not_a_panic() {
    let _gpu = gpu_test_guard();
    let mut r = match Renderer::new_offscreen((32, 32)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    assert_eq!(r.gpu_problems(), 0, "a clean start-up");
    // Work that goes right adds nothing.
    let value = r.checked("doing nothing", |_| 7);
    assert_eq!(value, 7);
    assert_eq!(r.gpu_problems(), 0);
    // A texture with a sample count no device has is a validation error.
    r.checked("making a bad texture", |r| {
        let _ = r
            .device_for_tests()
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("bad"),
                size: wgpu::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 3,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
    });
    assert_eq!(r.gpu_problems(), 1);
    // The renderer still draws.
    let img = r
        .render_frame_to_image(&crate::UiFrame::new(), Color([0.0, 1.0, 0.0, 1.0]))
        .unwrap();
    assert_eq!(&img.pixels[..4], &[0, 255, 0, 255]);
}

/// A picture whose commands are refused while a game is under way is skipped, and the next one is drawn.
#[test]
fn a_refused_picture_does_not_end_a_game_under_way() {
    let _gpu = gpu_test_guard();
    let mut r = match Renderer::new_offscreen((32, 32)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    let device = r.device_for_tests().clone();
    // As `request_gpu` does for a window.
    crate::gpu_errors::go_on_after_errors(&device, &crate::gpu::LostSignal::new());
    for _ in 0..3 {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("not for copies"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("refused"),
        });
        encoder.copy_buffer_to_buffer(&buffer, 0, &buffer, 0, 16);
        r.queue_for_tests().submit(Some(encoder.finish()));
    }
    let img = r
        .render_frame_to_image(&crate::UiFrame::new(), Color([0.0, 1.0, 0.0, 1.0]))
        .unwrap();
    assert_eq!(&img.pixels[..4], &[0, 255, 0, 255]);
}

#[test]
fn the_gpu_report_names_the_adapters_the_device_and_what_is_missing() {
    let _gpu = gpu_test_guard();
    let lines = match crate::gpu::gpu_report() {
        Ok(lines) => lines,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("report failed: {e}"),
    };
    assert!(lines[0].starts_with("adapters found: "), "{lines:?}");
    assert!(lines.iter().any(|l| l == "the renderer's device:"));
    assert!(lines.iter().any(|l| l.starts_with("GPU: ")));
    assert!(lines.iter().any(|l| l.starts_with("features")));
    assert!(lines.iter().any(
        |l| l.starts_with("max_texture_dimension_2d") || l.contains("max_texture_dimension_2d")
    ));
}
