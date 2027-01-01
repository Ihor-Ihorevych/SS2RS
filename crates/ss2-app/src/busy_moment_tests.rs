//! What the processor pays for the busiest moment of every chapter of the campaign (roadmap T03-104): a measurement,
//! run by name on an optimised build, with a renderer and the headless audio device but no window. `docs/PROFILING.md`
//! says how to start it, what its variables are, and what it found.
//!
//! For each chapter the level is entered as the app enters it. The enemies are the level's own: of the chapter's
//! spawners those that stand closest together are started at once, until they may have sixty alive between them
//! (`SS2_BUSY_ENEMIES`), and each keeps its group alive. The player, who cannot be hurt, is put in their midst, and once
//! nobody new comes he fires the minigun and then the rocket launcher at the nearest one for five seconds. Every frame
//! lets a sixtieth of a second pass, so two runs of a build play the same moment, frame by frame: the times of a frame
//! can be compared between runs and builds, and the digests tell whether the same things happened.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ss2_audio::{AudioEngine, EngineConfig, NullDevice};
use ss2_core::math::Vec3;
use ss2_game::entities::Alignment;
use ss2_platform_api::{FrameInfo, ScriptStep, run_script};
use ss2_render::made::Made;
use ss2_sim::EntityId;

use super::*;
use crate::frame_reads::FrameReads;
use crate::level_session::GameData;

/// Everything a level does for the first time (T03-109).
#[path = "first_use_tests.rs"]
mod first_use;

const DT: Duration = Duration::from_nanos(16_666_667);
/// The picture: what is drawn does not depend on it, how detailed a model is does.
const SIZE: (u32, u32) = (1280, 720);
const SOUND_RATE: u32 = 48_000;
const MINIGUN: u16 = 5;
const ROCKETS: u16 = 6;
/// The evil limit type of a spawner.
const EVIL: i32 = 3;
/// Files read in a frame of play that take this long are told by name: a hitch the loading screen could have had.
const TOLD_READ: Duration = Duration::from_micros(500);
/// Frames until the level's scripts have begun.
const BOOT: usize = 60;
/// The most frames the enemies are waited for, and the frames after which nobody new means that all are there.
const FILL: usize = 900;
const QUIET: usize = 150;

fn number(key: &str, or: usize) -> usize {
    let given = std::env::var(key).ok();
    given.and_then(|v| v.parse().ok()).unwrap_or(or)
}

/// FNV-1a: tells whether two runs did the same, no more.
struct Digest(u64);

impl Digest {
    const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn vec(&mut self, v: Vec3) {
        for c in v.to_array() {
            self.bytes(&c.to_bits().to_le_bytes());
        }
    }
}

/// The work of one frame beside its times.
#[derive(Clone, Copy, Default)]
struct Work {
    digest: u64,
    /// Of the sounds asked for.
    heard: u64,
    enemies: usize,
    with_foe: usize,
    corpses: usize,
    shots: usize,
    pieces: usize,
    particles: usize,
    voices: usize,
    /// Files opened or read from the archives.
    reads: usize,
    /// Textures, meshes, large buffers, pipelines and shaders made for the graphics card.
    made: usize,
}

const WORK: [&str; 9] = [
    "enemies",
    "with a foe",
    "corpses",
    "shots",
    "pieces",
    "particles",
    "voices",
    "reads",
    "made",
];

impl Work {
    fn counts(&self) -> [usize; 9] {
        [
            self.enemies,
            self.with_foe,
            self.corpses,
            self.shots,
            self.pieces,
            self.particles,
            self.voices,
            self.reads,
            self.made,
        ]
    }
}

