//! How much graphics memory a level needs (roadmap T04-157): a measurement, run by name, without a window. It does nothing unless
//! `SS2_VRAM` is set, needs the game data and a graphics card, and plays no level for a player: it enters each level as the app does,
//! draws frames offscreen at the size asked for with the settings of a quality tier, and prints what the graphics card's allocator holds
//! (by what it is for) next to what the process holds in main memory. `docs/SCENARIOS.md` says how to start it.
//!
//! ```text
//! SS2_DATA_DIR=... SS2_VRAM=levels cargo test --release -p ss2-app --lib vram -- --ignored --nocapture
//! ```
//!
//! | Variable | Meaning | Default |
//! |---|---|---|
//! | `SS2_VRAM` | `levels`: every level in turn, one line each; `memory`: the main memory of the process in the same walk (T03-110) | none: nothing happens |
//! | `SS2_VRAM_FIGHT` | `1` (with `memory`): spawn every kind of enemy of the level, 8 of each, and fire for 8 seconds | off |
//! | `SS2_VRAM_LOWMEM` | `1` (with `memory`): send the low-memory warning in each level and print what it gave back and how the process moved (T03-138) | off |
//! | `SS2_VRAM_TRIM` | `1` (with `memory`): empty the working set after the level's play and play two more seconds; the `active_*` columns are what came back (what the level really touches). The working set of the next level starts low then, so the other columns are not comparable with a run without it | off |
//! | `SS2_KEEP_IMAGE_PIXELS` | any value: the renderer keeps the interface pictures' pixels as before T03-110 (to measure what that saves) | off |
//! | `SS2_VRAM_CHANGES` | with `memory`: how many level changes in a row (the first ten levels, again) | 0 |
//! | `SS2_VRAM_TIERS` | `low,medium,high,ultra` (any of them) | all four |
//! | `SS2_VRAM_SIZES` | `1920x1080,3840x2160` | both |
//! | `SS2_VRAM_LEVELS` | level ids, comma separated | every level |
//! | `SS2_VRAM_SECONDS` | seconds of play in each level | 4 |
//! | `SS2_VRAM_LABELS` | `1`: also the largest labels of each level | off |
//! | `SS2_VRAM_ANISO` | `1`, `2`, `4`, `8` or `16`: the anisotropy of the tier is replaced by it | the tier's |
//! | `SS2_VRAM_DETAIL` | `quarter`, `half` or `full`: the texture detail of the tier is replaced by it | the tier's |
//!
//! The graphics card is shared with a tool that measures time on it: while the folder `gpu.busy` exists in `SS2_GPU_BUSY_DIR` the
//! tool waits (at most 20 minutes, an older folder is a leftover).

use std::time::{Duration, Instant};

use ss2_platform_api::{FrameInfo, ScriptStep, run_script};
use ss2_render_api::quality::{QualitySettings, QualityTier, TextureDetail};
use ss2_render_api::texture_sampling::WorldSampling;

use super::*;
use crate::level_session::GameData;

const MIB: f64 = 1024.0 * 1024.0;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The working set and the private bytes of this process, in MiB, and what the system says it holds of the graphics card's
/// dedicated and shared memory (0 when the counters do not answer).
fn process_memory() -> (u64, u64, u64, u64) {
    let ask = format!(
        "$p = Get-Process -Id {id}; $d = 0; $s = 0; try {{ $d = (Get-Counter '\\GPU Process Memory(pid_{id}*)\\Dedicated Usage' -ErrorAction Stop).CounterSamples | Measure-Object CookedValue -Sum | ForEach-Object Sum; $s = (Get-Counter '\\GPU Process Memory(pid_{id}*)\\Shared Usage' -ErrorAction Stop).CounterSamples | Measure-Object CookedValue -Sum | ForEach-Object Sum }} catch {{}}; '{{0:F0}} {{1:F0}} {{2:F0}} {{3:F0}}' -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB), ($d / 1MB), ($s / 1MB)",
        id = std::process::id()
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ask])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let mut parts = out.split_whitespace().filter_map(|s| s.parse().ok());
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// Wait while the folder that says "the graphics card is being timed" stands (a leftover older than 20 minutes does not count).
fn wait_for_the_card() {
    let dir = std::env::var("SS2_GPU_BUSY_DIR").unwrap_or_else(|_| {
        "C:/Users/Ihor/AppData/Local/Temp/claude/s/390506158089/scratchpad".into()
    });
    let busy = std::path::Path::new(&dir).join("gpu.busy");
    let began = Instant::now();
    while let Ok(meta) = std::fs::metadata(&busy) {
        let age = meta
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .unwrap_or_default();
        if age > Duration::from_secs(20 * 60) || began.elapsed() > Duration::from_secs(20 * 60) {
            break;
        }
        std::thread::sleep(Duration::from_secs(10));
    }
}

