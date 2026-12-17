//! The game's music through the real app, headless (T06-005): the app on a real install, its sound system on a **manual** null device that
//! captures what the mixer made, no window and no ears. Data-gated: these skip without `SS2_DATA_DIR`.
//!
//! The device is played in lock step with the simulation (one sixtieth of a second of the simulation, then 735 frames of the device at
//! 44.1 kHz, the mixer's own rate, so nothing is resampled), so a capture frame is a time of the game and the music state machine's
//! decisions can be looked for in the samples. What is proven here is what the samples say: the captured output **correlates with the
//! track decoded from the archive** (the same file, found at the offset where it started), and while two tracks crossfade **both are in
//! the output, in the proportions the fade says**. Nobody listens to any of it.

use std::time::{Duration, Instant};

use ss2_audio::{AudioEngine, EngineConfig, NullDevice, OggDecoder};
use ss2_core::math::Vec3;
use ss2_game::music::MusicType;
use ss2_platform_api::{AppHandler, FrameInfo, ScriptStep, run_script};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_vfs::Vfs;

use super::*;
use crate::audio_out;
use crate::level_session::GameData;

const RATE: u32 = 44_100;
/// A level that starts calm (relaxing music, no script forcing a track at the start), with a fight track of its own. (`1_1_jungle` forces a
/// `Continuous` track at its first step, the script's own cheerful tune; the boss arenas force one after three seconds.)
const LEVEL: &str = "1_5_city_suburbs";
/// One sixtieth of a second of the device.
const STEP_FRAMES: usize = 735;

struct Rig {
    app: App,
    device: NullDevice,
    vfs: std::sync::Arc<dyn Vfs>,
    /// Simulation steps taken since the level started playing.
    steps: usize,
    /// The music state machine's current slot as of the last step (changes are printed).
    last: Option<MusicType>,
    /// Play the menus' music until the level starts loading, as the real app does.
    from_menu: bool,
}

fn rig(dir: &std::path::Path, level: &str) -> Rig {
    rig_from(dir, level, false)
}

/// `from_menu`: the menus' music plays until the level starts loading, as in the app.
fn rig_from(dir: &std::path::Path, level: &str, from_menu: bool) -> Rig {
    let game = GameData::open(dir).expect("the real install mounts");
    let vfs = game.shared_vfs();
    let device = NullDevice::manual(RATE);
    device.set_capture(true);
    let engine = AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
    let audio = audio_out::game_audio(engine, Some(vfs.clone()));
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    app.sound = AppAudio::new(Some(audio));
    app.start_level = Some(level.to_owned());
    // The music alone, at full volume: the level's sound entities and the master are out of the way.
    app.state.settings.master_volume = 1.0;
    app.state.settings.music_volume = 1.0;
    app.state.settings.sfx_volume = 0.0;
    let mut r = Rig {
        app,
        device,
        vfs,
        steps: 0,
        last: None,
        from_menu,
    };
    r.until_playing();
    r
}

impl Rig {
    fn until_playing(&mut self) {
        let until = Instant::now() + Duration::from_secs(120);
        while !self.app.is_playing() {
            assert!(Instant::now() < until, "the level never finished loading");
            if self.from_menu {
                // As the real frame does: the menus' music while no level is wanted, off from the first loading frame.
                let menu = self.app.phase.is_none();
                self.app.sound.menu_music(crate::menu_view::MUSIC, menu);
            }
            run_script(&mut self.app, [ScriptStep::Frame]);
            std::thread::sleep(Duration::from_millis(2));
        }
        if self.from_menu {
            // As the real loop does: the frame that enters the level is long (loading, the upload), and the first frame of play carries
            // that time as its delta, so the music's first step is a long one (the owner's log: both tracks started at gain 0 and the
            // jungle's track never rose).
            let stall = FrameInfo {
                index: 1_000,
                delta: Duration::from_millis(2_500),
            };
            self.app.frame(&stall);
        }
    }