struct Frame {
    whole: Duration,
    laps: Vec<(&'static str, Duration)>,
    work: Work,
    reads: FrameReads,
    made: Made,
}

/// One frame of play, on its own in a profiler's view.
#[inline(never)]
fn measured_frame(app: &mut App, index: u64) -> Duration {
    let at = Instant::now();
    let _ = app.frame(&FrameInfo { index, delta: DT });
    at.elapsed()
}

struct Bench {
    app: App,
    /// Plays a sixtieth of a second of sound each frame, however long the frame takes.
    ears: NullDevice,
    index: u64,
    enemies: usize,
    seconds: usize,
    out: Option<PathBuf>,
    /// The cutscenes are watched, not skipped.
    scenes: bool,
}

impl Bench {
    fn new(dir: &std::path::Path) -> Option<Self> {
        let vfs = Arc::new(ss2_vfs::mount_install(dir).expect("the install mounts"));
        let game = GameData::from_vfs(vfs.clone()).unwrap();
        let mut app = App::new(
            Settings::for_platform(ss2_core::settings::PlatformClass::current()),
            None,
            None,
            None,
            Levels::new(Some(game)),
        );
        let ears = NullDevice::manual(SOUND_RATE);
        let engine = AudioEngine::start_null(EngineConfig::default(), &ears).expect("a mixer");
        let mut audio = crate::audio_out::game_audio(engine, Some(vfs));
        audio.set_journal(true);
        app.sound = AppAudio::new(Some(audio));
        let Ok(mut renderer) = ss2_render::Renderer::new_offscreen(SIZE) else {
            eprintln!("SKIPPED (no GPU adapter)");
            return None;
        };
        renderer.set_offscreen_frames(true);
        if let Some(quality) = crate::level_session::asked_quality("SS2_BUSY_QUALITY", &renderer)
            && let Some(vfs) = app.levels.vfs()
        {
            crate::level_session::apply_shot_quality(&mut renderer, &quality, vfs);
            app.quality = quality;
        }
        app.renderer = Some(renderer);
        app.stats = Some(FrameStats::new());
        // It follows the graphics card's times, which differ from run to run.
        app.quality.dynamic_resolution = false;
        Some(Self {
            app,
            ears,
            index: 0,
            enemies: number("SS2_BUSY_ENEMIES", 60),
            seconds: number("SS2_BUSY_SECONDS", 5),
            out: std::env::var_os("SS2_BUSY_OUT").map(PathBuf::from),
            scenes: false,
        })
    }

    fn playing(&mut self) -> Option<&mut Playing> {
        match &mut self.app.phase {
            Some(Phase::Playing(p)) => Some(p),
            _ => None,
        }
    }

    /// Enter `level` at `chapter`, or at its first; its chapters after that one.
    fn enter(&mut self, level: &str, chapter: Option<&str>) -> Vec<String> {
        self.app.start_level = Some(level.to_owned());
        self.app.start_chapter = chapter.map(str::to_owned);
        let until = Instant::now() + Duration::from_secs(120);
        loop {
            // The world must not run while it loads: that takes as long as it takes.
            self.index += 1;
            let _ = self.app.frame(&FrameInfo {
                index: self.index,
                delta: Duration::ZERO,
            });
            if self.app.start_level.is_none()
                && self.app.is_playing()
                && !self.app.entering()
                && self.app.covered == 0
            {
                break;
            }
            assert!(Instant::now() < until, "{level} never loaded");
            std::thread::sleep(Duration::from_millis(2));
        }
        // The clocks of the pictures begin with the level.
        self.app.clock = Duration::ZERO;
        self.app.dev.run("sv_cheats 1");
        self.app.dev.run("god");
        let g = self.playing().expect("playing").session.gameplay();
        let named = |id: EntityId| g.entity_name(id).map(str::to_owned);
        g.chapter_chain()
            .into_iter()
            .skip(1)
            .filter_map(named)
            .collect()
    }

    /// One frame; `None` once the level is left.
    fn frame(&mut self) -> Option<Frame> {
        // No cutscene stands between the player and the fight.
        let watched = self.scenes;
        if !watched
            && self
                .playing()?
                .session
                .gameplay()
                .current_camera()
                .is_some()
        {
            self.app.skip_cutscene();
        }
        self.index += 1;
        self.ears.consume(SOUND_RATE as usize / 60);
        let whole = measured_frame(&mut self.app, self.index);
        let stats = self.app.stats.as_mut()?;
        let laps = std::mem::take(&mut stats.laps);
        let reads = std::mem::take(&mut stats.last_reads);
        let made = std::mem::take(&mut stats.last_made);
        if self.app.is_playing() && reads.total >= TOLD_READ {
            let (longest, file) = &reads.longest;
            println!(
                "READ {} files in play, {:.1} ms, the longest {:.1} ms: {file}",
                reads.count,
                reads.total.as_secs_f64() * 1e3,
                longest.as_secs_f64() * 1e3
            );
        }
        // The graphics card is not measured, and is not left behind either.
        self.app.renderer.as_ref()?.finish_gpu_work();
        let audio = self.app.sound.game_audio()?;
        let voices = audio.sounding().len();
        let mut heard = Digest::new();
        for asked in audio.take_journal() {
            heard.bytes(format!("{} {:?}", asked.path, asked.params).as_bytes());
        }
        if self.app.level_end.is_some() {
            return None;
        }
        let playing = self.playing()?;
        let session = &playing.session;
        let mut digest = Digest::new();
        let mut work = Work {
            corpses: session.gameplay().corpses().count(),
            pieces: playing.debris.pieces().len(),
            particles: playing.particles.as_ref().map_or(0, |p| p.live_particles()),
            voices,
            heard: heard.0,
            reads: reads.count as usize,
            made: made.count() as usize,
            ..Work::default()
        };
        for p in session.gameplay().alive_puppets() {
            digest.bytes(&p.entity.to_u64().to_le_bytes());
            digest.vec(p.position);
            digest.bytes(&p.health.to_bits().to_le_bytes());
            if p.alignment == Alignment::Evil {
                work.enemies += 1;
                work.with_foe += usize::from(p.blackboard.foe.is_some());
            }
        }
        for view in session.projectiles().views() {
            digest.vec(view.position);
            work.shots += 1;
        }
        digest.vec(session.feet());
        for piece in playing.debris.pieces() {
            digest.vec(piece.position);
        }
        digest.bytes(&work.particles.to_le_bytes());
        work.digest = digest.0;
        Some(Frame {
            whole,
            laps,
            work,
            reads,
            made,
        })
    }

