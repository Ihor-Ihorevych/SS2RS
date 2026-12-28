//! GPU test of the pipeline cache kept on disk (T05-008): on a Vulkan adapter with the feature, an offscreen renderer
//! writes its cache after the pipelines are built, a second one starts from the file and draws the same picture, and a
//! damaged file is ignored and written anew. Skips without an adapter, and says so on one without the feature (DX12,
//! Metal, GL: nothing is written there).

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::scene_data::{MeshData, MeshVertex};
use ss2_ui::Color;

use crate::gpu::{BackendChoice, GpuConfig, gpu_test_guard};
use crate::pipeline_cache::decode;
use crate::{ImageRgba8, RenderError, Renderer, WorldBatch};

fn renderer_in(dir: &std::path::Path) -> Option<Renderer> {
    // Vulkan is the only backend with a pipeline cache in wgpu, so it is asked for.
    let config = GpuConfig {
        backend: BackendChoice::Vulkan,
        ..GpuConfig::from_env()
    }
    .with_pipeline_cache_dir(dir);
    match Renderer::new_offscreen_with((96, 96), &config) {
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

fn loaded(r: &Renderer) -> bool {
    r.pipeline_store().expect("the cache").was_loaded()
}

/// A Vulkan renderer that starts from a file in `dir`, as a second game does, and the path of that file. `None` without such an
/// adapter.
fn second_game(dir: &std::path::Path) -> Option<(Renderer, std::path::PathBuf)> {
    let mut first = renderer_in(dir)?;
    let Some(path) = first.pipeline_store().map(|s| s.path().to_path_buf()) else {
        eprintln!("SKIPPED (this adapter has no pipeline cache: not Vulkan)");
        return None;
    };
    run(&mut first);
    end(first);
    let second = renderer_in(dir).expect("the adapter is there");
    assert!(loaded(&second));
    Some((second, path))
}

/// The end of a game: `r` is gone, and so is what it still wrote.
fn end(r: Renderer) {
    let gone = r.pipeline_store().expect("the cache").watch();
    drop(r);
    for _ in 0..200 {
        if gone() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("the cache is still written after ten seconds");
}

/// One step of a loading screen, some time after the start: the file at `path` is on trial from then on.
fn behind_the_loading_screen(r: &Renderer, path: &std::path::Path) {
    for _ in 0..200 {
        if path.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(path.exists(), "the start is over");
    // The writer of the start may hold the file for a moment longer.
    while path.exists() {
        assert!(r.prepare_pipelines(), "all of them are made already");
    }
}

#[test]
fn the_cache_is_written_read_back_and_a_damaged_file_is_replaced() {
    let _gpu = gpu_test_guard();
    let dir = std::env::temp_dir().join(format!("ss2-plc-gpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Some(mut cold) = renderer_in(&dir) else {
        return;
    };
    let Some(store) = cold.pipeline_store() else {
        eprintln!("SKIPPED (this adapter has no pipeline cache: not Vulkan)");
        return;
    };
    let (path, identity) = (store.path().to_path_buf(), store.identity().clone());
    assert!(!loaded(&cold), "an empty folder holds no cache");
    let first = run(&mut cold);
    end(cold);
    let written = std::fs::read(&path).expect("written");
    eprintln!("pipeline cache file: {} bytes", written.len());
    assert!(
        decode(&identity, &written).is_ok(),
        "what was written passes our own check"
    );

    // A second renderer starts from the file and draws the same picture.
    let mut warm = renderer_in(&dir).expect("the adapter is there");
    assert!(loaded(&warm), "the file was used");
    let second = run(&mut warm);
    assert_eq!(first.pixels, second.pixels, "the picture is the same");
    end(warm);
    assert!(path.exists());

    // A game that ends in the menu keeps it.
    let menu = renderer_in(&dir).expect("the adapter is there");
    assert!(loaded(&menu));
    end(menu);
    assert!(path.exists(), "in the menu the file has its name");

    // So does one that is closed behind the loading screen.
    let closed = renderer_in(&dir).expect("the adapter is there");
    behind_the_loading_screen(&closed, &path);
    end(closed);
    assert!(path.exists(), "closing it is no crash");

    // One that the driver ends there does not: the next start does without the file, and the one after that has a new one.
    // The third time it is given up.
    for _ in 0..3 {
        let crashed = renderer_in(&dir).expect("the adapter is there");
        assert!(loaded(&crashed));
        behind_the_loading_screen(&crashed, &path);
        crashed.pipeline_store().expect("the cache").crash();
        end(crashed);
        assert!(!path.exists(), "it was on trial");
        let mut careful = renderer_in(&dir).expect("the adapter is there");
        let Some(store) = careful.pipeline_store() else {
            break;
        };
        assert!(
            !store.was_loaded(),
            "what may have crashed the game is not tried again"
        );
        run(&mut careful);
        end(careful);
        assert!(path.exists());
    }
    let mut without = renderer_in(&dir).expect("the adapter is there");
    assert!(without.pipeline_store().is_none(), "three times are enough");
    assert_eq!(first.pixels, run(&mut without).pixels);
    drop(without);
    std::fs::remove_file(path.with_extension("failed")).unwrap();

    // A damaged file and a foreign one are ignored, and written anew.
    let mut flipped = written.clone();
    flipped[written.len() / 2] ^= 0xff;
    for damaged in [
        flipped,
        written[..written.len() / 3].to_vec(),
        b"this is not a cache".to_vec(),
        Vec::new(),
    ] {
        std::fs::write(&path, &damaged).unwrap();
        let mut r = renderer_in(&dir).expect("the adapter is there");
        assert!(!loaded(&r), "a damaged file is not used");
        let again = run(&mut r);
        assert_eq!(first.pixels, again.pixels, "the picture is the same");
        end(r);
        let fresh = std::fs::read(&path).expect("written");
        assert!(decode(&identity, &fresh).is_ok(), "written anew");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// T03-136: a phone closes an app that is put aside without a word. The driver has nothing to do with that, also when it was in the
/// middle of the first loading screen.
#[test]
fn a_game_that_is_put_aside_behind_its_loading_screen_is_not_on_trial() {
    let _gpu = gpu_test_guard();
    let dir = std::env::temp_dir().join(format!("ss2-plc-aside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Some((mut game, path)) = second_game(&dir) else {
        return;
    };
    behind_the_loading_screen(&game, &path);
    let on_trial = path.with_extension("trying");
    assert!(on_trial.exists());
    game.release_surface();
    assert!(path.exists() && !on_trial.exists(), "the file has its name");
    // Back again, the next step puts it on trial.
    assert!(game.prepare_pipelines());
    assert!(!path.exists() && on_trial.exists());
    while game.prepare_pipelines() {}
    end(game);
    assert!(path.exists() && !on_trial.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// T03-137: Android waits until the app has given its window back, and says after some seconds that it does not answer. The
/// driver and a phone's storage may take their time over the file meanwhile.
#[test]
fn a_game_that_is_put_aside_does_not_wait_for_the_file_to_be_written() {
    let _gpu = gpu_test_guard();
    let dir = std::env::temp_dir().join(format!("ss2-plc-wait-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Some((mut game, path)) = second_game(&dir) else {
        return;
    };
    behind_the_loading_screen(&game, &path);
    let slow = std::time::Duration::from_secs(2);
    let writer = game.pipeline_store().unwrap().write_slowly(slow);
    let began = std::time::Instant::now();
    game.release_surface();
    assert!(
        began.elapsed() < slow / 2,
        "it waited {:?}",
        began.elapsed()
    );
    // The writer does what was left to it.
    writer.join().unwrap();
    let on_trial = path.with_extension("trying");
    assert!(path.exists() && !on_trial.exists(), "the file has its name");
    end(game);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// T03-136: what ended the game twice behind a loading screen was not the driver when it gets through one with the same kind of
/// file; without that, three unlucky evenings in months would cost the cache.
#[test]
fn failures_are_forgotten_once_a_kept_file_has_proved_itself() {
    let _gpu = gpu_test_guard();
    let dir = std::env::temp_dir().join(format!("ss2-plc-forget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Some((game, path)) = second_game(&dir) else {
        return;
    };
    let failed = path.with_extension("failed");
    let driver = game.pipeline_store().unwrap().identity().driver.clone();
    end(game);
    std::fs::write(&failed, format!("2\n{driver}")).unwrap();
    // The menu alone tries little.
    let menu = renderer_in(&dir).expect("the adapter is there");
    assert!(loaded(&menu));
    end(menu);
    assert!(failed.exists());
    // A game without a file says nothing about a driver that crashes over every new one.
    let kept = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut without = renderer_in(&dir).expect("the adapter is there");
    assert!(!loaded(&without));
    run(&mut without);
    end(without);
    assert!(failed.exists());
    std::fs::write(&path, kept).unwrap();
    let mut game = renderer_in(&dir).expect("the adapter is there");
    assert!(loaded(&game));
    run(&mut game);
    end(game);
    assert!(!failed.exists(), "it went through a level with a file");
    assert!(path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_a_folder_there_is_no_cache_and_the_picture_is_drawn() {
    let _gpu = gpu_test_guard();
    let config = GpuConfig::default();
    let mut r = match Renderer::new_offscreen_with((64, 64), &config) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    };
    assert!(r.pipeline_store().is_none());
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
        Renderer::new_offscreen_with((96, 96), &config).ok()
    } else {
        renderer_in(&dir)
    };
    let Some(r) = made else {
        return;
    };
    let created = started.elapsed();
    let with_cache = r.pipeline_store().is_some();
    let loaded = with_cache && loaded(&r);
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