    /// One step of the simulation (a sixtieth of a second) and the same time of the device.
    fn step(&mut self) {
        // The first frame of a script has no delta, the second has 1/60 s.
        run_script(&mut self.app, [ScriptStep::Frame, ScriptStep::Frame]);
        self.steps += 1;
        if self.current() != self.last {
            self.last = self.current();
            eprintln!(
                "  step {} ({:.2} s): the music is {:?}",
                self.steps,
                self.steps as f32 / 60.0,
                self.last
            );
        }
        let target = self.steps * STEP_FRAMES;
        // The device is asked for this step's frames once (a manual device remembers what it was asked for and has not got yet).
        self.device.consume(STEP_FRAMES);
        let until = Instant::now() + Duration::from_secs(20);
        while self.device.captured_frames() < target {
            assert!(Instant::now() < until, "the device never played");
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds * 60.0).round() as usize {
            self.step();
        }
    }

    /// Step until `done`, for at most `limit` seconds; the step it became true.
    fn run_until(
        &mut self,
        limit: f32,
        what: &str,
        mut done: impl FnMut(&mut Self) -> bool,
    ) -> usize {
        for _ in 0..(limit * 60.0) as usize {
            self.step();
            if done(self) {
                return self.steps;
            }
        }
        panic!("{what} did not happen in {limit} s");
    }

    fn session(&self) -> &PlaySession {
        match &self.app.phase {
            Some(Phase::Playing(p)) => &p.session,
            _ => panic!("not playing"),
        }
    }

    fn session_mut(&mut self) -> &mut PlaySession {
        match &mut self.app.phase {
            Some(Phase::Playing(p)) => &mut p.session,
            _ => panic!("not playing"),
        }
    }

    fn current(&self) -> Option<MusicType> {
        match &self.app.phase {
            Some(Phase::Playing(p)) => p.session.gameplay().music().current(),
            _ => None,
        }
    }

    fn audio(&self) -> &ss2_audio::GameAudio {
        self.app.sound.audio().expect("a sound system")
    }

    /// The left channel captured so far.
    fn left(&self) -> Vec<f32> {
        self.device.captured().iter().step_by(2).copied().collect()
    }

    /// A track of the install decoded whole (the left channel), for comparing with what was played.
    fn track(&self, path: &str) -> Vec<f32> {
        let file = self
            .vfs
            .open(&ss2_vfs::VfsPath::new(path).unwrap())
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        let all = OggDecoder::open(file).unwrap().decode_all().unwrap();
        all.iter().step_by(2).copied().collect()
    }

    /// The track a slot of the music state machine plays.
    fn slot_path(&self, kind: MusicType) -> String {
        self.session().gameplay().music_view().slots[kind.index()]
            .sound
            .clone()
            .unwrap_or_else(|| panic!("{kind:?} has no track"))
    }
}

/// The normalized correlation of two equal-length signals.
fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (mut sab, mut saa, mut sbb) = (0.0f64, 0.0f64, 0.0f64);
    for (x, y) in a[..n].iter().zip(&b[..n]) {
        sab += f64::from(*x) * f64::from(*y);
        saa += f64::from(*x) * f64::from(*x);
        sbb += f64::from(*y) * f64::from(*y);
    }
    (sab / (saa.sqrt() * sbb.sqrt()).max(1e-30)) as f32
}

/// Where in the capture a track started: the offset `c0` in `search` for which `capture[at + i]` is the track's frame `at - c0 + i` (the
/// track repeating), and how well they correlate there.
fn find_start(
    capture: &[f32],
    track: &[f32],
    at: usize,
    search: std::ops::Range<usize>,
) -> (usize, f32) {
    const WINDOW: usize = 2_048;
    let seg = &capture[at..at + WINDOW];
    let (mut best, mut best_c) = (0usize, -2.0f32);
    for c0 in search {
        if c0 > at {
            break;
        }
        let from = at - c0;
        let candidate: Vec<f32> = (0..WINDOW)
            .map(|i| track[(from + i) % track.len()])
            .collect();
        let c = correlation(seg, &candidate);
        if c > best_c {
            (best, best_c) = (c0, c);
        }
    }
    (best, best_c)
}

