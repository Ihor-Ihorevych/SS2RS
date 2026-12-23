//! The game's sound through the real app, headless (T06-024): the app on a real install, its sound system on a null device that captures what
//! the mixer made, no window and no ears. Data-gated: these skip without `SS2_DATA_DIR`.
//!
//! The null device runs at the real-time pace and the script's frames are paced to the clock too, so a second of play is a second of capture.

use std::time::{Duration, Instant};

use ss2_audio::bank::SoundStatus;
use ss2_audio::{AudioEngine, EngineConfig, NullDevice, decode};
use ss2_audio_api::{Audio, Bus};
use ss2_core::math::Vec3;
use ss2_platform_api::{ScriptStep, run_script};

use super::*;
use crate::audio_out;
use crate::level_session::GameData;
use crate::play::TEST_ROOM_ID;

const RATE: u32 = 48_000;

struct Rig {
    app: App,
    device: NullDevice,
}

/// The app on the install (`dir`), its sound on a real-time null device that captures.
fn rig(dir: &std::path::Path, level: &str) -> Rig {
    let game = GameData::open(dir).expect("the real install mounts");
    let device = NullDevice::realtime(RATE);
    device.set_capture(true);
    let engine = AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
    let audio = audio_out::game_audio(engine, Some(game.shared_vfs()));
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    app.sound = AppAudio::new(Some(audio));
    app.start_level = Some(level.to_owned());
    // These tests listen to the level's sound entities and the player's weapon: the level's music (T06-005, `app_music_tests`) is turned off.
    app.state.settings.music_volume = 0.0;
    Rig { app, device }
}

impl Rig {
    /// Play for `seconds` of the clock: frames at 60 per second, paced to real time.
    fn play(&mut self, seconds: f32) {
        let end = Instant::now() + Duration::from_secs_f32(seconds);
        while Instant::now() < end {
            // The first frame of a script has no delta: four frames make three steps of 1/60 s, in 48 ms.
            run_script(&mut self.app, std::iter::repeat_n(ScriptStep::Frame, 4));
            std::thread::sleep(Duration::from_millis(48));
        }
    }

    fn until_playing(&mut self) {
        let until = Instant::now() + Duration::from_secs(60);
        while !self.app.is_playing() {
            assert!(Instant::now() < until, "the level never finished loading");
            run_script(&mut self.app, [ScriptStep::Frame]);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The left channel captured so far.
    fn left(&self) -> Vec<f32> {
        self.device.captured().iter().step_by(2).copied().collect()
    }

    fn audio(&self) -> &ss2_audio::GameAudio {
        self.app.sound.audio().expect("a sound system")
    }

    fn session_mut(&mut self) -> &mut PlaySession {
        match &mut self.app.phase {
            Some(Phase::Playing(p)) => &mut p.session,
            _ => panic!("not playing"),
        }
    }
}

/// 10 ms energy windows of `samples` at `rate`.
fn envelope(samples: &[f32], rate: u32) -> Vec<f32> {
    let window = (rate / 100) as usize;
    samples
        .chunks_exact(window)
        .map(|c| c.iter().map(|s| s * s).sum::<f32>())
        .collect()
}

fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let (ma, mb) = (
        a.iter().sum::<f32>() / n as f32,
        b.iter().sum::<f32>() / n as f32,
    );
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    sab / (saa.sqrt() * sbb.sqrt())
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

fn source_samples(vfs: &dyn ss2_vfs::Vfs, path: &str) -> (Vec<f32>, u32) {
    let pcm = decode::decode(&vfs.read(&ss2_vfs::VfsPath::new(path).unwrap()).unwrap()).unwrap();
    (pcm.samples, pcm.rate)
}

/// Firing the weapon makes the weapon's fire sound reach the output: the Colt's shot, one of its two alternatives (data-gated).
#[test]
fn firing_the_colt_plays_its_fire_sound() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, TEST_ROOM_ID);
    r.until_playing();
    r.play(0.5);
    let before = r.device.captured_frames();
    assert_eq!(
        rms(&r.left()),
        0.0,
        "the test room is silent before the shot"
    );

    // One shot: press, three frames, release.
    let click = |pressed| -> ScriptStep {
        InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
        .into()
    };
    run_script(
        &mut r.app,
        [
            click(true),
            ScriptStep::Frame,
            ScriptStep::Frame,
            ScriptStep::Frame,
            click(false),
        ],
    );
    r.play(1.8);
    let out = r.left();
    let onset = out
        .iter()
        .position(|s| s.abs() > 0.01)
        .expect("the shot reached the output");
    assert!(
        onset >= before.saturating_sub(RATE as usize / 20),
        "not before the trigger"
    );
    let shot = &out[onset..];

