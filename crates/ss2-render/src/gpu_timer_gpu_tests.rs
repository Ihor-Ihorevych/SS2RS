//! GPU test of the per-pass timestamp queries (T04-019b): on an adapter that has them, a timed frame comes back with a
//! time for the passes that ran and none for the ones that did not; timing off gives nothing. Skips without an
//! adapter, and says so on one without timestamp queries.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{RenderError, Renderer, WorldBatch};

#[test]
fn a_timed_frame_gives_the_gpu_time_of_its_passes() {
    let _gpu = gpu_test_guard();
    let mut r = match Renderer::new_offscreen((128, 128)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    assert!(r.gpu_pass_times().is_none(), "nothing before timing is on");
    if !r.set_gpu_timing(true) {
        eprintln!("SKIPPED (no timestamp queries on this adapter)");
        return;
    }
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
    r.set_world(vec![WorldBatch {
        mesh,
        texture: None,
        tint: [1.0, 1.0, 1.0, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    r.render_world_to_image(&Camera::default(), None, Color([0.2, 0.4, 0.6, 1.0]))
        .unwrap();
    let times = r.gpu_pass_times().expect("a timed frame was read back");
    let names: Vec<&str> = times.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["world", "ui"], "{times:?}");
    for p in times {
        let ms = p.ms.unwrap_or_else(|| panic!("{} has no time", p.name));
        assert!((0.0..1000.0).contains(&ms), "{} {ms}", p.name);
    }
    // T04-159: the frame from its first command to its last is read with the passes, and is not less than they are.
    let whole = r.gpu_frame_ms().expect("the frame as a whole was timed");
    let passes: f64 = times.iter().filter_map(|p| p.ms).sum();
    assert!(
        whole >= passes * 0.999 && whole < 1000.0,
        "{whole} {passes}"
    );
    // Switched off, the result is forgotten and the next frame is not timed.
    assert!(r.set_gpu_timing(false));
    assert!(r.gpu_pass_times().is_none());
    assert!(r.gpu_frame_ms().is_none());
}
