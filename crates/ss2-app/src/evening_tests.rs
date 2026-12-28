//! A whole evening of play, in minutes (roadmap T03-108): what grows, slows or runs out when one run of the program plays level
//! after level for hours. A measurement, run by name; it does nothing unless asked, needs the game data and a GPU, opens no window and
//! plays no level for a player: it drives the app frame by frame at a sped-up clock.
//!
//! ```text
//! SS2_DATA_DIR=... SS2_EVENING=hour   cargo test --release -p ss2-app --lib evening -- --ignored --nocapture
//! SS2_DATA_DIR=... SS2_EVENING=levels cargo test --release -p ss2-app --lib evening -- --ignored --nocapture
//! SS2_DATA_DIR=... SS2_EVENING=again  cargo test --release -p ss2-app --lib evening -- --ignored --nocapture
//! ```
//!
//! * `hour`: one level for `SS2_EVENING_MINUTES` (60) minutes of game time at steps of `SS2_EVENING_STEP_MS` (100) milliseconds, with
//!   waves of enemies, shooting, deaths and respawns, a quick save now and then and (when the lives run out) the level started again.
//!   Every `SS2_EVENING_EVERY` (5) minutes of game time it prints the memory of the process and of the GPU, the time a frame took and
//!   what the level keeps: the length of every list ([`ss2_game::PlaySession::sizes`]), and at the end which of them grew.
//!   `SS2_EVENING_LEVEL` names the level (`1_2_approachingvillage`).
//! * `levels`: every level of the install, one after another through the loading screen, `SS2_EVENING_ROUNDS` (2) rounds, with
//!   `SS2_EVENING_SECONDS` (20) seconds of play in each, and the memory after each.
//! * `again`: one level `SS2_EVENING_TIMES` (20) times over by each way of starting it again: "Restart Level", a quick load, and
//!   the main menu and back, with the memory after each.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ss2_game::triggers::GameEvent;
use ss2_platform_api::{FrameInfo, ScriptStep, run_script};