    // It is one of the two Colt shots, resampled to the device rate and varied in pitch by up to 5 %: the energy envelopes agree.
    let vfs = r.app.levels.vfs().unwrap();
    let mut best = 0.0f32;
    for name in ["Colt_Fire05.wav", "Colt_Fire06.wav"] {
        let (samples, rate) = source_samples(
            vfs,
            &format!("Content/SeriousSam2/Sounds/Weapons/Colt/{name}"),
        );
        let env_src = envelope(&samples, rate);
        let env_out = envelope(shot, RATE);
        let n = env_src.len().min(env_out.len()).min(60);
        best = best.max(correlation(&env_out[..n], &env_src[..n]));
    }
    eprintln!("the shot's envelope correlates {best:.3} with the better Colt source");
    assert!(best > 0.9, "{best}");
    assert!(
        shot.iter().fold(0.0f32, |m, s| m.max(s.abs())) > 0.05,
        "audible"
    );
}

/// A level with sound entities plays them: the autoplay ones start by themselves, loud near and silent far, a lost focus silences them, the
/// level's end stops them and drops the sounds (data-gated).
#[test]
fn a_level_plays_its_sound_entities() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, "1_1_jungle");
    r.until_playing();

    let (entities, near, far) = {
        let session = r.session_mut();
        let setups = session.gameplay().static_sounds().to_vec();
        let looping = setups
            .iter()
            .find(|s| {
                s.autoplay && s.loops() && s.flags & 2 != 0 && s.fall_off > 20.0 && s.volume > 0.5
            })
            .expect("the level has a looping autoplay sound")
            .clone();
        (
            setups.len(),
            looping.position,
            looping.position + Vec3::X * 20_000.0,
        )
    };
    assert!(entities >= 10, "{entities} sound entities");
    // Their sounds were asked for at the level's start and are loaded.
    let stats = r.audio().bank().stats();
    assert!(
        stats.ready >= 5 && stats.failed == 0 && stats.pending == 0,
        "{stats:?}"
    );

    // Stand by the loop and let the autoplay delays (up to a second or two) pass.
    r.session_mut().teleport(near);
    r.play(3.0);
    let playing = match &r.app.phase {
        Some(Phase::Playing(p)) => p.sounds.playing(r.audio()),
        _ => panic!(),
    };
    assert!(playing >= 1, "{playing} sound entities playing");
    let status = r.audio().status();
    assert!(
        status.mixer.audible + status.mixer.virtualized >= 1,
        "{status:?}"
    );
    let mark = r.device.captured_frames();
    r.play(1.0);
    let near_rms = rms(&r.left()[mark..]);
    eprintln!(
        "{entities} sound entities, {playing} playing, {} audible and {} virtualized voices; rms by the loop {near_rms:.4}",
        status.mixer.audible, status.mixer.virtualized
    );
    assert!(near_rms > 0.001, "by the sound: {near_rms}");

    // Far away nothing is within any fall-off: the output falls silent.
    r.session_mut().teleport(far);
    r.play(0.5);
    let mark = r.device.captured_frames();
    r.play(1.0);
    let far_rms = rms(&r.left()[mark..]);
    eprintln!("rms far away {far_rms:.6}");
    assert!(far_rms < near_rms * 0.05, "far {far_rms} near {near_rms}");

    // Back by the loop; losing the focus silences the output, regaining it brings the sound back.
    r.session_mut().teleport(near);
    r.play(1.0);
    r.app
        .event(PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(
            false,
        )));
    r.play(0.6);
    let mark = r.device.captured_frames();
    r.play(0.5);
    assert!(rms(&r.left()[mark..]) < 1e-4, "silent without the focus");
    r.app
        .event(PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(true)));
    r.play(0.6);
    let mark = r.device.captured_frames();
    r.play(0.5);
    assert!(rms(&r.left()[mark..]) > 0.001, "and back with it");

    // The settings' volumes reach the buses.
    r.app.state.settings.master_volume = 0.25;
    r.app.state.settings.sfx_volume = 0.5;
    r.play(0.2);
    assert_eq!(r.audio().bus_volume(Bus::Master), 0.25);
    assert_eq!(r.audio().bus_volume(Bus::Sfx), 0.5);

    // Leaving the level fades every voice out and drops its sounds.
    r.app.leave_game();
    r.play(0.6);
    let stats = r.audio().bank().stats();
    assert_eq!(stats, ss2_audio::bank::BankStats::default(), "{stats:?}");
    let mark = r.device.captured_frames();
    r.play(0.4);
    assert!(rms(&r.left()[mark..]) < 1e-4, "silent after the level");
}

