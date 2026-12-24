//! GPU test of the pipeline cache kept on disk (T05-008): on a Vulkan adapter with the feature, an offscreen renderer
//! writes its cache after the pipelines are built, a second one starts from the file and draws the same picture, and a
//! damaged file is ignored and written anew. Skips without an adapter, and says so on one without the feature (DX12,
//! Metal, GL: nothing is written there).

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_ui::Color;

use crate::gpu::{BackendChoice, GpuConfig, gpu_test_guard};
use crate::pipeline_cache::{CacheIdentity, decode};
use crate::{ImageRgba8, RenderError, Renderer, WorldBatch};

fn renderer_in(dir: &std::path::Path) -> Option<Renderer> {
    // Vulkan is the only backend with a pipeline cache in wgpu, so it is asked for.
    let config = GpuConfig {
        backend: BackendChoice::Vulkan,
        ..GpuConfig::from_env()
    }
    .with_pipeline_cache_dir(dir);
    match Renderer::new_offscreen_with_config((96, 96), config) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

/// Build every pipeline (which hands the cache to its writer) and draw one world frame.
fn run(r: &mut Renderer) -> ImageRgba8 {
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
        tint: [0.9, 0.5, 0.2, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    while r.prepare_pipelines() {}
    r.render_world_to_image(&Camera::default(), None, Color([0.2, 0.4, 0.6, 1.0]))
        .unwrap()
}

fn wait_for_file(path: &std::path::Path) -> Vec<u8> {
    for _ in 0..200 {
        if let Ok(bytes) = std::fs::read(path) {
            return bytes;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{} was not written", path.display());
}

#[test]
fn the_cache_is_written_read_back_and_a_damaged_file_is_replaced() {
    let _gpu = gpu_test_guard();
    let dir = std::env::temp_dir().join(format!("ss2-plc-gpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Some(mut cold) = renderer_in(&dir) else {
        return;
    };
    let Some(store) = cold.pipeline_store_for_tests() else {
        eprintln!("SKIPPED (this adapter has no pipeline cache: not Vulkan)");
        return;
    };
    assert!(!store.was_loaded(), "an empty folder holds no cache");
    let first = run(&mut cold);
    let path = store.path().to_path_buf();
    let written = wait_for_file(&path);
    eprintln!("pipeline cache file: {} bytes", written.len());
    let identity = CacheIdentity::of(cold.adapter_info_for_tests()).expect("vulkan");
    assert!(
        decode(&identity, &written).is_ok(),
        "what was written passes our own check"
    );
    drop(cold);

    // A second renderer starts from the file and draws the same picture.
    let mut warm = renderer_in(&dir).expect("the adapter is there");
    let store = warm.pipeline_store_for_tests().expect("the cache");
    assert!(store.was_loaded(), "the file was used");
    let second = run(&mut warm);
    assert_eq!(first.pixels, second.pixels, "the picture is the same");
    drop(warm);

    // A damaged file and a foreign one are ignored, and written anew.
    for damaged in [
        {
            let mut bytes = written.clone();
            let at = bytes.len() / 2;
            bytes[at] ^= 0xff;
            bytes
        },
        written[..written.len() / 3].to_vec(),
        b"this is not a cache".to_vec(),
        Vec::new(),
    ] {
        std::fs::write(&path, &damaged).unwrap();
        let mut r = renderer_in(&dir).expect("the adapter is there");
        let store = r.pipeline_store_for_tests().expect("the cache");
        assert!(!store.was_loaded(), "a damaged file is not used");
        let again = run(&mut r);
        assert_eq!(first.pixels, again.pixels, "the picture is the same");
        drop(r);
        let mut fresh = Vec::new();
        for _ in 0..200 {
            fresh = wait_for_file(&path);
            if decode(&identity, &fresh).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(decode(&identity, &fresh).is_ok(), "written anew");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_a_folder_there_is_no_cache_and_the_picture_is_drawn() {
    let _gpu = gpu_test_guard();
    let config = GpuConfig::default();
    let mut r = match Renderer::new_offscreen_with_config((64, 64), config) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    assert!(r.pipeline_store_for_tests().is_none());
    while r.prepare_pipelines() {}
    r.capture_frame(None, Color([0.0, 0.0, 0.0, 1.0])).unwrap();
}

/// Not a test: the measurement of T05-008. One process makes an offscreen Vulkan renderer with the cache folder named
/// by `SS2_PLC_MEASURE_DIR` (emptied first when `SS2_PLC_MEASURE_COLD=1`; `SS2_PLC_MEASURE_OFF=1` makes no cache at all, as before), builds every pipeline with
/// `prepare_pipelines` and prints the times. Run it several times from a release build:
/// `cargo test --release -p ss2-render --lib -- --ignored --exact pipeline_cache_gpu_tests::measure --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn measure() {
    let Ok(dir) = std::env::var("SS2_PLC_MEASURE_DIR") else {
        eprintln!("SKIPPED (SS2_PLC_MEASURE_DIR is not set)");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let cold = std::env::var("SS2_PLC_MEASURE_COLD").is_ok_and(|v| v == "1");
    if cold {
        let _ = std::fs::remove_dir_all(&dir);
    }
    let off = std::env::var("SS2_PLC_MEASURE_OFF").is_ok_and(|v| v == "1");
    let started = std::time::Instant::now();
    let made = if off {
        let config = GpuConfig {
            backend: BackendChoice::Vulkan,
            ..GpuConfig::from_env()
        };
        Renderer::new_offscreen_with_config((96, 96), config).ok()
    } else {
        renderer_in(&dir)
    };
    let Some(r) = made else {
        return;
    };
    let created = started.elapsed();
    let with_cache = r.pipeline_store_for_tests().is_some();
    let loaded = r.pipeline_store_for_tests().is_some_and(|s| s.was_loaded());
    let started = std::time::Instant::now();
    let mut steps = 0;
    while r.prepare_pipelines() {
        steps += 1;
    }
    let prepared = started.elapsed();
    r.finish_gpu_work();
    let drained = started.elapsed();
    eprintln!(
        "MEASURE {} cache={with_cache} loaded={loaded} renderer_ms={:.1} prepare_ms={:.1} prepare_and_gpu_ms={:.1} steps={steps}",
        if off {
            "off"
        } else if cold {
            "cold"
        } else {
            "warm"
        },
        created.as_secs_f64() * 1000.0,
        prepared.as_secs_f64() * 1000.0,
        drained.as_secs_f64() * 1000.0,
    );
    // Let the writer finish before the process ends.
    std::thread::sleep(std::time::Duration::from_millis(1500));
}
