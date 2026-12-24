//! What a level still reads from the archives once it is being played (roadmap T06-009): a measurement, run by name:
//! `SS2_DATA_DIR=... cargo test -p ss2-app --lib preload_measure -- --ignored --nocapture`. It enters three levels with
//! a renderer and the headless audio device, starts every spawner, fires and changes weapons for half a minute of game
//! time and reports every file opened after the level had started, by the thread that waited for it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ss2_game::triggers::GameEvent;
use ss2_platform_api::{ScriptStep, run_script};
use ss2_vfs::{DirEntry, ReadSeek, Stat, Vfs, VfsPath, read_preload};

use super::*;
use crate::level_session::GameData;

/// One file opened or read.
#[derive(Clone)]
struct Access {
    path: VfsPath,
    thread: String,
    /// Opening and every read of it.
    took: Arc<Mutex<Duration>>,
}

type Log = Arc<Mutex<Vec<Access>>>;

/// The install, every `open` and `read` of it written down.
struct Recording {
    inner: ss2_vfs::LayeredVfs,
    log: Log,
}

impl Recording {
    fn note(&self, path: &VfsPath, took: Duration) -> Arc<Mutex<Duration>> {
        let took = Arc::new(Mutex::new(took));
        self.log.lock().unwrap().push(Access {
            path: path.clone(),
            thread: std::thread::current().name().unwrap_or("?").to_owned(),
            took: took.clone(),
        });
        took
    }
}

struct Timed {
    inner: Box<dyn ReadSeek>,
    took: Arc<Mutex<Duration>>,
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let at = Instant::now();
        let n = self.inner.read(buf);
        *self.took.lock().unwrap() += at.elapsed();
        n
    }
}

impl Seek for Timed {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

impl Vfs for Recording {
    fn stat(&self, path: &VfsPath) -> ss2_core::Result<Stat> {
        self.inner.stat(path)
    }

    fn open(&self, path: &VfsPath) -> ss2_core::Result<Box<dyn ReadSeek>> {
        let at = Instant::now();
        let inner = self.inner.open(path)?;
        let took = self.note(path, at.elapsed());
        Ok(Box::new(Timed { inner, took }))
    }

    fn read(&self, path: &VfsPath) -> ss2_core::Result<Vec<u8>> {
        let at = Instant::now();
        let bytes = self.inner.read(path)?;
        self.note(path, at.elapsed());
        Ok(bytes)
    }

    fn list(&self, dir: &VfsPath) -> ss2_core::Result<Vec<DirEntry>> {
        self.inner.list(dir)
    }
}

const FRAMES: usize = 1800;

fn measure(dir: &std::path::Path, level: &str, report: bool) {
    let log: Log = Arc::default();
    let vfs = Arc::new(Recording {
        inner: ss2_vfs::mount_install(dir).expect("the install mounts"),
        log: log.clone(),
    });
    let game = GameData::from_vfs(vfs.clone()).unwrap();
    let wld = game.find(level).expect("the level").wld.clone();
    let listed: BTreeSet<VfsPath> = read_preload(vfs.as_ref(), &wld)
        .into_iter()
        .map(|e| e.path)
        .collect();
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    app.sound = AppAudio::new(crate::audio_out::start_headless(Some(vfs.clone())));
    let Ok(renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
        eprintln!("SKIPPED (no GPU adapter)");
        return;
    };
    app.renderer = Some(renderer);
    app.start_level = Some(level.to_owned());
    let loading = Instant::now();
    while !app.is_playing() || app.entering() {
        assert!(loading.elapsed() < Duration::from_secs(120), "never loaded");
        run_script(&mut app, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(2));
    }
    let loading = loading.elapsed();
    let started = log.lock().unwrap().len();
    let Some(Phase::Playing(playing)) = &mut app.phase else {
        panic!("not playing")
    };
    let gameplay = playing.session.gameplay_mut();
    let spawners: Vec<_> = gameplay.spawner_ids().collect();
    for &target in &spawners {
        gameplay.send_event_after(
            GameEvent::Trigger {
                target,
                source: None,
            },
            0.0,
        );
    }
    let key = |key, pressed| {
        ScriptStep::from(InputEvent::Key {
            key,
            pressed,
            repeat: false,
        })
    };
    let digits = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3];
    let mut longest_frame = Duration::ZERO;
    for frame in 0..FRAMES {
        if frame % 200 == 100 {
            let k = digits[(frame / 200) % digits.len()];
            run_script(&mut app, [key(k, true), key(k, false)]);
        }
        if frame % 60 == 0 {
            let fire = |pressed| {
                ScriptStep::from(InputEvent::MouseButton {
                    button: MouseButton::Left,
                    pressed,
                })
            };
            run_script(&mut app, [fire((frame / 60) % 2 == 0)]);
        }
        let at = Instant::now();
        run_script(&mut app, [ScriptStep::Frame]);
        longest_frame = longest_frame.max(at.elapsed());
    }
    std::thread::sleep(Duration::from_millis(500));
    if !report {
        return;
    }
    let log = log.lock().unwrap();
    let after = &log[started..];
    let mut threads: BTreeMap<&str, Vec<&Access>> = BTreeMap::new();
    for access in after {
        threads.entry(&access.thread).or_default().push(access);
    }
    println!(
        "== {level}: {} spawners, load {} ms, longest frame {:.1} ms, {} files listed, {} opened in play",
        spawners.len(),
        loading.as_millis(),
        longest_frame.as_secs_f64() * 1e3,
        listed.len(),
        after.len()
    );
    for (thread, all) in threads {
        let ms = |a: &Access| a.took.lock().unwrap().as_secs_f64() * 1e3;
        let worst = all.iter().max_by(|a, b| ms(a).total_cmp(&ms(b))).unwrap();
        println!(
            "  {thread}: {} ({} on the list), longest {:.1} ms {}, total {:.1} ms",
            all.len(),
            all.iter().filter(|a| listed.contains(&a.path)).count(),
            ms(worst),
            worst.path,
            all.iter().map(|a| ms(a)).sum::<f64>()
        );
        for a in all {
            let mark = if listed.contains(&a.path) { '*' } else { ' ' };
            println!("    {mark} {:.1} ms {}", ms(a), a.path);
        }
    }
}