/// The same level on the machine's real output device (`SS2_AUDIO_DEVICE_TEST=1`; it plays through the speakers, so it does not run by
/// default): walk to a loop, fire the Colt a few times, and report what the device did. **Nobody listens to this**: it counts underruns
/// and says whether the device opened.
#[test]
fn the_level_on_the_real_device_reports_its_underruns() {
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
    app.start_level = Some("1_1_jungle".to_owned());
    let mut r = Rig {
        app,
        device: NullDevice::realtime(RATE),
    };
    r.until_playing();
    let near = {
        let session = r.session_mut();
        session
            .gameplay()
            .static_sounds()
            .iter()
            .find(|s| s.autoplay && s.loops() && s.fall_off > 20.0)
            .expect("a looping autoplay sound")
            .position
    };
    r.session_mut().teleport(near);
    let click = |pressed| -> ScriptStep {
        InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
        .into()
    };
    let started = Instant::now();
    for _ in 0..6 {
        run_script(
            &mut r.app,
            [
                click(true),
                ScriptStep::Frame,
                ScriptStep::Frame,
                click(false),
            ],
        );
        r.play(1.2);
    }
    let status = r.audio().status();
    eprintln!(
        "real device after {:.1} s: {:?}, {} underruns, mix-ahead {} ms, {} audible and {} virtualized voices, {} frames mixed",
        started.elapsed().as_secs_f32(),
        status.device,
        status.underruns,
        status.latency_ms,
        status.mixer.audible,
        status.mixer.virtualized,
        status.rendered_frames
    );
    assert!(
        matches!(status.device, ss2_audio::DeviceState::Open { .. }),
        "{:?}",
        status.device
    );
    assert!(status.mixer.audible >= 1, "{status:?}");
}

/// A scheme sound an enemy says is played at the enemy's place and reaches the output: the Zixie's `War` is one of its model scheme's alternatives
/// (`NPC_Male_War03/04`), and the captured samples have the energy envelope of the one that played (data-gated). **Nobody listens to this.**
#[test]
fn an_enemy_s_scheme_sound_reaches_the_output() {
    use crate::enemy_sound::scheme_of;
    use crate::model_sounds::event_alternatives;

    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, TEST_ROOM_ID);
    r.until_playing();
    r.play(0.5);
    assert_eq!(rms(&r.left()), 0.0, "the test room is silent");
    let params = "Content/SeriousSam2/Databases/Puppets/NPCs/Zixie_M_Plasma.ep";
    let vfs = r.app.levels.vfs().unwrap();
    let scheme = scheme_of(vfs, params).expect("the model has a sound scheme");
    let candidates: Vec<String> = event_alternatives(vfs, &scheme, "War")
        .into_iter()
        .map(|a| a.path)
        .collect();
    assert!(!candidates.is_empty());
    // Two metres in front of the listener.
    let at = {
        let camera = r.session_mut().camera();
        camera.position + camera.forward() * 2.0
    };
    let request = ss2_game::action_run::SoundRequest {
        entity: ss2_sim::EntityId::from_u64(1),
        position: at,
        scheme_id: "War".into(),
        params_path: Some(params.into()),
    };
    // The first request asks the bank for the scheme's sounds (a sound still being read is silent); once they are loaded the same one is heard.
    let vfs = r.app.levels.vfs().unwrap();
    if let Some(Phase::Playing(p)) = &mut r.app.phase {
        r.app.sound.enemy_says(&mut p.sounds, vfs, &request);
    }
    assert!(r.audio().wait_loaded(Duration::from_secs(5)));
    r.play(2.5);
    let mark = r.device.captured_frames();
    let vfs = r.app.levels.vfs().unwrap();
    let said = match &mut r.app.phase {
        Some(Phase::Playing(p)) => r.app.sound.enemy_says(&mut p.sounds, vfs, &request),
        _ => panic!("not playing"),
    };
    assert!(said, "a voice started");
    r.play(2.0);
    let out = r.left();
    let onset = out[mark..]
        .iter()
        .position(|s| s.abs() > 0.005)
        .map(|i| i + mark)
        .expect("the voice reached the output");
    let heard = &out[onset..];
    let vfs = r.app.levels.vfs().unwrap();
    let mut best = (0.0f32, String::new());
    for path in &candidates {
        let (samples, rate) = source_samples(vfs, path);
        let env_src = envelope(&samples, rate);
        let env_out = envelope(heard, RATE);
        let n = env_src.len().min(env_out.len()).min(60);
        let c = correlation(&env_out[..n], &env_src[..n]);
        if c > best.0 {
            best = (c, path.clone());
        }
    }
    eprintln!(
        "the War voice's envelope correlates {:.3} with {} (of {} alternatives)",
        best.0,
        best.1,
        candidates.len()
    );
    assert!(best.0 > 0.9, "{best:?}");
    assert!(
        heard.iter().fold(0.0f32, |m, s| m.max(s.abs())) > 0.02,
        "audible"
    );
}