use super::*;
use crate::level_session::GameData;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The working set and the private bytes of this process, MiB, and its threads and handles.
fn memory() -> (u64, u64, u64, u64) {
    let ask = format!(
        "$p = Get-Process -Id {}; '{{0:F0}} {{1:F0}} {{2}} {{3}}' -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB), $p.Threads.Count, $p.HandleCount",
        std::process::id()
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

struct Rig {
    app: App,
    index: u64,
    step: Duration,
}

impl Rig {
    fn new(dir: &std::path::Path, saves: &std::path::Path) -> Option<Self> {
        let vfs = Arc::new(ss2_vfs::mount_install(dir).expect("the install mounts"));
        let game = GameData::from_vfs(vfs.clone()).unwrap();
        let mut app = App::new(
            Settings::for_platform(ss2_core::settings::PlatformClass::current()),
            None,
            None,
            None,
            Levels::new(Some(game)),
        );
        app.sound = AppAudio::new(crate::audio_out::start_headless(Some(vfs)));
        let Ok(renderer) = ss2_render::Renderer::new_offscreen((64, 64)) else {
            eprintln!("SKIPPED (no GPU adapter)");
            return None;
        };
        app.renderer = Some(renderer);
        app.stats = Some(FrameStats::new());
        std::fs::create_dir_all(saves).unwrap();
        app.save_dir = Some(saves.to_path_buf());
        Some(Self {
            app,
            index: 0,
            step: Duration::from_millis(env_or("SS2_EVENING_STEP_MS", 100)),
        })
    }

    /// One frame of `delta`.
    fn frame(&mut self, delta: Duration) {
        self.index += 1;
        self.app.frame(&FrameInfo {
            index: self.index,
            delta,
        });
    }

    /// Frames at the loading pace until a level is being played; the time it took.
    fn wait_playing(&mut self) -> Duration {
        let at = Instant::now();
        while !self.app.is_playing() || self.app.entering() {
            assert!(
                at.elapsed() < Duration::from_secs(180),
                "a level never loaded"
            );
            self.frame(Duration::from_millis(16));
            std::thread::sleep(Duration::from_millis(2));
        }
        at.elapsed()
    }

    fn playing(&self) -> Option<&Playing> {
        match &self.app.phase {
            Some(Phase::Playing(p)) => Some(p),
            _ => None,
        }
    }

    fn playing_mut(&mut self) -> Option<&mut Playing> {
        match &mut self.app.phase {
            Some(Phase::Playing(p)) => Some(p),
            _ => None,
        }
    }

    /// The level that is entered: the cheats on, every weapon.
    fn arm(&mut self, god: bool) {
        self.app.dev.run("sv_cheats 1");
        self.app.dev.run("give all");
        if god {
            self.app.dev.run("god");
        }
        self.frame(Duration::from_millis(16));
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

    /// Press or release the key or button of the action `name`.
    fn hold(&mut self, action: &str, pressed: bool) {
        use ss2_platform_api::Binding;
        let binding = self
            .app
            .controls
            .keys()
            .bindings(action)
            .iter()
            .find_map(|b| match b {
                Binding::Key(key) => Some(InputEvent::Key {
                    key: *key,
                    pressed,
                    repeat: false,
                }),
                Binding::Mouse(button) => Some(InputEvent::MouseButton {
                    button: *button,
                    pressed,
                }),
                _ => None,
            });
        if let Some(event) = binding {
            run_script(&mut self.app, [event.into()]);
        }
    }

    /// The lists of the played level and of the app and the sound system, by name.
    fn sizes(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        if let Some(p) = self.playing() {
            out.extend(
                p.session
                    .sizes()
                    .into_iter()
                    .map(|(n, v)| (n.to_owned(), v)),
            );
            out.push((
                "particles".into(),
                p.particles
                    .as_ref()
                    .map_or(0, LevelParticles::live_particles),
            ));
            out.push(("debris pieces".into(), p.debris.pieces().len()));
        }
        if let Some(audio) = self.app.sound.audio() {
            out.extend(audio.sizes().into_iter().map(|(n, v)| (n.to_owned(), v)));
        }
        out
    }

    /// What the GPU memory holds, by label: the label, how many, their bytes.
    fn gpu_labels(&self) -> Vec<(String, usize, u64)> {
        self.app
            .renderer
            .as_ref()
            .and_then(ss2_render::Renderer::gpu_memory)
            .map_or_else(Vec::new, |m| m.by_label)
    }

    fn gpu(&self) -> (usize, u64, u64) {
        self.app
            .renderer
            .as_ref()
            .and_then(ss2_render::Renderer::gpu_memory)
            .map_or((0, 0, 0), |m| {
                (m.allocations, m.allocated_bytes, m.reserved_bytes)
            })
    }
}

/// A xorshift: the same walk for the same level.
struct Walk(u64);

impl Walk {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

const MIB: f64 = 1024.0 * 1024.0;

/// A line of memory: process working set and private MiB, then the GPU's allocations and MiB (used, reserved).
fn memory_line(rig: &Rig) -> String {
    let (ws, private, threads, handles) = memory();
    let (n, used, reserved) = rig.gpu();
    format!(
        "ws {ws} MiB, private {private} MiB, {threads} threads {handles} handles, gpu {n} allocations {:.1} MiB used {:.1} MiB reserved",
        used as f64 / MIB,
        reserved as f64 / MIB
    )
}

fn hour(dir: &std::path::Path) {
    let level =
        std::env::var("SS2_EVENING_LEVEL").unwrap_or_else(|_| "1_2_approachingvillage".into());
    let minutes: f64 = env_or("SS2_EVENING_MINUTES", 60.0);
    let every: f64 = env_or("SS2_EVENING_EVERY", 5.0);
    let saves = std::env::temp_dir().join("ss2-evening-saves");
    let Some(mut rig) = Rig::new(dir, &saves) else {
        return;
    };
    rig.app.start_level = Some(level.clone());
    let loaded = rig.wait_playing();
    rig.arm(false);
    println!(
        "== {level}: loaded in {} ms; {}",
        loaded.as_millis(),
        memory_line(&rig)
    );
    let step = rig.step;
    let mut seconds = 0.0_f64;
    let mut next_sample = 0.0_f64;
    let mut frame_ms: Vec<f64> = Vec::new();
    let mut samples: Vec<(f64, Vec<(String, usize)>)> = Vec::new();
    let (mut deaths, mut restarts, mut waves, mut killed) = (0u32, 0u32, 0u32, 0usize);
    let mut next_wave = 0.0_f64;
    let mut next_death = 150.0_f64;
    let mut next_kill = 15.0_f64;
    let mut next_save = 240.0_f64;
    let mut walk = Walk(0x9E37_79B9_7F4A_7C15 | 1);
    let mut turn = (0.0_f32, 0.0_f32);
    let mut next_move = 0.0_f64;
    let mut weapon = 1u16;
    let wall = Instant::now();
    // What the GPU holds a quarter of the way in, when what the level brings has been seen: the rest of the run is compared to it.
    let mut labels_first: Option<Vec<(String, usize, u64)>> = None;
    while seconds < minutes * 60.0 {
        if labels_first.is_none() && seconds >= minutes * 15.0 {
            labels_first = Some(rig.gpu_labels());
        }
        if seconds >= next_sample {
            let size = rig
                .app
                .write_save("sample.ss2save", "")
                .ok()
                .inspect(|()| crate::save_writer::flush())
                .and_then(|()| std::fs::metadata(saves.join("sample.ss2save")).ok())
                .map_or(0, |m| m.len());
            let (mean, worst) = if frame_ms.is_empty() {
                (0.0, 0.0)
            } else {
                (
                    frame_ms.iter().sum::<f64>() / frame_ms.len() as f64,
                    frame_ms.iter().copied().fold(0.0, f64::max),
                )
            };
            let sizes = rig.sizes();
            let get = |n: &str| sizes.iter().find(|(k, _)| k == n).map_or(0, |(_, v)| *v);
            println!(
                "t {:>5.1} min  wall {:>4.0} s  frame {mean:.2} ms (worst {worst:.1})  save {} KiB  {}  | entities {} puppets {} corpses {} \
                 projectiles {} particles {} debris {} threads {} voices {} | waves {waves} killed {killed} deaths {deaths} restarts {restarts}",
                seconds / 60.0,
                wall.elapsed().as_secs_f64(),
                size / 1024,
                memory_line(&rig),
                get("entities"),
                get("puppets"),
                get("corpses"),
                get("projectiles"),
                get("particles"),
                get("debris pieces"),
                get("macro threads"),
                get("audio voices (engine)"),
            );
            samples.push((seconds / 60.0, sizes));
            frame_ms.clear();
            next_sample += every * 60.0;
        }
        // The game's own end of a game (no lives left): the level starts again, as the menu would.
        if rig.playing().is_some_and(|p| p.session.game_over()) {
            rig.app.restart_level();
            rig.wait_playing();
            rig.arm(false);
            restarts += 1;
            continue;
        }
        if seconds >= next_wave {
            next_wave += 20.0;
            waves += 1;
            if let Some(p) = rig.playing_mut() {
                let gameplay = p.session.gameplay_mut();
                for target in gameplay.spawner_ids().collect::<Vec<_>>() {
                    gameplay.send_event_after(
                        GameEvent::Trigger {
                            target,
                            source: None,
                        },
                        0.0,
                    );
                }
                let names = p.session.gameplay().cheat_spawn_names();
                if let Some(name) = names.get(waves as usize % names.len().max(1)) {
                    let _ = p.session.cheat_spawn(name, 6);
                }
            }
            rig.app.dev.run("give all");
        }
        if seconds >= next_kill {
            next_kill += 20.0;
            if let Some(p) = rig.playing_mut() {
                killed += p.session.cheat_kill_all();
            }
        }
        if seconds >= next_death {
            next_death += 150.0;
            if let Some(p) = rig.playing_mut()
                && p.session.vitals().is_alive()
            {
                p.session.hurt_by_world(1.0e6);
                deaths += 1;
            }
        }
        if seconds >= next_save {
            next_save += 240.0;
            rig.app.quick_save();
        }
        // The player walks, turns, uses, throws and fires at random, as the campaign sweep does.
        if seconds >= next_move {
            next_move = seconds + 0.25 + walk.below(8) as f64 * 0.2;
            turn = (walk.below(41) as f32 - 20.0, walk.below(11) as f32 - 5.0);
            let moves = [
                crate::controls::MOVE_FORWARD,
                crate::controls::MOVE_BACKWARD,
                crate::controls::MOVE_LEFT,
                crate::controls::MOVE_RIGHT,
                crate::controls::JUMP,
                crate::controls::CROUCH,
                crate::controls::FIRE,
                crate::controls::ALT_FIRE,
            ];
            for (i, action) in moves.into_iter().enumerate() {
                let on = match i {
                    0 => !walk.one_in(3),
                    1..=3 => walk.one_in(5),
                    4 | 5 => walk.one_in(6),
                    6 => !walk.one_in(3),
                    _ => walk.one_in(8),
                };
                rig.hold(action, on);
            }
            for action in [crate::controls::USE, crate::controls::GRENADE] {
                if walk.one_in(4) {
                    rig.hold(action, true);
                    rig.hold(action, false);
                }
            }
            if walk.one_in(6) {
                weapon = weapon % 16 + 1;
                rig.app.request_weapon_switch(SwitchRequest::Index(weapon));
            }
        }
        run_script(
            &mut rig.app,
            [InputEvent::MouseMotion {
                dx: turn.0,
                dy: turn.1,
            }
            .into()],
        );
        let at = Instant::now();
        rig.frame(step);
        frame_ms.push(at.elapsed().as_secs_f64() * 1e3);
        seconds += step.as_secs_f64();
    }
    println!(
        "== {level}: {:.0} minutes played in {:.0} s; {} waves, {killed} killed, {deaths} deaths, {restarts} restarts",
        seconds / 60.0,
        wall.elapsed().as_secs_f64(),
        waves
    );
    // What grew: a list whose last length is over its first, with every sample.
    let names: Vec<String> = samples
        .iter()
        .flat_map(|(_, s)| s.iter().map(|(n, _)| n.clone()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut still = 0;
    for name in names {
        let row: Vec<usize> = samples
            .iter()
            .map(|(_, s)| s.iter().find(|(k, _)| *k == name).map_or(0, |(_, v)| *v))
            .collect();
        let grew = row.last() > row.first()
            && row.windows(2).filter(|w| w[1] > w[0]).count() >= row.len() / 2;
        if grew || row.iter().any(|v| *v != row[0]) && std::env::var_os("SS2_EVENING_ALL").is_some()
        {
            println!("  {}{name}: {row:?}", if grew { "GREW " } else { "     " });
        } else {
            still += 1;
        }
    }
    println!("  {still} lists did not grow");
    // The GPU allocations that came to be during the run, by label (first against last).
    let first: BTreeMap<String, (usize, u64)> = labels_first
        .unwrap_or_default()
        .into_iter()
        .map(|(l, n, b)| (l, (n, b)))
        .collect();
    let mut gained: Vec<(String, usize, u64)> = rig
        .gpu_labels()
        .into_iter()
        .filter_map(|(l, n, b)| {
            let before = first.get(&l).copied().unwrap_or((0, 0));
            (n > before.0).then(|| (l, n - before.0, b.saturating_sub(before.1)))
        })
        .collect();
    gained.sort_by_key(|g| std::cmp::Reverse(g.1));
    for (label, n, bytes) in gained.iter().take(12) {
        println!("  GPU GREW {label}: +{n} allocations, +{bytes} bytes");
    }
    let _ = std::fs::remove_dir_all(&saves);
}

fn levels(dir: &std::path::Path) {
    let rounds: u32 = env_or("SS2_EVENING_ROUNDS", 2);
    let seconds: f64 = env_or("SS2_EVENING_SECONDS", 20.0);
    let only: Option<Vec<String>> = std::env::var("SS2_EVENING_LEVELS")
        .ok()
        .map(|v| v.split(',').map(str::to_owned).collect());
    let saves = std::env::temp_dir().join("ss2-evening-saves");
    let Some(mut rig) = Rig::new(dir, &saves) else {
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
    println!(
        "== {} levels, {rounds} rounds, {seconds} s of play each",
        ids.len()
    );
    println!("start: {}", memory_line(&rig));
    let step = Duration::from_millis(50);
    for round in 1..=rounds {
        for id in &ids {
            if rig.playing().is_none() {
                rig.app.start_level = Some(id.clone());
            } else {
                rig.app.start_loading(id);
            }
            let loaded = rig.wait_playing();
            rig.arm(true);
            let mut played = 0.0;
            while played < seconds {
                rig.click(played % 1.0 < 0.5);
                rig.frame(step);
                played += step.as_secs_f64();
            }
            println!(
                "round {round} {id:<34} load {:>5} ms  {}",
                loaded.as_millis(),
                memory_line(&rig)
            );
        }
    }
    let _ = std::fs::remove_dir_all(&saves);
}

fn again(dir: &std::path::Path) {
    let level =
        std::env::var("SS2_EVENING_LEVEL").unwrap_or_else(|_| "1_2_approachingvillage".into());
    let times: u32 = env_or("SS2_EVENING_TIMES", 20);
    let saves = std::env::temp_dir().join("ss2-evening-saves");
    let Some(mut rig) = Rig::new(dir, &saves) else {
        return;
    };
    rig.app.start_level = Some(level.clone());
    rig.wait_playing();
    rig.arm(true);
    let play = |rig: &mut Rig| {
        for i in 0..200 {
            rig.click(i % 20 < 10);
            rig.frame(Duration::from_millis(50));
        }
    };
    play(&mut rig);
    println!(
        "== {level} {times} times over; start: {}",
        memory_line(&rig)
    );
    for way in ["restart", "quick load", "main menu and back"] {
        for n in 1..=times {
            match way {
                "restart" => rig.app.restart_level(),
                "quick load" => {
                    rig.app.quick_save();
                    crate::save_writer::flush();
                    rig.app.quick_load();
                }
                _ => {
                    rig.app.leave_game();
                    rig.app.start_level = Some(level.clone());
                }
            }
            rig.wait_playing();
            rig.arm(true);
            play(&mut rig);
            println!("{way:<20} {n:>3}: {}", memory_line(&rig));
        }
    }
    let _ = std::fs::remove_dir_all(&saves);
}

#[test]
#[ignore = "a measurement, run by name"]
fn evening() {
    let Ok(mode) = std::env::var("SS2_EVENING") else {
        return;
    };
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    match mode.as_str() {
        "hour" => hour(&dir),
        "levels" => levels(&dir),
        "again" => again(&dir),
        other => panic!("SS2_EVENING is hour, levels or again, not {other}"),
    }
}

/// Which lists changed between two samples: for the report of a run that is compared with an earlier one.
#[allow(dead_code)]
fn changed(a: &[(String, usize)], b: &[(String, usize)]) -> BTreeMap<String, (usize, usize)> {
    let before: BTreeMap<&str, usize> = a.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    b.iter()
        .filter_map(|(k, v)| {
            let was = before.get(k.as_str()).copied().unwrap_or(0);
            (was != *v).then(|| (k.clone(), (was, *v)))
        })
        .collect()
}