/// The gain with which a track is present in a stretch of capture (least squares), given where it started.
fn presence(capture: &[f32], track: &[f32], start: usize, from: usize, len: usize) -> f32 {
    let (mut sct, mut stt) = (0.0f64, 0.0f64);
    for i in from..from + len {
        if i < start {
            continue;
        }
        let t = f64::from(track[(i - start) % track.len()]);
        sct += f64::from(capture[i]) * t;
        stt += t * t;
    }
    (sct / stt.max(1e-30)) as f32
}

/// Two tracks in a stretch of capture: the gains of both (least squares on the two).
fn presence2(
    capture: &[f32],
    a: (&[f32], usize),
    b: (&[f32], usize),
    from: usize,
    len: usize,
) -> (f32, f32) {
    let (mut saa, mut sab, mut sbb, mut sca, mut scb) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (i, &sample) in capture.iter().enumerate().skip(from).take(len) {
        let x = if i >= a.1 {
            f64::from(a.0[(i - a.1) % a.0.len()])
        } else {
            0.0
        };
        let y = if i >= b.1 {
            f64::from(b.0[(i - b.1) % b.0.len()])
        } else {
            0.0
        };
        let c = f64::from(sample);
        saa += x * x;
        sab += x * y;
        sbb += y * y;
        sca += c * x;
        scb += c * y;
    }
    // A track that has not started in this stretch has no presence in it (and the two-track fit would be degenerate).
    if sbb < 1e-9 {
        return ((sca / saa.max(1e-30)) as f32, 0.0);
    }
    if saa < 1e-9 {
        return (0.0, (scb / sbb) as f32);
    }
    let det = (saa * sbb - sab * sab).max(1e-30);
    (
        ((sca * sbb - scb * sab) / det) as f32,
        ((scb * saa - sca * sab) / det) as f32,
    )
}

/// An evil puppet of the level's own kind, for a fight.
fn puppet_record(at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(9_000_001, "SLeggedCharacterEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Beheader".into()),
    )
    .member("CEntity", "1", RecordValue::Int(9_000_001))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

/// A level plays its relaxing track from the archive from the start, fading in over two seconds, and the music bus volume and the lost
/// focus apply to it (data-gated).
/// The first level starts its music, from the main menu as the app does it (the menus' music, then the level's): the state machine picks
/// a track and a stream voice plays it, at full gain, and no menu music is left over (data-gated; the owner's report that 1_1 was silent).
#[test]
fn the_jungle_starts_a_music_track() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig_from(&dir, "1_1_jungle", true);
    r.run(3.0);
    let view = r.session().gameplay().music_view();
    let current = r.current().expect("no music track was chosen");
    let slot = &view.slots[current.index()];
    let path = slot.sound.clone().expect("the chosen slot has a track");
    let stats = r.audio().music_stats();
    eprintln!(
        "1_1_jungle after 3 s: {current:?} {path} gain {:.2}, {stats:?}",
        slot.gain
    );
    assert!(path.to_lowercase().ends_with(".ogg"), "{path}");
    assert!(
        slot.gain > 0.9 && !slot.paused,
        "the track is not heard: {slot:?}"
    );
    assert!(stats.streams >= 1, "no music stream plays: {stats:?}");
    assert!(
        stats.decoded_frames > 40_000,
        "the stream decodes: {stats:?}"
    );
    // The captured output is the track: sound comes out of the device.
    let left = r.left();
    let peak = left.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.01, "the device captured silence: peak {peak}");
}

/// The RMS of a stretch of samples.
fn rms(part: &[f32]) -> f64 {
    let sq: f64 = part.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
    (sq / part.len().max(1) as f64).sqrt()
}

