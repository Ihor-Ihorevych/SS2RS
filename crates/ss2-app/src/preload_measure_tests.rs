//! What a level still reads from the archives once it is being played (roadmap T06-009): a measurement, run by name:
//! `SS2_DATA_DIR=... cargo test -p ss2-app --lib preload_measure -- --ignored --nocapture`. It enters three levels with
//! a renderer and the headless audio device, starts every spawner, puts enemies in front of the player, fires, changes
//! weapons and kills them all in waves for a minute of game time, and reports every file opened after the level had
//! started, by the thread that waited for it, with how long the frames took. `SS2_MEASURE_WHO=1` also names the
//! functions that asked for each file (that slows the frames that read; a build without line tables names none).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ss2_game::triggers::GameEvent;
use ss2_platform_api::{FrameInfo, ScriptStep, run_script};
use ss2_vfs::{DirEntry, ReadSeek, Stat, Vfs, VfsPath, read_preload};

use super::*;
use crate::level_session::GameData;

/// One file opened or read.
#[derive(Clone)]
struct Access {
    path: VfsPath,
    thread: String,
    /// The frame of the fight it happened in ([`FRAME`]).
    frame: usize,
    /// The functions that asked for it ([`who`]), empty unless wanted.
    who: String,
    /// Opening and every read of it.
    took: Arc<Mutex<Duration>>,
}

/// The frame of the fight that runs now.
static FRAME: AtomicUsize = AtomicUsize::new(0);
/// How many of the longest frames the report describes.
const LONGEST: usize = 12;