    /// The spawners of the current chapter that are started, and the middle of their places.
    fn choose(&mut self) -> (Vec<EntityId>, Option<Vec3>) {
        let most = self.enemies;
        let g = self.playing().expect("playing").session.gameplay();
        let current = g.current_chapter();
        let all: Vec<_> = g
            .spawner_infos()
            .into_iter()
            .filter(|s| s.limit_type == EVIL)
            .collect();
        // One that names no chapter belongs to the chapter it stands nearest to.
        let chapters: Vec<(EntityId, Vec3)> = g
            .chapter_chain()
            .into_iter()
            .filter_map(|c| Some((c, g.chapter_position(c)?)))
            .collect();
        let of = |s: &ss2_game::entities::SpawnerInfo| {
            s.chapter.or_else(|| {
                let far = |at: &Vec3| at.distance(s.position);
                chapters
                    .iter()
                    .min_by(|a, b| far(&a.1).total_cmp(&far(&b.1)))
                    .map(|c| c.0)
            })
        };
        let own: Vec<_> = all.iter().filter(|s| of(s) == current).collect();
        let at_once = |s: &ss2_game::entities::SpawnerInfo| {
            let many = if s.group > 0 {
                s.group.min(s.total)
            } else {
                s.total
            };
            many.max(1) as usize
        };
        // Round each of them: the nearest ones until there are enough, and how far that reaches.
        let mut best: Option<(usize, f32, Vec<EntityId>, Vec3)> = None;
        for centre in &own {
            let mut near: Vec<_> = own
                .iter()
                .map(|s| (s.position.distance(centre.position), *s))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.entity.cmp(&b.1.entity)));
            let (mut count, mut reach) = (0, 0.0);
            let (mut chosen, mut middle) = (Vec::new(), Vec3::ZERO);
            for (distance, s) in near {
                if count >= most || distance > 120.0 {
                    break;
                }
                let n = at_once(s);
                count += n;
                middle += s.position * n as f32;
                reach = distance;
                chosen.push(s.entity);
            }
            let middle = middle / count.max(1) as f32;
            let count = count.min(most);
            if best.as_ref().is_none_or(|b| (count, -reach) > (b.0, -b.1)) {
                best = Some((count, reach, chosen, middle));
            }
        }
        best.map_or((Vec::new(), None), |b| (b.2, Some(b.3)))
    }

    /// Bring the chapter's moment about. How many spawners were started; `None` if the level ended.
    fn fill(&mut self) -> Option<usize> {
        for _ in 0..BOOT {
            self.frame()?;
        }
        let (spawners, middle) = self.choose();
        let playing = self.playing()?;
        let _ = playing
            .session
            .cheat_give(playing.weapons.as_mut(), "all", 1);
        if let Some(middle) = middle {
            // The floor nearest to the middle, from where he has them all round him.
            let floor = playing.session.gameplay().nav_mesh().and_then(|nav| {
                let far = |p: &Vec3| p.distance(middle);
                let places = nav.nodes.iter().map(|n| n.center());
                places.min_by(|a, b| far(a).total_cmp(&far(b)))
            });
            playing.session.teleport(floor.unwrap_or(middle));
        }
        let effective = playing.session.effective_difficulty();
        let mut started = 0;
        for id in spawners {
            started += usize::from(
                playing
                    .session
                    .gameplay_mut()
                    .trigger_spawner_maintain_group(id, &effective),
            );
        }
        self.app
            .request_weapon_switch(SwitchRequest::Index(MINIGUN));
        let (mut most, mut since) = (0, 0);
        let mut there = None;
        for _ in 0..FILL {
            let work = self.frame()?.work;
            // Nobody may come for a while: the first ones do not appear at once.
            let came = started == 0 || work.enemies > *there.get_or_insert(work.enemies);
            since = if came || since > 0 { since + 1 } else { 0 };
            if work.enemies > most {
                (most, since) = (work.enemies, 0);
            }
            if since >= QUIET {
                break;
            }
        }
        Some(started)
    }

    fn trigger(&mut self, pressed: bool) {
        let button = InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        };
        run_script(&mut self.app, [ScriptStep::from(button)]);
    }

    /// Look at the nearest enemy.
    fn aim(&mut self) {
        let Some(playing) = self.playing() else {
            return;
        };
        let eye = playing.session.camera().position;
        let nearest = playing
            .session
            .gameplay()
            .alive_puppets()
            .filter(|p| p.alignment == Alignment::Evil && p.present())
            .map(|p| p.position + Vec3::Y)
            .min_by(|a, b| a.distance(eye).total_cmp(&b.distance(eye)));
        if let Some(at) = nearest {
            playing.session.look_at(at);
        }
    }

    /// The fight: every frame of it.
    fn fight(&mut self) -> Vec<Frame> {
        let count = self.seconds * 60;
        let mut frames = Vec::with_capacity(count);
        self.trigger(true);
        for i in 0..count {
            if i == count / 2 {
                self.app
                    .request_weapon_switch(SwitchRequest::Index(ROCKETS));
            }
            self.aim();
            match self.frame() {
                Some(frame) => frames.push(frame),
                None => break,
            }
        }
        self.trigger(false);
        frames
    }

    /// Digests of all that a save holds, and of the picture.
    fn outcome(&mut self) -> (u64, u64) {
        let (mut state, mut picture) = (Digest::new(), Digest::new());
        let Some(Phase::Playing(playing)) = &self.app.phase else {
            return (0, 0);
        };
        state.bytes(&playing.session.save_state().expect("a state"));
        let camera = playing
            .session
            .rendered_camera(SIZE.0 as f32 / SIZE.1 as f32);
        if let Some(renderer) = self.app.renderer.as_mut() {
            let image = renderer
                .render_world_with_frame_to_image(
                    &camera,
                    &self.app.draw_list,
                    self.app.hud.frame(),
                    crate::level_session::SKY,
                )
                .expect("a picture");
            picture.bytes(&image.pixels);
            if let Some(out) = &self.out
                && std::env::var_os("SS2_BUSY_PICTURES").is_some()
            {
                let name = format!("{}.png", self.index);
                crate::screenshot::save_png(&out.join(name), &image).expect("saved");
            }
        }
        (state.0, picture.0)
    }

    /// Play and tell the moment of one chapter.
    fn moment(&mut self, level: &str, number: usize, chapter: Option<&str>) -> Vec<String> {
        let later = self.enter(level, chapter);
        let name = format!("{level}/{number}");
        let Some(started) = self.fill() else {
            println!("BUSY {name}: the level ended before the fight");
            return later;
        };
        let frames = self.fight();
        if frames.is_empty() {
            println!("BUSY {name}: the level ended before the fight");
            return later;
        }
        let (state, picture) = self.outcome();
        let of = |name: &str| -> Vec<f64> {
            frames
                .iter()
                .map(|f| {
                    let sum: Duration = f.laps.iter().filter(|l| l.0 == name).map(|l| l.1).sum();
                    sum.as_secs_f64() * 1e3
                })
                .collect()
        };
        let whole = frames.iter().map(|f| f.whole.as_secs_f64() * 1e3).collect();
        let most = frames.iter().map(|f| f.work.enemies).max().unwrap_or(0);
        println!(
            "BUSY {name}: {started} spawners, {most} enemies, {} frames, frame {}, simulation {}; state {state:016x} \
             picture {picture:016x}",
            frames.len(),
            spread(whole),
            spread(of("simulation")),
        );
        if let Some(out) = &self.out {
            let mut columns: Vec<&'static str> = Vec::new();
            for (name, _) in frames.iter().flat_map(|f| &f.laps) {
                if !columns.contains(name) {
                    columns.push(name);
                }
            }
            let mut text = format!(
                "digest,heard,{},whole,{}\n",
                WORK.join(","),
                columns.join(",").replace('\n', " ")
            );
            for f in &frames {
                let _ = write!(text, "{:016x},{:016x}", f.work.digest, f.work.heard);
                for count in f.work.counts() {
                    let _ = write!(text, ",{count}");
                }
                let _ = write!(text, ",{:.1}", f.whole.as_secs_f64() * 1e6);
                for column in &columns {
                    let sum: Duration = f.laps.iter().filter(|l| l.0 == *column).map(|l| l.1).sum();
                    let _ = write!(text, ",{:.1}", sum.as_secs_f64() * 1e6);
                }
                text.push('\n');
            }
            let _ = writeln!(text, "#{state:016x},{picture:016x}");
            std::fs::create_dir_all(out).expect("the folder");
            std::fs::write(out.join(format!("{level}__{number}.csv")), text).expect("written");
        }
        later
    }
}