/// An enemy that gets a foe says what its behaviour names: a puppet whose `.cb` speaks on `FoeAssigned` is left alone with the player in a real
/// level, sees them, and an enemy voice starts through the game's own queue (data-gated).
#[test]
fn an_enemy_that_sights_the_player_starts_a_voice() {
    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, "2_3_branchester");
    r.until_playing();
    // A puppet whose behaviour says something when it gets a foe: the level's script spawns its enemies in the first seconds.
    let says = |p: &ss2_game::entities::PuppetRuntime| {
        p.brain.as_ref().is_some_and(|b| {
            b.def.handler.lists.iter().any(|l| {
                l.moment == ss2_game::action_select::Moment::FoeAssigned
                    && l.actions.iter().any(|e| {
                        e.term.is_none()
                            && match &e.kind {
                                ss2_game::action_select::ActionKind::Act(
                                    ss2_game::enemy_attacks::AttackAction::Behavior(i),
                                ) => b
                                    .def
                                    .action(*i)
                                    .is_some_and(|a| a.class_name() == "CBAPlaySound"),
                                _ => false,
                            }
                    })
            })
        })
    };
    let mut found = None;
    for _ in 0..200 {
        r.play(0.1);
        found = r
            .session_mut()
            .gameplay()
            .alive_puppets()
            .find(|p| says(p))
            .map(|p| p.position);
        if found.is_some() {
            break;
        }
    }
    let at = found.expect("the level has an enemy that speaks when it sees the player");
    // T09-109: the character found speaks when it gets a foe, but only a puppet that may fight the
    // player gets it as one (`CanBeEnemyToMyAlignment`: an NPC placed good or semi-neutral never
    // does), so make it an enemy for this test of the voice.
    let speaker = r
        .session_mut()
        .gameplay()
        .alive_puppets()
        .find(|p| says(p))
        .map(|p| p.entity)
        .unwrap();
    r.session_mut()
        .gameplay_mut()
        .puppet_mut(speaker)
        .unwrap()
        .alignment = ss2_game::entities::Alignment::Evil;
    r.session_mut().teleport(at + Vec3::new(0.0, 1.0, 5.0));
    let mut spoke = false;
    for _ in 0..30 {
        r.play(0.1);
        spoke = match &r.app.phase {
            Some(Phase::Playing(p)) => p.sounds.enemies_playing(r.audio()) >= 1,
            _ => false,
        };
        if spoke {
            break;
        }
    }
    assert!(spoke, "no enemy voice started within 3 s");
}

/// Press and release `code` in one script.
fn tap(app: &mut App, code: ss2_platform_api::KeyCode) {
    let key = |pressed| -> ScriptStep {
        InputEvent::Key {
            key: code,
            pressed,
            repeat: false,
        }
        .into()
    };
    run_script(app, [key(true), ScriptStep::Frame, key(false)]);
}

fn mouse(app: &mut App, pressed: bool) {
    run_script(
        app,
        [InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
        .into()],
    );
}