/// The functions of the game this was called from, the nearest first; empty before the fight and unless
/// `SS2_MEASURE_WHO` is set.
fn who() -> String {
    if FRAME.load(Ordering::Relaxed) == 0 || std::env::var_os("SS2_MEASURE_WHO").is_none() {
        return String::new();
    }
    let all = std::backtrace::Backtrace::force_capture().to_string();
    all.lines()
        .filter(|l| l.contains("ss2_") && !l.contains(" at "))
        .filter(|l| {
            !["preload_measure", "Vfs", "vfs"]
                .iter()
                .any(|own| l.contains(own))
        })
        .map(|l| l.trim().split_once(": ").map_or(l, |(_, name)| name))
        .take(7)
        .collect::<Vec<_>>()
        .join(" < ")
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
            frame: FRAME.load(Ordering::Relaxed),
            who: who(),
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

const FRAMES: usize = 3600;
/// A wave of enemies comes every so many frames and dies [`WAVE_DIES`] frames later.
const WAVE: usize = 600;
const WAVE_DIES: usize = 500;
/// How many of one kind a wave puts in front of the player.
const WAVE_OF: u32 = 6;

/// A frame of a sixtieth of a second. Not `run_script` with one frame: the first frame of a script has no delta, so a
/// fight driven that way stands still (T03-099).
fn play_frame(app: &mut App, index: usize) {
    app.frame(&FrameInfo {
        index: index as u64 + 1,
        delta: Duration::from_nanos(16_666_667),
    });
}

/// The waves of the fight: what `frame` starts or ends. Returns how many enemies died.
fn waves(app: &mut App, frame: usize) -> usize {
    let Some(Phase::Playing(playing)) = &mut app.phase else {
        panic!("the level was left in frame {frame}")
    };
    let session = &mut playing.session;
    assert!(
        session.vitals().is_alive(),
        "the player died in frame {frame}"
    );
    if frame % WAVE == WAVE_DIES {
        return session.cheat_kill_all();
    }
    if frame.is_multiple_of(WAVE) {
        let gameplay = session.gameplay_mut();
        for target in gameplay.spawner_ids().collect::<Vec<_>>() {
            gameplay.send_event_after(
                GameEvent::Trigger {
                    target,
                    source: None,
                },
                0.0,
            );
        }
        let names = session.gameplay().cheat_spawn_names();
        if let Some(name) = names.get(frame / WAVE % names.len().max(1)) {
            let _ = session.cheat_spawn(name, WAVE_OF);
        }
    }
    0
}

/// Seconds of play of the level so far.
fn seconds_played(app: &App) -> u32 {
    match &app.phase {
        Some(Phase::Playing(p)) => p.session.level_statistics(0).playing_seconds,
        _ => 0,
    }
}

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
    app.stats = Some(FrameStats::new());
    app.start_level = Some(level.to_owned());
    let loading = Instant::now();
    while !app.is_playing() || app.entering() {
        assert!(loading.elapsed() < Duration::from_secs(120), "never loaded");
        run_script(&mut app, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(2));
    }
    // The player must live through it: a dead one waits at the respawn, and the chapter starts over.
    app.dev.run("sv_cheats 1");
    app.dev.run("god");
    let loading = loading.elapsed();
    let started = log.lock().unwrap().len();
    let key = |key, pressed| {
        ScriptStep::from(InputEvent::Key {
            key,
            pressed,
            repeat: false,
        })
    };
    let digits = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3];
    let mut killed = 0;
    let mut times = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        FRAME.store(frame, Ordering::Relaxed);
        killed += waves(&mut app, frame);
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
        play_frame(&mut app, frame);
        times.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let played = seconds_played(&app);
    assert!(
        played > 0 && killed > 0,
        "no fight: {played} s, {killed} killed"
    );
    std::thread::sleep(Duration::from_millis(500));
    if !report {
        return;
    }
    // T03-098: F6 on the frame: encode, pack, write and sync the whole save.
    let saves = std::env::temp_dir().join("ss2-hitch-probe-saves");
    std::fs::create_dir_all(&saves).unwrap();
    app.save_dir = Some(saves.clone());
    for _ in 0..3 {
        let at = Instant::now();
        let saved = app.write_save("probe.ss2save", "");
        let size = std::fs::metadata(saves.join("probe.ss2save")).map_or(0, |m| m.len());
        println!(
            "quick save on the frame: {:.1} ms, {size} bytes, {saved:?}",
            at.elapsed().as_secs_f64() * 1e3
        );
    }
    for _ in 0..3 {
        let at = Instant::now();
        let saved = app.write_save_with("probe.ss2save", "", true);
        println!(
            "quick save handed to the save thread: {:.1} ms on the frame, {saved:?}",
            at.elapsed().as_secs_f64() * 1e3
        );
        crate::save_writer::flush();
    }
    let _ = std::fs::remove_dir_all(&saves);
    let log = log.lock().unwrap();
    let after = &log[started..];
    let ms = |a: &Access| a.took.lock().unwrap().as_secs_f64() * 1e3;
    let mut slowest: Vec<usize> = (0..times.len()).collect();
    slowest.sort_by(|a, b| times[*b].total_cmp(&times[*a]));
    let this = std::thread::current().name().unwrap_or("?").to_owned();
    for &frame in slowest.iter().take(LONGEST) {
        let of: Vec<&Access> = after
            .iter()
            .filter(|a| a.frame == frame && a.thread == this)
            .collect();
        println!(
            "  frame {frame} ({} after a wave): {:.1} ms, {} reads of {:.1} ms: {}",
            frame % WAVE,
            times[frame],
            of.len(),
            of.iter().map(|a| ms(a)).sum::<f64>(),
            of.iter()
                .map(|a| a.path.to_string())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    let mut askers: BTreeMap<&str, Vec<&Access>> = BTreeMap::new();
    for a in after
        .iter()
        .filter(|a| a.thread == this && !a.who.is_empty())
    {
        askers.entry(&a.who).or_default().push(a);
    }
    for (who, all) in askers {
        println!(
            "  asked {} times, {:.1} ms, the first for {}: {who}",
            all.len(),
            all.iter().map(|a| ms(a)).sum::<f64>(),
            all[0].path
        );
    }
    let mut threads: BTreeMap<&str, Vec<&Access>> = BTreeMap::new();
    for access in after {
        threads.entry(&access.thread).or_default().push(access);
    }
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let longest = (0..times.len())
        .max_by(|a, b| times[*a].total_cmp(&times[*b]))
        .unwrap_or(0);
    println!(
        "== {level}: load {} ms, {played} s played, {killed} killed; a frame {:.2} ms, median {:.2}, 99th {:.2}, \
         longest {:.1} (frame {longest}); {} files listed, {} opened in play",
        loading.as_millis(),
        times.iter().sum::<f64>() / times.len() as f64,
        sorted[sorted.len() / 2],
        sorted[sorted.len() * 99 / 100],
        times[longest],
        listed.len(),
        after.len()
    );
    for (thread, all) in threads {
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
            println!("    {mark} {:.1} ms frame {} {}", ms(a), a.frame, a.path);
        }
    }
}