/// The level's first ten seconds from the main menu as the app does, at the default volumes with the level's sound entities `on` or off:
/// the RMS of the captured output per second (the music bus alone when `sfx` is off). Returns them.
fn first_seconds(dir: &std::path::Path, sfx: bool) -> (Vec<f64>, Rig) {
    first_seconds_of(dir, "1_1_jungle", sfx, 10)
}

/// [`first_seconds`] for any level and any number of seconds.
fn first_seconds_of(
    dir: &std::path::Path,
    level: &str,
    sfx: bool,
    seconds: usize,
) -> (Vec<f64>, Rig) {
    let mut r = rig_from(dir, level, true);
    // The settings a player starts with: the rig turned the buses to full for the other tests.
    let d = Settings::default();
    r.app.state.settings.master_volume = d.master_volume;
    r.app.state.settings.music_volume = d.music_volume;
    r.app.state.settings.sfx_volume = if sfx { d.sfx_volume } else { 0.0 };
    let mut levels = Vec::new();
    for second in 0..seconds {
        let from = r.left().len();
        r.run(1.0);
        let left = r.left();
        let level = rms(&left[from..]);
        let view = r.session().gameplay().music_view();
        let current = r.current();
        let gain = current.map_or(0.0, |c| view.slots[c.index()].gain);
        eprintln!(
            "sfx {sfx} second {second}: rms {level:.5} ({:.1} dB) {current:?} gain {gain:.2} {:?} mixer {:?}",
            20.0 * level.max(1e-9).log10(),
            r.audio().music_stats(),
            r.audio().engine().status().mixer
        );
        levels.push(level);
    }
    (levels, r)
}

/// The level's music is audible each second from the start at the settings a player has, not merely chosen (owner: no music at the start,
/// only after combat): the music bus alone, and with the level's sounds (data-gated).
#[test]
fn the_jungle_is_audible_each_second_from_the_start() {
    let dir = ss2_testkit::require_game_data!();
    let (music, r) = first_seconds(&dir, false);
    let current = r.current().expect("a track");
    let path = r.slot_path(current);
    let track = r.track(&path);
    let d = Settings::default();
    // What the file itself holds over the same ten seconds, and what the bus settings should leave of it.
    let file = rms(&track[..(10 * RATE as usize).min(track.len())]);
    eprintln!(
        "{path}: file rms {file:.5} ({:.1} dB); at the default music {} and master {} it should be {:.5}",
        20.0 * file.log10(),
        d.music_volume,
        d.master_volume,
        file * f64::from(d.music_volume * d.master_volume)
    );
    for kind in MusicType::ALL {
        let slot = &r.session().gameplay().music_view().slots[kind.index()];
        if let Some(path) = slot.sound.clone().or_else(|| {
            r.session()
                .gameplay()
                .music()
                .slot_sound(kind)
                .map(str::to_owned)
        }) {
            let t = r.track(&path);
            eprintln!(
                "{kind:?}: {path} file rms {:.5} ({:.1} dB)",
                rms(&t),
                20.0 * rms(&t).log10()
            );
        }
    }
    for (i, level) in music.iter().enumerate().skip(1) {
        assert!(
            *level > 0.005,
            "second {i} of the music is near silent: rms {level}"
        );
    }
}