/// The circular saw in the app (T09-015g, data-gated), in the test room on the null device: its
/// engine runs once it is in hand, a held trigger plays the cutting's start and then its loop
/// while the target in front loses ten points a ray a cut, the release plays the cutting's stop,
/// and putting the saw away silences both sources. **Nobody listens to this.**
#[test]
fn the_saw_cuts_a_target_and_its_engine_and_cutting_reach_the_output() {
    use crate::weapon_loops::SawSound;
    use ss2_platform_api::KeyCode;
    use ss2_sim::{Record, RecordValue, Transform};

    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, TEST_ROOM_ID);
    r.until_playing();
    r.play(0.5);
    let saw = |r: &Rig| match &r.app.phase {
        Some(Phase::Playing(p)) => p.sounds.saw(r.audio()),
        _ => panic!("not playing"),
    };
    // The saw is the first owned weapon.
    tap(&mut r.app, KeyCode::Digit1);
    r.play(1.5);
    let (state, playing) = saw(&r);
    assert_eq!(
        (state.engine, state.cutting),
        (SawSound::Loop, SawSound::Silent)
    );
    assert_eq!(playing, [true, false]);
    let mark = r.device.captured_frames();
    r.play(0.5);
    let idle_rms = rms(&r.left()[mark..]);
    assert!(
        idle_rms > 0.001,
        "the engine reaches the output: {idle_rms}"
    );

    // A target two metres ahead that only stands there.
    let eye = r.session_mut().camera().position;
    let ahead = r.session_mut().camera().forward();
    let at = eye + ahead * 2.0;
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(900, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(900))
    // A Kleer's parameters: its model says it is flesh.
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File("Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep".into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(2000))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(2000))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    );
    let report = r.session_mut().gameplay_mut().spawn_records(&[record]);
    let target = report.entities[0].1.expect("the target spawned");
    let health = |r: &mut Rig| r.session_mut().gameplay().puppet(target).map(|p| p.health);
    r.play(0.3);
    assert_eq!(health(&mut r), Some(2000.0), "not cut without the trigger");

    mouse(&mut r.app, true);
    r.play(0.25);
    assert_eq!(saw(&r).0.cutting, SawSound::Start, "spinning up");
    assert_eq!(health(&mut r), Some(2000.0), "nothing before full speed");
    r.play(1.5);
    let (state, playing) = saw(&r);
    assert_eq!(state.cutting, SawSound::Loop);
    assert_eq!(playing, [true, true]);
    let touching = match &r.app.phase {
        Some(Phase::Playing(p)) => p.sounds.contacts_playing(r.audio()),
        _ => panic!("not playing"),
    };
    assert!(touching > 0, "the target's surface is heard");
    let mark = r.device.captured_frames();
    r.play(0.5);
    let cutting_rms = rms(&r.left()[mark..]);
    mouse(&mut r.app, false);
    r.play(0.1);
    let cut = 2000.0 - health(&mut r).expect("still standing");
    assert_eq!(saw(&r).0.cutting, SawSound::Stop);
    eprintln!(
        "saw: {cut} health cut in about 1.5 s of cutting; rms {idle_rms:.4} idling, {cutting_rms:.4} cutting"
    );
    // 10 a ray a cut, at most 20 cuts a second and three rays.
    assert!(cut >= 150.0 && cut % 10.0 == 0.0, "{cut}");
    assert!(cutting_rms > idle_rms, "{cutting_rms} {idle_rms}");
    r.play(1.5);
    assert_eq!(
        2000.0 - health(&mut r).unwrap(),
        cut,
        "no cuts after the release"
    );

    // Away to the zap gun (key 2): both sources fall silent.
    tap(&mut r.app, KeyCode::Digit2);
    r.play(1.5);
    let (state, playing) = saw(&r);
    assert_eq!(
        (state.engine, state.cutting),
        (SawSound::Silent, SawSound::Silent)
    );
    assert_eq!(playing, [false, false]);
}

