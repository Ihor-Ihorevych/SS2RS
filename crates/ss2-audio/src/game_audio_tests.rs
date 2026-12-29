use ss2_core::math::Vec3;
use ss2_vfs::MemoryVfs;

use super::*;
use crate::{EngineConfig, NullDevice, wav};

const WAIT: Duration = Duration::from_secs(10);
const RATE: u32 = 48_000;

fn tone(rate: u32, frames: usize, level: f32) -> Vec<u8> {
    let samples: Vec<f32> = (0..frames)
        .map(|i| level * (i as f32 * 0.1).sin())
        .collect();
    wav::encode_pcm16(rate, 1, &samples).unwrap()
}

struct Rig {
    audio: GameAudio,
    device: NullDevice,
}

fn rig(files: &[(&str, Vec<u8>)], config: BankConfig) -> Rig {
    let vfs = MemoryVfs::from_files(files.iter().map(|(p, d)| (*p, d.as_slice()))).unwrap();
    let device = NullDevice::manual(RATE);
    device.set_capture(true);
    let engine = AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
    Rig {
        audio: GameAudio::new(engine, Arc::new(vfs), config),
        device,
    }
}

impl Rig {
    /// Let the device take `frames` frames, a little at a time, so the mixer thread keeps up.
    fn run(&self, frames: usize) {
        let target = self.device.captured_frames() + frames;
        let deadline = std::time::Instant::now() + WAIT;
        while self.device.captured_frames() < target && std::time::Instant::now() < deadline {
            self.device.consume(1_024);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Frames captured so far, as (left, right).
    fn captured(&self) -> (Vec<f32>, Vec<f32>) {
        let all = self.device.captured();
        (
            all.iter().step_by(2).copied().collect(),
            all.iter().skip(1).step_by(2).copied().collect(),
        )
    }
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}

#[test]
fn a_loaded_sound_plays_and_comes_out_of_the_device() {
    let mut r = rig(
        &[("beep.wav", tone(RATE, 4_800, 0.5))],
        BankConfig::default(),
    );
    let beep = r.audio.resources().sound("beep.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let voice = r.audio.play(beep, &PlayParams::sfx()).unwrap();
    assert!(r.audio.is_playing(voice));
    r.run(20_000);
    assert!(!r.audio.is_playing(voice), "a 0.1 s sound has ended");
    let (left, right) = r.captured();
    // A centred 2D voice is equal-power panned: each side gets 1/sqrt(2) of the level.
    assert!((0.34..0.36).contains(&peak(&left)), "{}", peak(&left));
    assert_eq!(peak(&left), peak(&right), "a 2D sound is centred");
}

#[test]
fn a_sound_that_is_not_there_is_silent_not_an_error() {
    let mut r = rig(&[("junk.wav", b"junk".to_vec())], BankConfig::default());
    let missing = r.audio.resources().sound("missing.wav");
    let junk = r.audio.resources().sound("junk.wav");
    assert!(r.audio.wait_loaded(WAIT));
    for sound in [missing, junk] {
        let voice = r.audio.play(sound, &PlayParams::sfx()).unwrap();
        assert!(!r.audio.is_playing(voice));
        // Stopping and moving it are no-ops too.
        r.audio.stop(voice, Duration::ZERO);
        r.audio
            .update_voice(voice, &VoiceUpdate::default())
            .unwrap();
    }
    r.run(5_000);
    assert_eq!(peak(&r.device.captured()), 0.0);
}

#[test]
fn invalid_params_are_the_one_error() {
    let mut r = rig(&[("beep.wav", tone(RATE, 480, 0.5))], BankConfig::default());
    let beep = r.audio.resources().sound("beep.wav");
    assert!(r.audio.wait_loaded(WAIT));
    assert!(
        r.audio
            .play(beep, &PlayParams::sfx().with_volume(-1.0))
            .is_err()
    );
    assert!(
        r.audio
            .update_voice(
                VoiceId(1),
                &VoiceUpdate {
                    volume: Some(f32::NAN),
                    ..Default::default()
                }
            )
            .is_err()
    );
}

#[test]
fn a_looped_voice_runs_until_stopped_with_a_fade() {
    let mut r = rig(
        &[("loop.wav", tone(RATE, 4_800, 0.5))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let voice = r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    r.run(30_000);
    assert!(
        r.audio.is_playing(voice),
        "30,000 frames of a 4,800-frame loop"
    );
    r.audio.stop(voice, Duration::from_millis(50));
    r.run(20_000);
    assert!(!r.audio.is_playing(voice));
}

#[test]
fn a_placed_voice_is_panned_by_the_listener() {
    let mut r = rig(
        &[("beep.wav", tone(RATE, 9_600, 0.5))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("beep.wav");
    assert!(r.audio.wait_loaded(WAIT));
    r.audio.set_listener(&Listener::default()).unwrap();
    // Facing -Z with +Y up, +X is to the right.
    let voice = r
        .audio
        .play(id, &PlayParams::sfx().at(Vec3::new(5.0, 0.0, 0.0)))
        .unwrap();
    assert!(r.audio.is_playing(voice));
    r.run(15_000);
    let (left, right) = r.captured();
    assert!(
        peak(&right) > 2.0 * peak(&left) && peak(&right) > 0.1,
        "left {} right {}",
        peak(&left),
        peak(&right)
    );
    assert!(
        r.audio
            .set_listener(&Listener {
                forward: Vec3::ZERO,
                ..Listener::default()
            })
            .is_err()
    );
}

#[test]
fn bus_volumes_scale_the_output_and_suspending_silences_it() {
    let mut r = rig(
        &[("loop.wav", tone(RATE, 4_800, 0.8))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    assert_eq!(r.audio.bus_volume(Bus::Master), 1.0);
    r.audio.set_bus_volume(Bus::Master, DEFAULT_MASTER_VOLUME);
    r.audio.set_bus_volume(Bus::Sfx, 0.5);
    assert_eq!(r.audio.bus_volume(Bus::Master), DEFAULT_MASTER_VOLUME);
    r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    r.run(10_000);
    let (left, _) = r.captured();
    let expect = 0.8 * 0.3 * 0.5 * std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        (peak(&left) - expect).abs() < 0.01,
        "{} vs {expect}",
        peak(&left)
    );
    r.audio.set_suspended(true);
    r.run(10_000);
    let before = r.device.captured_frames();
    r.run(10_000);
    let all = r.device.captured();
    assert_eq!(
        peak(&all[2 * before..]),
        0.0,
        "suspended: silent after the fade"
    );
    r.audio.set_suspended(false);
    r.run(10_000);
    let all = r.device.captured();
    assert!(peak(&all[all.len() - 4_000..]) > 0.05, "and back");
}

#[test]
fn music_is_one_looping_track_on_the_music_bus() {
    let mut r = rig(
        &[
            ("a.wav", tone(RATE, 4_800, 0.5)),
            ("b.wav", tone(RATE, 4_800, 0.5)),
        ],
        BankConfig::default(),
    );
    let a = r.audio.resources().sound("a.wav");
    let b = r.audio.resources().sound("b.wav");
    assert!(r.audio.wait_loaded(WAIT));
    assert_eq!(r.audio.current_music(), None);
    r.audio.play_music(a, Duration::from_millis(100));
    assert_eq!(r.audio.current_music(), Some(a));
    r.audio.play_music(a, Duration::from_millis(100));
    r.run(30_000);
    let (left, _) = r.captured();
    assert!(peak(&left) > 0.3, "it plays, and loops past its 0.1 s");
    // Music follows its own bus: muting it silences the track.
    r.audio.set_bus_volume(Bus::Music, 0.0);
    r.run(10_000);
    let before = r.device.captured_frames();
    r.run(5_000);
    assert_eq!(peak(&r.device.captured()[2 * before..]), 0.0);
    r.audio.set_bus_volume(Bus::Music, 1.0);
    r.audio.play_music(b, Duration::from_millis(100));
    assert_eq!(r.audio.current_music(), Some(b));
    r.audio.stop_music(Duration::from_millis(50));
    assert_eq!(r.audio.current_music(), None);
}

/// T06-032: a track the bank does not hold decoded is music too, streamed and looping.
#[test]
fn a_streamed_track_plays_as_music_and_loops() {
    let ogg = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/audio/vorbis_stereo.ogg"),
    )
    .unwrap();
    let config = BankConfig {
        policy: crate::decode::DeliveryPolicy {
            stream_above_decoded_bytes: 100,
            ..Default::default()
        },
    };
    let mut r = rig(&[("long.ogg", ogg)], config);
    let long = r.audio.resources().sound("long.ogg");
    assert!(r.audio.wait_loaded(WAIT));
    let Some(SoundStatus::Streamed { frames }) = r.audio.bank().status(long) else {
        panic!("held decoded");
    };
    r.audio.play_music(long, Duration::ZERO);
    assert_eq!(r.audio.current_music(), Some(long));
    let deadline = std::time::Instant::now() + WAIT;
    while peak(&r.device.captured()) < 0.05 && std::time::Instant::now() < deadline {
        r.run(1_024);
    }
    // Past its own end twice over (the file has no more than the device's rate) it is still heard.
    r.run(3 * frames.unwrap() as usize);
    let before = r.device.captured_frames();
    r.run(20_000);
    assert!(peak(&r.device.captured()[2 * before..]) > 0.05);
    r.audio.stop_music(Duration::ZERO);
    r.run(20_000);
    let before = r.device.captured_frames();
    r.run(5_000);
    assert_eq!(peak(&r.device.captured()[2 * before..]), 0.0);
}

/// T06-032: the crossfade is one: the new track comes up while the old one goes down.
#[test]
fn a_new_track_comes_up_over_the_crossfade() {
    let level = |v: f32| wav::encode_pcm16(RATE, 1, &vec![v; 4_800]).unwrap();
    let mut r = rig(
        &[("up.wav", level(0.5)), ("down.wav", level(-0.5))],
        BankConfig::default(),
    );
    let first = r.audio.resources().sound("up.wav");
    let second = r.audio.resources().sound("down.wav");
    assert!(r.audio.wait_loaded(WAIT));
    r.audio.play_music(first, Duration::from_secs(1));
    r.run(20_000);
    let (left, _) = r.captured();
    let full = 0.5;
    let heard = left.iter().position(|s| *s > 0.0).unwrap();
    assert!(
        left[heard + 4_800] > 0.98 * full,
        "the first track starts at its level"
    );
    r.audio.play_music(second, Duration::from_secs(1));
    r.run(RATE as usize * 2);
    let (left, _) = r.captured();
    let end = left.iter().rposition(|s| *s > 0.98 * full).unwrap();
    let at = |ms: usize| left[end + ms * RATE as usize / 1_000];
    // Equal and opposite levels: half way through they cancel out, at the end only the new one is left.
    assert!((0.3 * full..0.7 * full).contains(&at(250)), "{}", at(250));
    assert!(at(500).abs() < 0.1 * full, "{}", at(500));
    assert!(at(1_200) < -0.98 * full, "{}", at(1_200));
}

#[test]
fn ending_a_level_stops_the_voices_and_drops_the_sounds() {
    let mut r = rig(
        &[("loop.wav", tone(RATE, 4_800, 0.5))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let voice = r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    r.audio.play_music(id, Duration::ZERO);
    r.run(5_000);
    r.audio.end_level(Duration::from_millis(20));
    r.run(10_000);
    assert!(!r.audio.is_playing(voice));
    assert_eq!(r.audio.current_music(), None);
    let after = r.audio.play(id, &PlayParams::sfx()).unwrap();
    assert!(!r.audio.is_playing(after), "the old id is dead");
    // A new level resolves again and plays again.
    let again = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let voice = r.audio.play(again, &PlayParams::sfx()).unwrap();
    assert!(r.audio.is_playing(voice));
}

fn placed(r: &Rig) -> usize {
    r.audio
        .sizes()
        .into_iter()
        .find(|(name, _)| *name == "audio voices placed")
        .map(|(_, n)| n)
        .unwrap()
}

/// T06-091: the table of placed voices is pruned once a frame (the listener's), not by every play, which asked the engine about
/// each voice in it under the lock the engine's thread shares.
#[test]
fn the_placed_voices_are_pruned_once_a_frame_and_stay_bounded_between_frames() {
    let mut r = rig(&[("beep.wav", tone(RATE, 96, 0.5))], BankConfig::default());
    let id = r.audio.resources().sound("beep.wav");
    assert!(r.audio.wait_loaded(WAIT));
    r.audio.set_listener(&Listener::default()).unwrap();
    for _ in 0..3 {
        for _ in 0..20 {
            r.audio.play(id, &PlayParams::sfx()).unwrap();
        }
        r.run(2_000);
    }
    assert_eq!(placed(&r), 60, "every play is noted, none asks the engine");
    r.audio.set_listener(&Listener::default()).unwrap();
    assert_eq!(placed(&r), 0, "the frame prunes the ones that ended");
    // No frame at all (the menus): the table still does not grow without bound.
    for _ in 0..5 {
        for _ in 0..200 {
            r.audio.play(id, &PlayParams::ui()).unwrap();
        }
        r.run(2_000);
    }
    assert!(placed(&r) < 700, "{}", placed(&r));
}

/// T06-091: leaving a level cut the click of the very command (an interface sound), which is not the level's.
#[test]
fn ending_a_level_leaves_the_interface_sounds_alone() {
    let mut r = rig(
        &[("loop.wav", tone(RATE, 4_800, 0.5))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let level = r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    let ui = r.audio.play(id, &PlayParams::ui().looped()).unwrap();
    r.run(5_000);
    r.audio.end_level(Duration::from_millis(20));
    r.run(10_000);
    assert!(!r.audio.is_playing(level), "the level's voice is gone");
    assert!(r.audio.is_playing(ui), "the click goes on");
    // The same when the same level begins again.
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let again = r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    r.run(2_000);
    assert!(r.audio.is_playing(again));
    r.audio.stop_level(Duration::from_millis(20));
    r.run(10_000);
    assert!(!r.audio.is_playing(again));
    assert!(r.audio.is_playing(ui));
}

/// T02-049: the same level begins again: it is as silent as at a level's end, and what it had read plays at once.
#[test]
fn a_level_that_begins_again_is_silent_and_keeps_its_sounds() {
    let mut r = rig(
        &[("loop.wav", tone(RATE, 4_800, 0.5))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let voice = r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    r.audio.play_music(id, Duration::ZERO);
    r.run(5_000);
    r.audio.stop_level(Duration::from_millis(20));
    r.run(10_000);
    assert!(!r.audio.is_playing(voice));
    assert_eq!(r.audio.current_music(), None);
    assert_eq!(r.audio.resources().sound("loop.wav"), id);
    let voice = r.audio.play(id, &PlayParams::sfx()).unwrap();
    assert!(r.audio.is_playing(voice), "nothing to wait for");
}

/// A real sound of the install through `GameAudio` to the captured device output (data-gated): present, the right length, and the
/// shape of the decoded source (the engine resamples 44.1 kHz to the device's 48 kHz).
#[test]
fn a_game_sound_through_game_audio_matches_its_decoded_source() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = "content/serioussam2/sounds/weapons/autoshotgun/autoshotgun_fire05.wav";
    let source = crate::decode::decode(
        &ss2_vfs::Vfs::read(&vfs, &ss2_vfs::VfsPath::new(path).unwrap()).unwrap(),
    )
    .unwrap();
    let device = NullDevice::manual(RATE);
    device.set_capture(true);
    let engine = AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
    let mut audio = GameAudio::new(engine, Arc::new(vfs), BankConfig::default());
    let id = audio.resources().sound(path);
    assert!(audio.wait_loaded(WAIT));
    let voice = audio.play(id, &PlayParams::sfx()).unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    while audio.is_playing(voice) && std::time::Instant::now() < deadline {
        device.consume(2_048);
        std::thread::sleep(Duration::from_millis(1));
    }
    device.consume(4_096);
    let out = device.captured();
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    // The mixer's own 44.1 kHz rate to the device's 48 kHz: the voice's length in device frames.
    let expect_frames =
        (source.frames() as f64 * f64::from(RATE) / f64::from(source.rate)) as usize;
    let first = left.iter().position(|s| s.abs() > 1e-4).expect("sound");
    let last = left.iter().rposition(|s| s.abs() > 1e-4).unwrap();
    assert!(
        (last - first).abs_diff(expect_frames) < expect_frames / 20,
        "{} frames out vs {expect_frames}",
        last - first
    );
    // Correlate the output's 100 Hz-ish envelope with the source's: both are the same shot.
    let window = 480usize;
    let env_out: Vec<f32> = left[first..]
        .chunks(window)
        .take(expect_frames / window)
        .map(|c| c.iter().map(|s| s * s).sum::<f32>())
        .collect();
    let per_src = (window as f64 * f64::from(source.rate) / f64::from(RATE)) as usize;
    let env_src: Vec<f32> = source
        .samples
        .chunks(per_src)
        .take(env_out.len())
        .map(|c| c.iter().map(|s| s * s).sum::<f32>())
        .collect();
    let n = env_out.len().min(env_src.len());
    let corr = correlation(&env_out[..n], &env_src[..n]);
    assert!(corr > 0.98, "envelope correlation {corr}");
}

fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    sab / (saa.sqrt() * sbb.sqrt())
}

#[test]
fn the_sounding_voices_are_listed_with_their_files_and_places() {
    let mut r = rig(
        &[("loop.wav", tone(RATE, 4_800, 0.5))],
        BankConfig::default(),
    );
    let id = r.audio.resources().sound("loop.wav");
    assert!(r.audio.wait_loaded(WAIT));
    let params = PlayParams {
        spatial: Some(ss2_audio_api::Spatial::at(Vec3::X)),
        ..PlayParams::sfx().looped()
    };
    let placed = r.audio.play(id, &params).unwrap();
    let flat = r.audio.play(id, &PlayParams::sfx().looped()).unwrap();
    let moved = VoiceUpdate {
        position: Some(Vec3::Y),
        ..VoiceUpdate::default()
    };
    r.audio.update_voice(placed, &moved).unwrap();
    r.audio.update_voice(flat, &moved).unwrap();
    let heard = r.audio.sounding();
    assert_eq!(heard.len(), 2);
    assert_eq!((heard[0].voice, heard[0].position), (placed, Some(Vec3::Y)));
    assert_eq!((heard[1].voice, heard[1].position), (flat, None));
    assert!(heard[0].path.ends_with("loop.wav"), "{}", heard[0].path);
    r.audio.stop(placed, Duration::ZERO);
    r.run(20_000);
    assert_eq!(r.audio.sounding().len(), 1);
}
/// Files that are not read before the gate opens.
struct Gate(std::sync::Mutex<bool>, std::sync::Condvar);

impl Gate {
    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
}

struct SlowVfs(MemoryVfs, Arc<Gate>);

impl Vfs for SlowVfs {
    fn stat(&self, p: &VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
        self.0.stat(p)
    }
    fn open(&self, p: &VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
        let mut open = self.1.0.lock().unwrap();
        while !*open {
            open = self.1.1.wait(open).unwrap();
        }
        self.0.open(p)
    }
    fn list(&self, p: &VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
        self.0.list(p)
    }
}

/// `hum.wav` (0.1 s), read only once the gate is open.
fn slow_rig() -> (Rig, Arc<Gate>) {
    let gate = Arc::new(Gate(
        std::sync::Mutex::new(false),
        std::sync::Condvar::new(),
    ));
    let hum = tone(RATE, 4_800, 0.5);
    let vfs = MemoryVfs::from_files([("hum.wav", hum.as_slice())]).unwrap();
    let device = NullDevice::manual(RATE);
    let engine = AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
    let vfs = Arc::new(SlowVfs(vfs, Arc::clone(&gate)));
    let audio = GameAudio::new(engine, vfs, BankConfig::default());
    (Rig { audio, device }, gate)
}

/// T06-069: the first sound of its kind was lost when its file had not been read yet.
#[test]
fn a_sound_still_being_read_plays_when_it_is_there() {
    let (mut r, gate) = slow_rig();
    let hum = r.audio.resources().sound("hum.wav");
    let place = Vec3::new(1.0, 0.0, 0.0);
    let looped = PlayParams::sfx().looped();
    let kept = r.audio.play(hum, &looped.at(place)).unwrap();
    let ended = r.audio.play(hum, &looped).unwrap();
    let once = r.audio.play(hum, &PlayParams::sfx()).unwrap();
    assert!(r.audio.is_playing(kept), "its owner need not ask again");
    // What its owner does meanwhile counts.
    r.audio.stop(ended, Duration::ZERO);
    let moved = VoiceUpdate {
        position: Some(place * 2.0),
        ..VoiceUpdate::default()
    };
    r.audio.update_voice(kept, &moved).unwrap();
    assert!(!r.audio.is_playing(ended));
    assert_eq!(r.audio.sounding(), []);

    gate.open();
    assert!(r.audio.wait_loaded(WAIT));
    r.audio.set_listener(&Listener::default()).unwrap();
    assert!(r.audio.is_playing(kept) && !r.audio.is_playing(ended));
    assert!(r.audio.is_playing(once), "it came within a moment");
    let places: Vec<_> = r.audio.sounding().iter().map(|s| s.position).collect();
    assert_eq!(
        places,
        [Some(place * 2.0), None],
        "each once, where it is now"
    );
    // From now on it is as any other voice.
    r.audio.stop(kept, Duration::ZERO);
    r.run(20_000);
    assert!(!r.audio.is_playing(kept) && !r.audio.is_playing(once));
}

/// T06-069: what the game before still waited for does not start in the next one, whether that is in the same level or not.
#[test]
fn what_waits_for_its_file_ends_with_the_level() {
    for again in [true, false] {
        let (mut r, gate) = slow_rig();
        let hum = r.audio.resources().sound("hum.wav");
        let voice = r.audio.play(hum, &PlayParams::sfx().looped()).unwrap();
        assert!(r.audio.is_playing(voice));
        if again {
            r.audio.stop_level(Duration::ZERO);
        } else {
            r.audio.end_level(Duration::ZERO);
        }
        assert!(!r.audio.is_playing(voice));
        gate.open();
        assert!(r.audio.wait_loaded(WAIT));
        r.audio.set_listener(&Listener::default()).unwrap();
        assert_eq!(r.audio.sounding(), []);
    }
}

/// T06-069: a tool hears what is asked for, played or not.
#[test]
fn the_journal_tells_every_play_and_only_when_asked() {
    let mut r = rig(&[("beep.wav", tone(RATE, 480, 0.5))], BankConfig::default());
    let beep = r.audio.resources().sound("beep.wav");
    let missing = r.audio.resources().sound("missing.wav");
    assert!(r.audio.wait_loaded(WAIT));
    r.audio.play(beep, &PlayParams::sfx()).unwrap();
    assert_eq!(r.audio.take_journal(), []);
    r.audio.set_journal(true);
    let voice = r.audio.play(beep, &PlayParams::ui()).unwrap();
    r.audio.play(missing, &PlayParams::sfx()).unwrap();
    let told = r.audio.take_journal();
    assert_eq!(told.len(), 2);
    assert_eq!((told[0].path.as_str(), told[0].voice), ("beep.wav", voice));
    assert_eq!(told[0].params, PlayParams::ui());
    assert!(matches!(told[1].file, Some(SoundStatus::Failed(_))));
    assert_eq!(r.audio.take_journal(), []);
    let asked = r.audio.bank().asked();
    assert_eq!(
        asked.keys().collect::<Vec<_>>(),
        ["beep.wav", "missing.wav"]
    );
}