#[test]
#[ignore = "a measurement, run by name"]
fn preload_measure() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    // `SS2_MEASURE_LEVEL` measures that level instead.
    let only = std::env::var("SS2_MEASURE_LEVEL").ok();
    let usual = ["1_1_jungle", "1_2_approachingvillage", "1_5_city_suburbs"];
    for level in only.as_deref().map_or(usual.to_vec(), |o| vec![o]) {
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

/// What is left to be read the first time it is needed in play (T03-098): each first use below timed on its own, the
/// best of three (the first of them is the cold one; the operating system's cache is warm for the rest, as it is for a
/// second visit). Run by name, with a GPU: `SS2_DATA_DIR=... cargo test -p ss2-app --lib first_use_costs -- --ignored
/// --nocapture`.
#[test]
#[ignore = "a measurement, run by name"]
fn first_use_costs() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
        eprintln!("SKIPPED (no GPU adapter)");
        return;
    };
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    let ms = |at: Instant| at.elapsed().as_secs_f64() * 1e3;
    let report = |what: &str, times: &[f64]| {
        let best = times.iter().copied().fold(f64::MAX, f64::min);
        println!("{what}: first {:.2} ms, best {best:.2} ms", times[0]);
    };
    let time = |what: &str, mut run: Box<dyn FnMut() + '_>| {
        let times: Vec<f64> = (0..3)
            .map(|_| {
                let at = Instant::now();
                run();
                ms(at)
            })
            .collect();
        report(what, &times);
    };
    time(
        "serious bomb glare (GlobalGameParameters)",
        Box::new(|| {
            let _ = ss2_game::bomb_glare::SeriousBombGlare::read_or_retail(&vfs);
        }),
    );
    time(
        "sniper zoom parameters",
        Box::new(|| {
            ss2_game::sniper_zoom::load_zoom_params(&vfs, false).unwrap();
        }),
    );
    time(
        "hand grenade parameters",
        Box::new(|| {
            ss2_game::hand_grenade::HandGrenade::load(&vfs).unwrap();
        }),
    );
    time(
        "auto aim parameters",
        Box::new(|| {
            let _ = ss2_game::auto_aim::AutoAimAngle::read_or_retail(&vfs);
        }),
    );
    time(
        "zoom sound scheme",
        Box::new(|| {
            crate::model_sounds::weapon_scheme_sound(&vfs, ss2_game::sniper_zoom::SNIPER, "Zoom");
        }),
    );
    // A boss's icon and name, from the parameter file of every kind of 1_8_bossarena and 6_5_bossarena.
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for id in ["1_8_bossarena", "6_5_bossarena"] {
        let Some(level) = levels.iter().find(|l| l.id == id) else {
            continue;
        };
        let mut gameplay = ss2_game::entities::GameplayWorld::new();
        gameplay
            .spawn_level(&vfs.read(&level.wld).unwrap())
            .unwrap();
        for (params, _) in gameplay.puppet_kinds() {
            time(
                &format!("boss icon and name of {params}"),
                Box::new(|| {
                    let _ = ss2_game::rides::boss_icon(&vfs, &params);
                    let _ = ss2_game::rides::boss_name(&vfs, &params);
                }),
            );
        }
    }
    // The two textures of the bullet tracers, read and uploaded the first time a shot leaves one.
    for path in [
        "Content/SeriousSam2/Textures/Effects/Bullets/BulletTrail_01.tex",
        "Content/SeriousSam2/Textures/Effects/Bullets/BulletTrail_02.tex",
    ] {
        let at = Instant::now();
        let data = crate::particles_view::read_texture(&vfs, path).unwrap();
        let read = ms(at);
        renderer.create_texture(&data).unwrap();
        println!(
            "tracer texture {path}: read {read:.2} ms, with the upload {:.2} ms",
            ms(at)
        );
    }
    // A picture of a 2560x1440 window, encoded and written as a screenshot is.
    let (w, h) = (2560u32, 1440u32);
    let pixels: Vec<u8> = (0..w * h * 4)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let image = ss2_render::ImageRgba8 {
        width: w,
        height: h,
        pixels,
    };
    let folder = std::env::temp_dir().join("ss2-hitch-probe-shots");
    let at = Instant::now();
    let path = crate::screenshot::save_interactive(&folder, &image).unwrap();
    println!(
        "screenshot of 2560x1440 encoded and written on the frame: {:.1} ms",
        ms(at)
    );
    let _ = std::fs::remove_dir_all(&folder);
    let _ = path;
    // A step of the render scale: the targets are made again at the next size.
    if let Ok(mut big) = ss2_render::Renderer::new_offscreen((1920, 1080)) {
        big.set_msaa(4);
        let camera = ss2_render_api::Camera::default();
        let sky = ss2_ui::Color([0.2, 0.3, 0.5, 1.0]);
        let mut frame = |scale: f32| {
            big.set_render_scale(scale);
            let at = Instant::now();
            big.render_world_to_image(&camera, None, sky).unwrap();
            ms(at)
        };
        let steady: Vec<f64> = (0..4).map(|_| frame(1.0)).collect();
        println!("render at 1.0, 1920x1080, 4x: {steady:.1?} ms");
        for scale in [0.95, 0.9, 0.85, 0.95, 1.0] {
            let first = frame(scale);
            let again = frame(scale);
            println!("render scale {scale}: first frame {first:.1} ms, next {again:.1} ms");
        }
    }
    // A crosshair, each of the twenty, read, decoded and uploaded.
    let mut assets = crate::hud_assets::HudAssets::load(&mut renderer, &vfs);
    for index in 0..20u8 {
        let at = Instant::now();
        assets.ensure_crosshair(&mut renderer, &vfs, index);
        println!("crosshair {index}: {:.2} ms", ms(at));
    }
    // Every character a player may look like: the body's model, read and uploaded.
    for look in ss2_game::player_look::all(&vfs) {
        let mut cache = crate::puppet_render::PuppetModelCache::new();
        let at = Instant::now();
        let loaded = crate::puppet_render::load_body(&mut renderer, &vfs, &mut cache, &look.model);
        println!("body of {:?}: {:.2} ms, loaded {loaded}", look.id, ms(at));
    }
}