/// The beam gun in the app (T09-015h, data-gated), in the test room on the null device: after the
/// spin-up the start sound and the loop play while the target ahead loses fourteen points a tick
/// and the plasma drains, and the release stops the loop and plays the stop sound. **Nobody
/// listens to this.**
#[test]
fn the_beam_gun_burns_a_target_and_its_start_loop_and_stop_reach_the_output() {
    use ss2_game::weapon_data::AmmoKind;
    use ss2_sim::{Record, RecordValue, Transform};

    let dir = ss2_testkit::require_game_data!();
    let mut r = rig(&dir, TEST_ROOM_ID);
    r.until_playing();
    r.play(0.3);
    fn weapons(r: &mut Rig) -> &mut PlayerWeapons {
        match &mut r.app.phase {
            Some(Phase::Playing(p)) => p.weapons.as_mut().expect("an inventory"),
            _ => panic!("not playing"),
        }
    }
    // Stronger than the Colt, so receiving it switches to it.
    weapons(&mut r).receive_weapon(15);
    // Its plasma has to be there before the bring-up ends, or the empty gun is put away again;
    // the cap for it is set as the gun is equipped.
    let until = Instant::now() + Duration::from_secs(20);
    while weapons(&mut r).current() != Some(15) {
        assert!(Instant::now() < until, "the beam gun never came up");
        run_script(&mut r.app, [ScriptStep::Frame, ScriptStep::Frame]);
    }
    weapons(&mut r).ammo_mut().add(AmmoKind::Plasma, 200);
    r.play(2.0);
    assert_eq!(weapons(&mut r).current(), Some(15));

    let eye = r.session_mut().camera().position;
    let ahead = r.session_mut().camera().forward();
    let at = eye + ahead * 4.0;
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(900, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(900))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(5000))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(5000))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    );
    let report = r.session_mut().gameplay_mut().spawn_records(&[record]);
    let target = report.entities[0].1.expect("the target spawned");
    let health = |r: &mut Rig| r.session_mut().gameplay().puppet(target).map(|p| p.health);
    let playing = |r: &Rig| match &r.app.phase {
        Some(Phase::Playing(p)) => p.sounds.beam_playing(r.audio()),
        _ => panic!("not playing"),
    };
    r.play(0.3);
    assert_eq!(health(&mut r), Some(5000.0));
    assert_eq!(playing(&r), [false, false]);
    let mark = r.device.captured_frames();
    assert_eq!(rms(&r.left()[mark.saturating_sub(4_800)..]), 0.0, "quiet");

    mouse(&mut r.app, true);
    r.play(1.5);
    assert!(playing(&r)[1], "the loop");
    let mark = r.device.captured_frames();
    r.play(0.5);
    let beam_rms = rms(&r.left()[mark..]);
    let plasma = weapons(&mut r).ammo().count(AmmoKind::Plasma);
    mouse(&mut r.app, false);
    r.play(0.2);
    assert_eq!(playing(&r), [true, false], "the stop sound, no loop");
    let burnt = 5000.0 - health(&mut r).expect("still standing");
    let spent = 200 - weapons(&mut r).ammo().count(AmmoKind::Plasma);
    eprintln!(
        "beam: {burnt} health burnt and {spent} plasma spent in about 1.8 s of beam; rms {beam_rms:.4}"
    );
    assert!(burnt >= 200.0 && burnt % 14.0 == 0.0, "{burnt}");
    assert!((12..=22).contains(&spent), "{spent}");
    assert!(plasma < 200);
    assert!(beam_rms > 0.001, "{beam_rms}");
    r.play(1.5);
    assert_eq!(5000.0 - health(&mut r).unwrap(), burnt, "nothing after");
    assert_eq!(playing(&r), [false, false]);
}

/// T02-046: the audio a level keeps decoded, at its start (data-gated; run by name with `--nocapture`).
#[test]
fn measure_the_audio_a_level_keeps_decoded() {
    let dir = ss2_testkit::require_game_data!();
    for level in ["1_1_jungle", "3_2_chifang_city", "7_7_mental"] {
        let mut r = rig(&dir, level);
        r.until_playing();
        r.play(2.0);
        let bank = r.audio().bank();
        assert!(bank.wait_idle(Duration::from_secs(30)));
        let stats = bank.stats();
        let mut largest = Vec::new();
        let mut streamed = Vec::new();
        for id in (1..20_000).filter_map(ss2_audio_api::SoundId::from_raw) {
            match (bank.status(id), bank.path_of(id)) {
                (
                    Some(SoundStatus::Ready {
                        frames, channels, ..
                    }),
                    Some(path),
                ) => largest.push((frames * usize::from(channels) * 4, path)),
                (Some(SoundStatus::Streamed { .. }), Some(path)) => streamed.push(path),
                _ => {}
            }
        }
        // Measured 64 to 68 MiB: far past that, decoding on first play or 16-bit samples would be worth their cost.
        assert!(stats.decoded_bytes < 128 * 1024 * 1024, "{stats:?}");
        largest.sort_unstable_by(|a, b| b.cmp(a));
        let weapons: usize = largest
            .iter()
            .filter(|(_, p)| p.to_lowercase().contains("/sounds/weapons/"))
            .map(|(bytes, _)| bytes)
            .sum();
        eprintln!("{level}: {stats:?}; weapons {weapons} bytes; streamed {streamed:?}");
        for (bytes, path) in largest.iter().take(5) {
            eprintln!("  {bytes} {path}");
        }
    }
}