/// Median, 99th percentile and worst of `times`.
fn spread(mut times: Vec<f64>) -> String {
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    format!("{:.2}/{:.2}/{:.2} ms", at(0.5), at(0.99), at(1.0))
}

/// `SS2_BUSY_LEVEL` names levels (commas) or `all`; `SS2_BUSY_CHAPTER` one chapter by its number from 0.
#[test]
#[ignore = "a measurement, run by name"]
fn the_busiest_moments() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    let Ok(asked) = std::env::var("SS2_BUSY_LEVEL") else {
        eprintln!("skipped: no level asked for");
        return;
    };
    let only = std::env::var("SS2_BUSY_CHAPTER")
        .ok()
        .and_then(|c| c.parse::<usize>().ok());
    let levels = campaign_tests::asked_levels(&dir, &asked, "SS2_BUSY_PART");
    let Some(mut bench) = Bench::new(&dir) else {
        return;
    };
    for level in levels {
        // The first chapter tells the names of the others.
        let mut chapters = Vec::new();
        if only.is_none_or(|n| n == 0) {
            chapters = bench.moment(&level, 0, None);
        } else {
            chapters.extend(bench.enter(&level, None));
        }
        for (i, chapter) in chapters.iter().enumerate() {
            if only.is_none_or(|n| n == i + 1) {
                bench.moment(&level, i + 1, Some(chapter));
            }
        }
    }
}