#[test]
#[ignore = "a measurement, run by name"]
fn preload_measure() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    // `SS2_MEASURE_LEVEL` measures one level only.
    let only = std::env::var("SS2_MEASURE_LEVEL").ok();
    for level in ["1_1_jungle", "1_2_approachingvillage", "1_5_city_suburbs"] {
        if only.as_deref().is_some_and(|o| o != level) {
            continue;
        }
        // Once unreported, so that the operating system's cache is as warm for every run that is compared.
        measure(&dir, level, false);
        measure(&dir, level, true);
    }
}

/// The memory high-water marks of one level's load (T02-044), from the start of the load to the level being entered:
/// `SS2_DATA_DIR=... SS2_MEASURE_LEVEL=1_1_jungle cargo test --release -p ss2-app --lib load_memory_measure --
/// --ignored --nocapture`. One level a process, for the marks never fall. Windows only.
#[test]
#[ignore = "a measurement, run by name"]
fn load_memory_measure() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    let level = std::env::var("SS2_MEASURE_LEVEL").unwrap_or_else(|_| "1_1_jungle".to_owned());
    let game = GameData::from_vfs(Arc::new(
        ss2_vfs::mount_install(&dir).expect("the install mounts"),
    ))
    .unwrap();
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    let Ok(renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
        eprintln!("SKIPPED (no GPU adapter)");
        return;
    };
    app.renderer = Some(renderer);
    app.start_level = Some(level.clone());
    let peaks = || {
        let ask = format!(
            "$p = Get-Process -Id {}; '{{0:F0}} {{1:F0}}' -f ($p.PeakWorkingSet64 / 1MB), \
             ($p.PeakPagedMemorySize64 / 1MB)",
            std::process::id()
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &ask])
            .output()
            .map_or_else(
                |e| e.to_string(),
                |o| String::from_utf8_lossy(&o.stdout).trim().to_owned(),
            )
    };
    let before = peaks();
    let loading = Instant::now();
    let mut longest = Duration::ZERO;
    while !app.is_playing() || app.entering() {
        assert!(loading.elapsed() < Duration::from_secs(120), "never loaded");
        let frame = Instant::now();
        run_script(&mut app, [ScriptStep::Frame]);
        longest = longest.max(frame.elapsed());
        std::thread::sleep(Duration::from_millis(2));
    }
    println!(
        "== {level}: longest frame {} ms, load {} ms, peak working set and private MiB: before {before}, after {}",
        longest.as_millis(),
        loading.elapsed().as_millis(),
        peaks()
    );
}