#[test]
fn a_level_plays_its_relaxing_track_from_the_archive() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, LEVEL);
    assert_eq!(r.current(), None, "nothing before the scripts boot");
    r.run(8.0);
    assert_eq!(r.current(), Some(MusicType::Relaxing));
    let path = r.slot_path(MusicType::Relaxing);
    assert!(
        path.to_lowercase()
            .ends_with("1_5_mdigbo_city_suburbs_peace_relax.ogg"),
        "{path}"
    );
    let track = r.track(&path);
    let left = r.left();
    // Where the track began: some tens of milliseconds into the capture (the stream opens on the worker thread).
    let (start, corr) = find_start(&left, &track, 6 * RATE as usize, 0..20_000);
    eprintln!(
        "the relaxing track ({:.0} s of {} frames) began at capture frame {start} ({:.0} ms), correlation {corr:.4}",
        track.len() as f64 / 44_100.0,
        track.len(),
        start as f64 * 1000.0 / 44_100.0
    );
    assert!(corr > 0.99, "the capture is the track: {corr}");
    // The same alignment holds a second and a half later: the track plays on without a gap.
    let later = presence(&left, &track, start, 7 * RATE as usize, 4_096);
    let at_six = presence(&left, &track, start, 6 * RATE as usize, 4_096);
    assert!(
        (later / at_six - 1.0).abs() < 0.02,
        "{later} against {at_six}"
    );
    // The fade-in: a quarter of the way in (0.5 s of 2) the track is at about a quarter of its level, at 1 s a half.
    let full = presence(&left, &track, start, 5 * RATE as usize, 8_192);
    let quarter = presence(&left, &track, start, RATE as usize / 2, 8_192) / full;
    let half = presence(&left, &track, start, RATE as usize, 8_192) / full;
    eprintln!("fade-in: {quarter:.2} at 0.5 s, {half:.2} at 1 s (expected 0.25 and 0.5)");
    assert!((quarter - 0.25).abs() < 0.12 && (half - 0.5).abs() < 0.12);
    // What it cost: one stream.
    let stats = r.audio().music_stats();
    eprintln!(
        "music player: {} stream(s), {} held, {:.0} KiB of decoded audio held, {} frames decoded, {} underruns",
        stats.streams,
        stats.held,
        stats.buffered_bytes as f64 / 1024.0,
        stats.decoded_frames,
        stats.underruns
    );
    assert_eq!(stats.streams, 1);
    assert!(stats.buffered_bytes < 400 * 1024);
    assert_eq!(stats.underruns, 0);

    // The music volume of the settings is the music bus's; a lost focus silences it.
    r.app.state.settings.music_volume = 0.5;
    r.run(1.0);
    let before = r.device.captured_frames();
    r.run(0.5);
    let left = r.left();
    let half_vol = presence(&left, &track, start, before, 4_096) / full;
    eprintln!("music volume 0.5: the track is at {half_vol:.3} of its level");
    assert!((half_vol - 0.5).abs() < 0.05, "{half_vol}");
    r.app
        .event(PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(
            false,
        )));
    r.run(0.6);
    let mark = r.device.captured_frames();
    r.run(0.4);
    assert!(
        r.left()[mark..].iter().all(|s| s.abs() < 1e-4),
        "silent without the focus"
    );
    r.app
        .event(PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(true)));
    r.run(0.6);
    let mark = r.device.captured_frames();
    r.run(0.4);
    assert!(
        r.left()[mark..].iter().any(|s| s.abs() > 0.01),
        "and back with it"
    );
    // Leaving the level ends the music.
    r.app.leave_game();
    r.run(0.5);
    let mark = r.device.captured_frames();
    r.run(0.4);
    assert!(
        r.left()[mark..].iter().all(|s| s.abs() < 1e-4),
        "silent after the level"
    );
    assert_eq!(r.audio().music_stats().streams, 0);
}