/// What a label of the allocator's report is for.
fn kind_of(label: &str) -> &'static str {
    match label {
        l if l.starts_with("world texture")
            || l == "world white texel"
            || l == "placeholder texture" =>
        {
            "textures"
        }
        l if l.starts_with("world mesh")
            || l.contains("skinned")
            || l.contains("vertices")
            || l.contains("indices")
            || l.contains("tangents")
            || l.contains("uvs") =>
        {
            "meshes"
        }
        l if l.contains("depth")
            || l.contains("target")
            || l.contains("scene")
            || l.contains("bloom")
            || l.contains("fxaa")
            || l.contains("msaa")
            || l.contains("multisampled")
            || l.contains("outlines")
            || l.contains("resolve")
            || l.contains("refraction")
            || l.contains("crop")
            || l.contains("capture")
            || l.contains("gamma") =>
        {
            "targets"
        }
        l if l.contains("image")
            || l.contains("glyph")
            || l.contains("font")
            || l.contains("atlas")
            || l.contains("ui") =>
        {
            "interface"
        }
        _ => "other",
    }
}

#[derive(Default, Clone, Copy)]
struct Kinds {
    textures: u64,
    meshes: u64,
    targets: u64,
    interface: u64,
    other: u64,
}

impl Kinds {
    fn of(memory: &ss2_render::GpuMemory) -> Self {
        let mut k = Self::default();
        for (label, _, bytes) in &memory.by_label {
            match kind_of(label) {
                "textures" => k.textures += bytes,
                "meshes" => k.meshes += bytes,
                "targets" => k.targets += bytes,
                "interface" => k.interface += bytes,
                _ => k.other += bytes,
            }
        }
        k
    }
}

struct Rig {
    app: App,
    index: u64,
    tier: QualityTier,
    size: (u32, u32),
}