/// T10-218: who sits at a gun sees the gun's own sight, as large as the game's parameters say for what is under it. Each kind of
/// ride of `SS2_SIGHT_LEVELS` is tried; with `SS2_SIGHT_OUT=<folder>` the pictures are kept.
#[test]
#[ignore = "draws real levels; run it by name"]
fn a_ride_shows_its_own_sight() {
    let dir = ss2_testkit::require_game_data!();
    let out = std::env::var_os("SS2_SIGHT_OUT").map(PathBuf::from);
    let levels = std::env::var("SS2_SIGHT_LEVELS").unwrap_or_else(|_| "1_7_city_metropolis".into());
    for level in levels.split(',') {
        let mut tried = std::collections::BTreeSet::new();
        loop {
            let Some(mut bench) = Bench::new(&dir) else {
                return;
            };
            bench.enter(level, None);
            let playing = bench.playing().expect("playing");
            let world = playing.session.gameplay();
            let next = world.rides().find_map(|id| {
                let params = world.puppet(id)?.params_path.clone()?;
                tried.insert(params.clone()).then_some((id, params))
            });
            let Some((ride, params)) = next else { break };
            let name = params.rsplit('/').next().unwrap_or("?");
            if !playing.session.enter_ride(ride, 0) {
                println!("SIGHT {level} {name}: no seat for him");
                continue;
            }
            for _ in 0..30 {
                bench.frame();
            }
            let playing = bench.playing().expect("playing");
            assert_eq!(playing.session.seated_ride(), Some(ride), "{name}");
            let sight = playing.hud_state.crosshair;
            println!("SIGHT {level} {name}: {sight:?}");
            let camera = playing
                .session
                .rendered_camera(SIZE.0 as f32 / SIZE.1 as f32);
            let app = &mut bench.app;
            let image = app.renderer.as_mut().expect("a renderer");
            let image = image
                .render_world_with_frame_to_image(
                    &camera,
                    &app.draw_list,
                    app.hud.frame(),
                    crate::level_session::SKY,
                )
                .expect("a picture");
            if let Some(out) = &out {
                let to = out.join(format!("{level}_{name}.png"));
                crate::screenshot::save_png(&to, &image).expect("saved");
            }
            let sight = sight.expect("a sight");
            assert_eq!(sight.index, crate::crosshair::RIDE_SIGHT, "{name}");
            assert!((0.02..0.3).contains(&sight.size), "{name}: {sight:?}");
        }
        assert!(!tried.is_empty(), "{level} has no ride");
    }
}