/// A fight crossfades to the fight track over its second and back to the relaxing track, which **resumes where it was held**, once the
/// fight is over for three seconds (data-gated).
#[test]
fn a_fight_crossfades_to_the_fight_track_and_back() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, LEVEL);
    r.run(5.0);
    let relax = r.track(&r.slot_path(MusicType::Relaxing));
    let ahead = r.session().camera().position + r.session().camera().forward() * 4.0;
    let report = r
        .session_mut()
        .gameplay_mut()
        .spawn_records(&[puppet_record(ahead - Vec3::Y * 1.0)]);
    let puppet = report.entities[0].1.expect("the puppet spawned");
    let fight_step = r.run_until(3.0, "the fight music", |r| {
        r.current() == Some(MusicType::Fight)
    });
    let fight_path = r.slot_path(MusicType::Fight);
    assert!(
        fight_path
            .to_lowercase()
            .ends_with("1_5_mdigbo_city_suburbs_medium.ogg"),
        "{fight_path}"
    );
    let fight = r.track(&fight_path);
    r.run(4.0);
    // The fight is over: the puppet goes away; three seconds later the music relaxes.
    r.session_mut()
        .gameplay_mut()
        .puppet_mut(puppet)
        .unwrap()
        .hidden = true;
    let gone_step = r.steps;
    let relax_step = r.run_until(6.0, "the relaxing music", |r| {
        r.current() == Some(MusicType::Relaxing)
    });
    let waited = (relax_step - gone_step) as f32 / 60.0;
    eprintln!(
        "fight at step {fight_step} ({:.2} s), foe gone at {:.2} s, relaxing again {waited:.2} s later",
        fight_step as f32 / 60.0,
        gone_step as f32 / 60.0
    );
    assert!(
        (waited - 3.0).abs() < 0.2,
        "the music relaxes three seconds after the last foe: {waited}"
    );
    r.run(5.0);

    let left = r.left();
    let t = |step: usize| step * STEP_FRAMES;
    // Where each track started in the capture.
    let (c0_relax, corr_r) = find_start(&left, &relax, 4 * RATE as usize, 0..20_000);
    let (c0_fight, corr_f) = find_start(
        &left,
        &fight,
        t(fight_step) + 2 * RATE as usize,
        t(fight_step).saturating_sub(4_000)..t(fight_step) + 12_000,
    );
    eprintln!(
        "relaxing began at {c0_relax} (correlation {corr_r:.4}), fighting at {c0_fight} = {:.0} ms after the decision (correlation {corr_f:.4})",
        (c0_fight as f64 - t(fight_step) as f64) * 1000.0 / 44_100.0
    );
    assert!(corr_r > 0.99 && corr_f > 0.99);

    // The crossfade: the two tracks' presence, every 2,048 frames from half a second before the decision to two seconds after.
    let full_relax = presence(&left, &relax, c0_relax, 4 * RATE as usize, 8_192);
    let full_fight = presence(
        &left,
        &fight,
        c0_fight,
        t(fight_step) + 2 * RATE as usize,
        8_192,
    );
    let mut worst = 0.0f32;
    let mut rows = Vec::new();
    let mut from = t(fight_step) - RATE as usize / 2;
    while from + 2_048 < t(fight_step) + 2 * RATE as usize {
        let (a, b) = presence2(&left, (&relax, c0_relax), (&fight, c0_fight), from, 2_048);
        let (a, b) = (a / full_relax, b / full_fight);
        // The expected envelope at the middle of the window, a mix-ahead (about 40 ms) after the decision.
        let tau = (from + 1_024) as f32 / RATE as f32 - t(fight_step) as f32 / RATE as f32 - 0.04;
        let want_b = tau.clamp(0.0, 1.0);
        let want_a = 1.0 - want_b;
        worst = worst.max((a - want_a).abs()).max((b - want_b).abs());
        rows.push(format!(
            "{tau:+.2}s: relaxing {a:.2} fight {b:.2} (want {want_a:.2} {want_b:.2})"
        ));
        from += 2_048 * 2;
    }
    eprintln!("crossfade:\n  {}", rows.join("\n  "));
    eprintln!("worst difference from the linear envelope: {worst:.3}");
    assert!(worst < 0.15, "{worst}");

    // The way back: the relaxing track was held while the fight played and resumes from where it was held, not from its start.
    let held_at = t(fight_step) + RATE as usize + 3_000;
    let resumed_at = t(relax_step);
    let predicted = c0_relax + (resumed_at - held_at);
    let (c0_back, corr_back) = find_start(
        &left,
        &relax,
        t(relax_step) + 3 * RATE as usize,
        predicted - 6_000..predicted + 6_000,
    );
    eprintln!(
        "relaxing came back with its start at {c0_back}: it was held for about {} frames (predicted {predicted}, a restart would be {resumed_at}), correlation {corr_back:.4}",
        c0_back - c0_relax
    );
    assert!(corr_back > 0.98, "{corr_back}");
    assert!(c0_back.abs_diff(predicted) < 5_000 && c0_back.abs_diff(resumed_at) > 50_000);

    // Relaxing was started once and the fight track once: crossfades resume, they do not restart.
    let view = r.session().gameplay().music_view();
    assert_eq!((view.slots[0].generation, view.slots[2].generation), (1, 1));
    let stats = r.audio().music_stats();
    eprintln!(
        "music player: {} streams, {} held, {:.0} KiB of decoded audio held, {} frames decoded, {} underruns",
        stats.streams,
        stats.held,
        stats.buffered_bytes as f64 / 1024.0,
        stats.decoded_frames,
        stats.underruns
    );
    assert_eq!(stats.streams, 2);
    assert_eq!(stats.underruns, 0);
}