impl Rig {
    fn new(dir: &std::path::Path, tier: QualityTier, size: (u32, u32)) -> Option<Self> {
        let vfs = Arc::new(ss2_vfs::mount_install(dir).expect("the install mounts"));
        let game = GameData::from_vfs(vfs.clone()).unwrap();
        let mut app = App::new(
            Settings::for_platform(ss2_core::settings::PlatformClass::current()),
            None,
            None,
            None,
            Levels::new(Some(game)),
        );
        app.sound = AppAudio::new(crate::audio_out::start_headless(Some(vfs.clone())));
        let Ok(mut renderer) = ss2_render::Renderer::new_offscreen(size) else {
            eprintln!("SKIPPED (no GPU adapter)");
            return None;
        };
        renderer.set_offscreen_frames(true);
        let mut quality = QualitySettings::preset(tier);
        // The picture's scale must not wander with the time the card takes.
        quality.dynamic_resolution = false;
        if let Some(detail) = std::env::var("SS2_VRAM_DETAIL").ok().as_deref() {
            quality.texture_detail = match detail {
                "quarter" => TextureDetail::Quarter,
                "half" => TextureDetail::Half,
                _ => TextureDetail::Full,
            };
        }
        // `SS2_VRAM_ANISO`: the anisotropy of the tier replaced (1, 2, 4, 8 or 16), to see which part of a difference it is.
        if let Some(aniso) = std::env::var("SS2_VRAM_ANISO")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            quality.anisotropy = aniso;
        }
        // As the app starts a renderer, with what the tier says.
        renderer.set_world_sampling(WorldSampling::from_quality(&quality, 16));
        renderer.set_view_distance(quality.view_distance);
        renderer.set_lod_bias(crate::app::model_lod_bias(&quality, Some(vfs.as_ref())));
        renderer.set_render_scale(quality.render_scale);
        let level = crate::level_session::anti_aliasing_level(vfs.as_ref()) as u8;
        app.game.video.anti_aliasing = Some(crate::level_session::affordable_anti_aliasing(
            tier,
            &renderer.msaa_counts(),
            level,
        ));
        app.quality = quality.clone();
        app.game.quality = quality;
        app.renderer = Some(renderer);
        app.stats = Some(FrameStats::new());
        Some(Self {
            app,
            index: 0,
            tier,
            size,
        })
    }

    fn frame(&mut self, delta: Duration) {
        self.index += 1;
        self.app.frame(&FrameInfo {
            index: self.index,
            delta,
        });
    }

    fn gpu(&self) -> Option<ss2_render::GpuMemory> {
        self.app
            .renderer
            .as_ref()
            .and_then(ss2_render::Renderer::gpu_memory)
    }

    fn click(&mut self, pressed: bool) {
        run_script(
            &mut self.app,
            [ScriptStep::from(InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            })],
        );
    }

    /// Enter `id`; the most the graphics card held while it loaded, in bytes, and how long it took.
    fn enter(&mut self, id: &str) -> (u64, Duration) {
        let at = Instant::now();
        if self.app.is_playing() {
            self.app.start_loading(id);
        } else {
            self.app.start_level = Some(id.to_owned());
        }
        let mut peak = 0;
        let mut n = 0u32;
        loop {
            self.frame(Duration::ZERO);
            n += 1;
            if n.is_multiple_of(4) {
                peak = peak.max(self.gpu().map_or(0, |m| m.allocated_bytes));
            }
            if self.app.start_level.is_none()
                && self.app.is_playing()
                && !self.app.entering()
                && self.app.covered == 0
            {
                break;
            }
            assert!(at.elapsed() < Duration::from_secs(240), "{id} never loaded");
            std::thread::sleep(Duration::from_millis(1));
        }
        (peak, at.elapsed())
    }
}