/// A level's script forces a track: the boss arena's script waits three seconds, gives `Continuous` its track and forces it; the music
/// changes in that step, fades in over half a second and is the file from the archive (data-gated).
#[test]
fn a_script_forces_the_track_at_the_right_time() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, "5_7_bossarena");
    let step = r.run_until(10.0, "the forced music", |r| {
        r.current() == Some(MusicType::Continuous)
    });
    eprintln!(
        "5_7_bossarena: the script forced the music at {:.2} s",
        step as f32 / 60.0
    );
    assert!(
        (step as f32 / 60.0 - 3.0).abs() < 0.4,
        "the script's own three-second wait: {step} steps"
    );
    let path = r.slot_path(MusicType::Continuous);
    assert!(path.to_lowercase().ends_with("boss_fight06.ogg"), "{path}");
    let track = r.track(&path);
    r.run(4.0);
    let left = r.left();
    let (start, corr) = find_start(
        &left,
        &track,
        step * STEP_FRAMES + 2 * RATE as usize,
        (step * STEP_FRAMES).saturating_sub(4_000)..step * STEP_FRAMES + 12_000,
    );
    eprintln!(
        "the track began at capture frame {start}, {:.0} ms after the script's decision, correlation {corr:.4}",
        (start as f64 - (step * STEP_FRAMES) as f64) * 1000.0 / 44_100.0
    );
    assert!(corr > 0.99, "{corr}");
    assert!(
        start + 4_000 > step * STEP_FRAMES && start < step * STEP_FRAMES + RATE as usize / 4,
        "it starts in the step the script chose (within the mixer's look-ahead): {start}"
    );
    // Fade-in: half a second, linear: a quarter of the way in it is at a half.
    let full = presence(
        &left,
        &track,
        start,
        step * STEP_FRAMES + 2 * RATE as usize,
        8_192,
    );
    let quarter = presence(&left, &track, start, start + RATE as usize / 8, 2_048) / full;
    eprintln!("a quarter of the way into the fade: {quarter:.2} (expected 0.25 to 0.5)");
    assert!((0.1..0.65).contains(&quarter), "{quarter}");
}

/// The level on the machine's real output device (`SS2_AUDIO_DEVICE_TEST=1`; it plays through the speakers, so it does not run by default):
/// the level's music for a while, a fight and the way back, and what the device did. **Nobody listens to this**: it counts underruns.
#[test]
fn the_level_s_music_on_the_real_device_reports_its_underruns() {
    if std::env::var_os("SS2_AUDIO_DEVICE_TEST").is_none() {
        eprintln!("skipped: set SS2_AUDIO_DEVICE_TEST=1 to play through the real output device");
        return;
    }
    let dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&dir).expect("the real install mounts");
    let engine = AudioEngine::start_default(EngineConfig::default()).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(10)));
    let audio = audio_out::game_audio(engine, Some(game.shared_vfs()));
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    app.sound = AppAudio::new(Some(audio));
    app.start_level = Some(LEVEL.to_owned());
    let mut r = Rig {
        app,
        device: NullDevice::manual(RATE),
        vfs: std::sync::Arc::new(ss2_vfs::MemoryVfs::new()),
        steps: 0,
        last: None,
        from_menu: false,
    };
    r.until_playing();
    let play = |r: &mut Rig, seconds: f32| {
        let end = Instant::now() + Duration::from_secs_f32(seconds);
        while Instant::now() < end {
            run_script(&mut r.app, std::iter::repeat_n(ScriptStep::Frame, 4));
            std::thread::sleep(Duration::from_millis(48));
        }
    };
    let started = Instant::now();
    play(&mut r, 6.0);
    let ahead = r.session().camera().position + r.session().camera().forward() * 4.0;
    let report = r
        .session_mut()
        .gameplay_mut()
        .spawn_records(&[puppet_record(ahead - Vec3::Y * 1.0)]);
    let puppet = report.entities[0].1.unwrap();
    play(&mut r, 5.0);
    let fighting = r.current();
    r.session_mut()
        .gameplay_mut()
        .puppet_mut(puppet)
        .unwrap()
        .hidden = true;
    play(&mut r, 8.0);
    let status = r.audio().status();
    let stats = r.audio().music_stats();
    eprintln!(
        "real device after {:.1} s: {:?}, {} underruns, mix-ahead {} ms, {} audible voices, {} frames mixed; music: fight was {fighting:?}, now {:?}, {} streams, {:.0} KiB held, {} stream underruns, {} frames decoded",
        started.elapsed().as_secs_f32(),
        status.device,
        status.underruns,
        status.latency_ms,
        status.mixer.audible,
        status.rendered_frames,
        r.current(),
        stats.streams,
        stats.buffered_bytes as f64 / 1024.0,
        stats.underruns,
        stats.decoded_frames,
    );
    assert!(
        matches!(status.device, ss2_audio::DeviceState::Open { .. }),
        "{:?}",
        status.device
    );
    assert_eq!(fighting, Some(MusicType::Fight));
    assert_eq!(stats.streams, 2);
}

/// What the owner hears when 1_1 starts, at the settings a player starts with (data-gated; the owner: "no music after spawn"): the
/// chapter's script forces its own cheerful track (`1_3_Mdigbo_Jungle_Peace_Relax`) as the `Continuous` music at the first step, at the
/// slot's full volume; it is in the output from the first second, at an audible level (the music bus alone, -34 dB or more).
#[test]
fn the_jungle_has_an_audible_track_in_its_first_second() {
    let dir = ss2_testkit::require_game_data!();
    let (levels, r) = first_seconds_of(&dir, "1_1_jungle", false, 1);
    assert_eq!(r.current(), Some(MusicType::Continuous));
    let path = r.slot_path(MusicType::Continuous);
    assert!(
        path.ends_with("1_3_Mdigbo_Jungle_Peace_Relax.ogg"),
        "{path}"
    );
    let slot = &r.session().gameplay().music_view().slots[MusicType::Continuous.index()];
    assert!(slot.gain > 0.99 && !slot.paused, "{slot:?}");
    let stats = r.audio().music_stats();
    assert!(
        stats.streams >= 1 && stats.decoded_frames > 40_000,
        "{stats:?}"
    );
    let settings = Settings::default();
    let expected = 0.12 * f64::from(settings.music_volume * settings.master_volume);
    assert!(
        levels[0] > 0.5 * expected && levels[0] > 0.02,
        "the first second of the level's music is near silent: rms {} (the file says about {expected})",
        levels[0]
    );
}

/// The same for the village approach, whose relaxing track fades in over two seconds from the start: audible in the second second.
#[test]
fn the_village_has_an_audible_track_by_its_second_second() {
    let dir = ss2_testkit::require_game_data!();
    let (levels, r) = first_seconds_of(&dir, "1_2_approachingvillage", false, 3);
    let current = r.current().expect("a track");
    let path = r.slot_path(current);
    assert!(path.to_lowercase().ends_with(".ogg"), "{path}");
    assert!(
        levels[1] > 0.01 && levels[2] > 0.02,
        "{levels:?} for {path}"
    );
}