fn sizes_from_env() -> Vec<(u32, u32)> {
    std::env::var("SS2_VRAM_SIZES")
        .unwrap_or_else(|_| "1920x1080,3840x2160".into())
        .split(',')
        .filter_map(|s| {
            let (w, h) = s.trim().split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .collect()
}

fn tiers_from_env() -> Vec<QualityTier> {
    std::env::var("SS2_VRAM_TIERS")
        .unwrap_or_else(|_| "low,medium,high,ultra".into())
        .split(',')
        .filter_map(QualityTier::from_name)
        .collect()
}

/// What the process held at the three moments of entering a level (MiB, working set and private bytes each): the most while it was
/// read (the worker is busy and nothing is in play yet), what it held when the reading was done, and the most while it was sent to
/// the card.
struct Entering {
    read_peak: (u64, u64),
    read_done: (u64, u64),
    upload_peak: (u64, u64),
}

impl Rig {
    /// [`Rig::enter`] with the process's memory taken at the moments of [`Entering`].
    fn enter_phases(&mut self, sampler: &Sampler, id: &str) -> (Entering, Duration) {
        let at = Instant::now();
        let _ = sampler.take_peak();
        if self.app.is_playing() {
            self.app.start_loading(id);
        } else {
            self.app.start_level = Some(id.to_owned());
        }
        let mut read_peak = None;
        let mut read_done = (0, 0);
        loop {
            self.frame(Duration::ZERO);
            if read_peak.is_none() && self.app.start_level.is_none() && self.app.is_playing() {
                // The level is read: the session stands, and the card has none of it yet.
                read_done = sampler.now();
                read_peak = Some(sampler.take_peak());
            }
            if self.app.start_level.is_none()
                && self.app.is_playing()
                && !self.app.entering()
                && self.app.covered == 0
            {
                break;
            }
            assert!(at.elapsed() < Duration::from_secs(240), "{id} never loaded");
            std::thread::sleep(Duration::from_millis(1));
        }
        let upload_peak = sampler.take_peak();
        (
            Entering {
                read_peak: read_peak.unwrap_or(upload_peak),
                read_done,
                upload_peak,
            },
            at.elapsed(),
        )
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / MIB
}

fn levels(dir: &std::path::Path) {
    let only: Option<Vec<String>> = std::env::var("SS2_VRAM_LEVELS")
        .ok()
        .map(|v| v.split(',').map(str::to_owned).collect());
    let seconds: f64 = env_or("SS2_VRAM_SECONDS", 4.0);
    let labels = std::env::var("SS2_VRAM_LABELS").is_ok();
    for tier in tiers_from_env() {
        for size in sizes_from_env() {
            wait_for_the_card();
            let Some(mut rig) = Rig::new(dir, tier, size) else {
                return;
            };
            let ids: Vec<String> = rig
                .app
                .levels
                .entries()
                .into_iter()
                .map(|e| e.id)
                .filter(|id| id != crate::play::TEST_ROOM_ID)
                .filter(|id| only.as_ref().is_none_or(|o| o.contains(id)))
                .collect();
            for _ in 0..30 {
                rig.frame(Duration::from_millis(16));
            }
            let menu = rig.gpu().map_or(0, |m| m.allocated_bytes);
            let (ws, private, _, _) = process_memory();
            println!(
                "== {} {}x{}: AA {:?}, {} levels; the menu holds {:.1} MiB (process: {ws} MiB working set, {private} private)",
                tier.name(),
                size.0,
                size.1,
                rig.app.game.video.anti_aliasing,
                ids.len(),
                mib(menu)
            );
            if let Some(renderer) = &rig.app.renderer {
                let report = renderer.report();
                println!(
                    "adapter {} ({}): video memory {:?} MiB, the tier it starts a new player on: {}",
                    report.adapter,
                    report.device_type,
                    report.video_memory.map(|bytes| bytes >> 20),
                    report.default_quality_tier().name()
                );
            }
            println!(
                "level,tier,size,load_ms,load_peak_mib,settled_mib,play_peak_mib,reserved_mib,textures,meshes,targets,interface,other,private_mib,ws_mib,os_dedicated_mib,os_shared_mib"
            );
            for id in &ids {
                // Another tool may be timing the card: nothing is drawn while it does.
                wait_for_the_card();
                let (peak, took) = rig.enter(id);
                rig.app.dev.run("sv_cheats 1");
                rig.app.dev.run("give all");
                rig.app.dev.run("god");
                for _ in 0..30 {
                    rig.frame(Duration::from_millis(16));
                }
                let settled = rig.gpu().expect("an allocator report");
                let mut play_peak = settled.allocated_bytes;
                let frames = (seconds * 60.0) as u32;
                for f in 0..frames {
                    if f % 30 == 0 {
                        rig.click(f % 60 < 30);
                    }
                    rig.frame(Duration::from_nanos(16_666_667));
                    if f % 20 == 0 {
                        play_peak = play_peak.max(rig.gpu().map_or(0, |m| m.allocated_bytes));
                    }
                }
                let end = rig.gpu().expect("an allocator report");
                play_peak = play_peak.max(end.allocated_bytes);
                let (ws, private, dedicated, shared) = process_memory();
                let k = Kinds::of(&end);
                println!(
                    "{id},{},{}x{},{},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{private},{ws},{dedicated},{shared}",
                    rig.tier.name(),
                    rig.size.0,
                    rig.size.1,
                    took.as_millis(),
                    mib(peak),
                    mib(end.allocated_bytes),
                    mib(play_peak),
                    mib(end.reserved_bytes),
                    mib(k.textures),
                    mib(k.meshes),
                    mib(k.targets),
                    mib(k.interface),
                    mib(k.other),
                );
                if labels {
                    for (label, n, bytes) in end.by_label.iter().take(40) {
                        println!("    {label:<42} {n:>6} {:>10.2} MiB", mib(*bytes));
                    }
                }
            }
            rig.app.leave_game();
            for _ in 0..60 {
                rig.frame(Duration::from_millis(16));
            }
            let left = rig.gpu();
            let after = left.as_ref().map_or(0, |m| m.allocated_bytes);
            let (ws, private, _, _) = process_memory();
            println!(
                "after the last level, in the menu again: {:.1} MiB (before the first: {:.1}); process {ws} MiB working set, {private} private",
                mib(after),
                mib(menu)
            );
            if labels && let Some(left) = left {
                for (label, n, bytes) in left.by_label.iter().take(12) {
                    println!("    {label:<42} {n:>6} {:>10.2} MiB", mib(*bytes));
                }
            }
        }
    }
}

#[test]
#[ignore = "a measurement, run by name"]
fn vram() {
    let Ok(mode) = std::env::var("SS2_VRAM") else {
        return;
    };
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    match mode.as_str() {
        "levels" => levels(&dir),
        "memory" => memory(&dir),
        "parts" => parts(&dir),
        "stills" => stills(&dir),
        other => panic!("SS2_VRAM is levels, not {other}"),
    }
}

/// A still of each level at a tier (`SS2_VRAM=stills`), to put the picture of one build beside another's: the level is entered,
/// the player stands still for two seconds, and the app's own screenshot is taken. `SS2_VRAM_STILLS` is the folder and
/// `SS2_VRAM_TAG` the first part of the file names (`new` unless set).
/// The frames of a still pass the time of a frame at 60 a second (one of no time leaves the level covered).
const FRAME: Duration = Duration::from_nanos(16_666_667);

fn stills(dir: &std::path::Path) {
    let out = std::path::PathBuf::from(
        std::env::var("SS2_VRAM_STILLS")
            .expect("SS2_VRAM_STILLS names the folder for the pictures"),
    );
    let tag = std::env::var("SS2_VRAM_TAG").unwrap_or_else(|_| "new".into());
    let only: Option<Vec<String>> = std::env::var("SS2_VRAM_LEVELS")
        .ok()
        .map(|v| v.split(',').map(str::to_owned).collect());
    let size = sizes_from_env()[0];
    std::fs::create_dir_all(&out).expect("the folder for the pictures");
    for tier in tiers_from_env() {
        wait_for_the_card();
        let Some(mut rig) = Rig::new(dir, tier, size) else {
            return;
        };
        let ids: Vec<String> = rig
            .app
            .levels
            .entries()
            .into_iter()
            .map(|e| e.id)
            .filter(|id| id != crate::play::TEST_ROOM_ID)
            .filter(|id| only.as_ref().is_none_or(|o| o.contains(id)))
            .collect();
        for id in &ids {
            wait_for_the_card();
            rig.enter(id);
            for _ in 0..120 {
                rig.frame(FRAME);
            }
            let tmp = out.join("tmp");
            let _ = std::fs::remove_dir_all(&tmp);
            rig.app.screenshot_dir = Some(tmp.clone());
            rig.app.capture_pending = true;
            // The app takes a picture only where it has a window to take it of.
            rig.app.test_canvas =
                ss2_ui::Canvas::fit(ss2_ui::CANVAS_W as u32, ss2_ui::CANVAS_H as u32);
            rig.frame(FRAME);
            rig.app.test_canvas = None;
            let started = Instant::now();
            let taken = loop {
                let found = std::fs::read_dir(&tmp)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.extension().is_some_and(|e| e == "png"));
                if let Some(path) = found {
                    // The picture is written by a thread: wait until its size stops growing.
                    let mut last = 0;
                    loop {
                        std::thread::sleep(Duration::from_millis(150));
                        let now = std::fs::metadata(&path).map_or(0, |m| m.len());
                        if now > 0 && now == last {
                            break;
                        }
                        last = now;
                    }
                    break Some(path);
                }
                if started.elapsed() > Duration::from_secs(20) {
                    break None;
                }
                rig.frame(FRAME);
                std::thread::sleep(Duration::from_millis(50));
            };
            match taken {
                Some(path) => {
                    let to = out.join(format!("{tag}_{}_{id}.png", tier.name()));
                    std::fs::rename(&path, &to).expect("the picture moves");
                    println!("{}", to.display());
                }
                None => println!("NO PICTURE for {id} at {}", tier.name()),
            }
        }
    }
}

/// A sampler of this process's working set and private bytes (MiB, ten a second), taken by a PowerShell loop that this test starts
/// and ends: the numbers the task manager shows, which the allocator of the graphics card cannot say (`Get-Process` of itself would
/// stop the frames for the length of a command each time).
struct Sampler {
    /// Working set and private bytes now, then the largest of each since [`Sampler::reset`].
    seen: Arc<std::sync::Mutex<[u64; 4]>>,
    child: std::process::Child,
}

impl Sampler {
    fn start() -> Option<Self> {
        use std::io::BufRead;
        // The loop also empties this process's working set when the flag file is there (`Sampler::trim`): what is touched again
        // after that is the memory the game uses, the rest only stays because nothing took it back.
        let script = "Add-Type -Name W -Namespace N -MemberDefinition '[DllImport(\"psapi.dll\")] public static extern bool EmptyWorkingSet(IntPtr h);'; $p = Get-Process -Id PID; while ($true) { if (Test-Path 'FLAG') { Remove-Item 'FLAG'; [N.W]::EmptyWorkingSet($p.Handle) | Out-Null }; $p.Refresh(); '{0} {1}' -f [int]($p.WorkingSet64 / 1MB), [int]($p.PrivateMemorySize64 / 1MB); Start-Sleep -Milliseconds 100 }"
            .replace("PID", &std::process::id().to_string())
            .replace("FLAG", &Self::flag().display().to_string());
        let mut child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let out = child.stdout.take()?;
        let seen = Arc::new(std::sync::Mutex::new([0u64; 4]));
        let reader = Arc::clone(&seen);
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                let mut numbers = line
                    .split_whitespace()
                    .filter_map(|s| s.parse::<u64>().ok());
                let (Some(ws), Some(private)) = (numbers.next(), numbers.next()) else {
                    continue;
                };
                let mut seen = reader.lock().unwrap();
                seen[0] = ws;
                seen[1] = private;
                seen[2] = seen[2].max(ws);
                seen[3] = seen[3].max(private);
            }
        });
        let sampler = Self { seen, child };
        let until = Instant::now() + Duration::from_secs(20);
        while sampler.now().0 == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        Some(sampler)
    }

    fn flag() -> std::path::PathBuf {
        std::env::temp_dir().join("ss2_vram_trim.flag")
    }

    /// Have the working set emptied and wait until it is done.
    fn trim(&self) {
        let _ = std::fs::write(Self::flag(), b"1");
        let until = Instant::now() + Duration::from_secs(10);
        while Self::flag().exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(300));
    }

    /// Working set and private bytes now.
    fn now(&self) -> (u64, u64) {
        let seen = self.seen.lock().unwrap();
        (seen[0], seen[1])
    }

    /// The largest of each since the last reset; then the peaks start again from now.
    fn take_peak(&self) -> (u64, u64) {
        std::thread::sleep(Duration::from_millis(250));
        let mut seen = self.seen.lock().unwrap();
        let peak = (seen[2], seen[3]);
        seen[2] = seen[0];
        seen[3] = seen[1];
        peak
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What the CPU side of a level weighs by itself (`SS2_VRAM=parts`, T03-110): no window, no card and no sound, only what
/// [`Levels::load`] reads. Per level: the process's working set and private bytes before, while the level is held, and after
/// it is dropped (MiB); the level's textures (every mip level, as it holds them before they are sent), the other lists
/// of the scene by kind, and the raw `.wld`.
fn parts(dir: &std::path::Path) {
    let only: Option<Vec<String>> = std::env::var("SS2_VRAM_LEVELS")
        .ok()
        .map(|v| v.split(',').map(str::to_owned).collect());
    let Some(sampler) = Sampler::start() else {
        eprintln!("SKIPPED (no PowerShell)");
        return;
    };
    let levels = Levels::new(Some(GameData::open(dir).unwrap()));
    let ids: Vec<String> = levels
        .entries()
        .into_iter()
        .map(|e| e.id)
        .filter(|id| id != crate::play::TEST_ROOM_ID)
        .filter(|id| only.as_ref().is_none_or(|o| o.contains(id)))
        .collect();
    println!(
        "level,before_ws,before_private,held_ws,held_private,after_ws,after_private,textures,lightmaps,meshes,skinned,animations,collision,crumbs,wld"
    );
    let m = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    for id in &ids {
        std::thread::sleep(Duration::from_millis(400));
        let (bws, bp) = sampler.now();
        let _ = sampler.take_peak();
        let Ok(level) = levels.load(id, &mut |_| {}) else {
            println!("{id},failed");
            continue;
        };
        let textures: usize = level
            .textures
            .iter()
            .flat_map(|t| &t.mips)
            .map(Vec::len)
            .sum();
        let s = level.scene.memory();
        let wld = level.wld_bytes.len();
        std::thread::sleep(Duration::from_millis(400));
        let (hws, hp) = sampler.now();
        drop(level);
        std::thread::sleep(Duration::from_millis(400));
        let (aws, ap) = sampler.now();
        println!(
            "{id},{bws},{bp},{hws},{hp},{aws},{ap},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1}",
            m(textures),
            m(s.lightmaps),
            m(s.meshes),
            m(s.skinned_meshes),
            m(s.animations),
            m(s.collision),
            m(s.crumbs),
            m(wld)
        );
    }
}

/// The main memory of the process level by level (`SS2_VRAM=memory`, T03-110): what it holds in the menu, the most while a level
/// loads, when it has settled, the most in play (and in a fight with `SS2_VRAM_FIGHT=1`), and how it moves over level changes.
fn memory(dir: &std::path::Path) {
    let only: Option<Vec<String>> = std::env::var("SS2_VRAM_LEVELS")
        .ok()
        .map(|v| v.split(',').map(str::to_owned).collect());
    let seconds: f64 = env_or("SS2_VRAM_SECONDS", 4.0);
    let fight = std::env::var("SS2_VRAM_FIGHT").is_ok_and(|v| v == "1");
    let changes: usize = env_or("SS2_VRAM_CHANGES", 0);
    let Some(sampler) = Sampler::start() else {
        eprintln!("SKIPPED (no PowerShell)");
        return;
    };
    for tier in tiers_from_env() {
        for size in sizes_from_env().into_iter().take(1) {
            wait_for_the_card();
            let Some(mut rig) = Rig::new(dir, tier, size) else {
                return;
            };
            let ids: Vec<String> = rig
                .app
                .levels
                .entries()
                .into_iter()
                .map(|e| e.id)
                .filter(|id| id != crate::play::TEST_ROOM_ID)
                .filter(|id| only.as_ref().is_none_or(|o| o.contains(id)))
                .collect();
            for _ in 0..30 {
                rig.frame(Duration::from_millis(16));
            }
            std::thread::sleep(Duration::from_millis(500));
            let (ws, private) = sampler.now();
            println!(
                "== {} {}x{}: {} levels; the menu: {ws} MiB working set, {private} MiB private",
                tier.name(),
                size.0,
                size.1,
                ids.len()
            );
            println!(
                "level,tier,before_ws,before_private,load_peak_ws,load_peak_private,settled_ws,settled_private,play_peak_ws,play_peak_private,fight_peak_ws,fight_peak_private,load_ms,gpu_mib,read_peak_ws,read_done_ws,upload_peak_ws,active_ws,active_private,sound_mib,images_mib"
            );
            let _ = sampler.take_peak();
            let mut walk: Vec<String> = ids.clone();
            for i in 0..changes {
                let id = ids[i % ids.len().min(10)].clone();
                walk.push(id);
            }
            for (n, id) in walk.iter().enumerate() {
                wait_for_the_card();
                let (before_ws, before_private) = sampler.now();
                let (phases, took) = rig.enter_phases(&sampler, id);
                let load = (
                    phases.read_peak.0.max(phases.upload_peak.0),
                    phases.read_peak.1.max(phases.upload_peak.1),
                );
                rig.app.dev.run("sv_cheats 1");
                rig.app.dev.run("give all");
                rig.app.dev.run("god");
                for _ in 0..30 {
                    rig.frame(Duration::from_millis(16));
                }
                std::thread::sleep(Duration::from_millis(300));
                let settled = sampler.now();
                let _ = sampler.take_peak();
                for f in 0..(seconds * 60.0) as u32 {
                    if f % 30 == 0 {
                        rig.click(f % 60 < 30);
                    }
                    rig.frame(Duration::from_nanos(16_666_667));
                }
                let play = sampler.take_peak();
                // The memory the game keeps in use: empty the working set, play two more seconds, and see what came back.
                let trimming = std::env::var("SS2_VRAM_TRIM").is_ok_and(|v| v == "1");
                if trimming {
                    sampler.trim();
                }
                let _ = sampler.take_peak();
                for f in 0..120u32 {
                    if f % 30 == 0 {
                        rig.click(f % 60 < 30);
                    }
                    rig.frame(Duration::from_nanos(16_666_667));
                }
                let active = sampler.take_peak();
                // T03-138: what the system's low-memory warning gives back in this level, with the working set and the private
                // bytes before and after it (the sound and the interface pictures are what the app holds and does not give back).
                if std::env::var("SS2_VRAM_LOWMEM").is_ok_and(|v| v == "1") {
                    let (before_ws, before_private) = sampler.now();
                    let before_gpu = rig.gpu();
                    rig.app.low_memory = Default::default();
                    rig.app.event(ss2_platform_api::PlatformEvent::Lifecycle(
                        ss2_platform_api::LifecycleEvent::LowMemory,
                    ));
                    for _ in 0..30 {
                        rig.frame(Duration::from_millis(16));
                    }
                    std::thread::sleep(Duration::from_millis(300));
                    let (after_ws, after_private) = sampler.now();
                    let after_gpu = rig.gpu();
                    let given = rig.app.low_memory.given.unwrap_or_default();
                    println!(
                        "low memory in {id}: gave back {:.2} MiB (loading pictures {:.2}); working set {before_ws} -> {after_ws} MiB, private {before_private} -> {after_private} MiB; card allocated {:.1} -> {:.1} MiB, reserved {:.1} -> {:.1} MiB; sounds {:.1} MiB kept",
                        mib(given.total()),
                        mib(given.loading_pictures),
                        mib(before_gpu.as_ref().map_or(0, |m| m.allocated_bytes)),
                        mib(after_gpu.as_ref().map_or(0, |m| m.allocated_bytes)),
                        mib(before_gpu.as_ref().map_or(0, |m| m.reserved_bytes)),
                        mib(after_gpu.as_ref().map_or(0, |m| m.reserved_bytes)),
                        mib(rig.app.sound.decoded_bytes()),
                    );
                }
                let mut fought = (0, 0);
                if fight && n < ids.len() {
                    let names = match &rig.app.phase {
                        Some(Phase::Playing(p)) => p.session.gameplay().cheat_spawn_names(),
                        _ => Vec::new(),
                    };
                    for name in names.iter().take(6) {
                        rig.app.dev.run(&format!("spawn {name} 8"));
                        for _ in 0..10 {
                            rig.frame(Duration::from_millis(16));
                        }
                    }
                    for f in 0..8 * 60 {
                        if f % 30 == 0 {
                            rig.click(f % 60 < 30);
                        }
                        rig.frame(Duration::from_nanos(16_666_667));
                    }
                    fought = sampler.take_peak();
                }
                let gpu = rig.gpu().map_or(0, |m| m.allocated_bytes);
                println!(
                    "{id},{},{before_ws},{before_private},{},{},{},{},{},{},{},{},{},{:.1},{},{},{},{},{},{:.1},{:.1}",
                    tier.name(),
                    load.0,
                    load.1,
                    settled.0,
                    settled.1,
                    play.0,
                    play.1,
                    fought.0,
                    fought.1,
                    took.as_millis(),
                    mib(gpu),
                    phases.read_peak.0,
                    phases.read_done.0,
                    phases.upload_peak.0,
                    active.0,
                    active.1,
                    mib(rig.app.sound.decoded_bytes()),
                    mib(rig
                        .app
                        .renderer
                        .as_ref()
                        .map_or(0, |r| r.image_pixel_bytes()))
                );
            }
            rig.app.leave_game();
            for _ in 0..60 {
                rig.frame(Duration::from_millis(16));
            }
            std::thread::sleep(Duration::from_millis(500));
            let (ws, private) = sampler.now();
            println!(
                "after the last level, in the menu again: {ws} MiB working set, {private} MiB private"
            );
        }
    }
}
