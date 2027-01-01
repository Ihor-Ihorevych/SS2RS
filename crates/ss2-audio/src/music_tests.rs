use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ss2_vfs::MemoryVfs;

use super::*;
use crate::device::NullDevice;
use crate::engine::EngineConfig;
use crate::stream::OggDecoder;

const CENTRE: f32 = 1.0;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audio")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn decoded(bytes: &[u8]) -> Vec<f32> {
    OggDecoder::open(Box::new(Cursor::new(bytes.to_vec())))
        .unwrap()
        .decode_all()
        .unwrap()
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

struct Rig {
    device: NullDevice,
    engine: AudioEngine,
    player: MusicPlayer,
    stereo: Vec<f32>,
}

fn rig() -> Rig {
    let a = fixture("vorbis_stereo.ogg");
    let b = fixture("vorbis_mono.ogg");
    let stereo = decoded(&a);
    let vfs: Arc<dyn Vfs> = Arc::new(
        MemoryVfs::from_files([("music/a.ogg", &a[..]), ("music/b.ogg", &b[..])]).unwrap(),
    );
    let device = NullDevice::manual(44_100);
    device.set_capture(true);
    let engine = AudioEngine::start_null(EngineConfig::default(), &device).unwrap();
    assert!(engine.wait_ready(Duration::from_secs(5)));
    let player = MusicPlayer::new(vfs, StreamConfig::default()).unwrap();
    Rig {
        device,
        engine,
        player,
        stereo,
    }
}

impl Rig {
    /// Let the device play `frames` frames (the mixer thread renders them as the device takes them).
    fn play(&self, frames: usize) {
        let target = self.device.captured_frames() + frames;
        wait_for("the device to play", || {
            self.device.consume(256);
            self.device.captured_frames() >= target
        });
    }

    fn wait_stream(&self, slot: usize, queued: u64) {
        wait_for("the stream to fill", || {
            self.player
                .stream(slot)
                .is_some_and(|h| h.status().queued_frames > queued)
        });
    }
}

fn slot(path: &str, generation: u32, gain: f32) -> MusicSlot {
    MusicSlot {
        path: Some(path.to_owned()),
        generation,
        paused: false,
        gain,
        looped: true,
    }
}

/// T06-091: a looped track whose stream fails (a file that cannot be read) was silent for the level with no word. It is tried once
/// more, and when that fails too it is given up on, and said to be lost.
#[test]
fn a_looped_track_that_fails_is_tried_once_more_and_then_counted_as_lost() {
    let mut rig = rig();
    let slots = [slot("music/nope.ogg", 1, 1.0)];
    rig.player.update(&rig.engine, &slots);
    let first = rig.player.voice(0).expect("started");
    let mut seen = vec![first];
    let end = Instant::now() + Duration::from_secs(10);
    // Frames go by (the mixer thread notices the failed stream) and the player is asked every frame, as the game does.
    while rig.player.stats().lost == 0 {
        assert!(Instant::now() < end, "never counted as lost");
        rig.play(512);
        rig.player.update(&rig.engine, &slots);
        let now = rig.player.voice(0).expect("the slot still has its voice");
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    assert_eq!(seen.len(), 2, "one more try, not more: {seen:?}");
    for _ in 0..20 {
        rig.play(256);
        rig.player.update(&rig.engine, &slots);
    }
    assert_eq!(
        rig.player.voice(0),
        seen.last().copied(),
        "and no more tries"
    );
    assert_eq!(rig.player.stats().lost, 1);
    // A new track for the slot starts afresh.
    let better = [slot("music/a.ogg", 2, 1.0)];
    rig.player.update(&rig.engine, &better);
    rig.wait_stream(0, 1_000);
    assert_eq!(rig.player.stats().lost, 0);
    assert!(rig.player.update(&rig.engine, &better).is_empty());
}

/// T06-093: a level that starts behind a window without the focus starts its music while the sound is held. The track was taken
/// for a one-shot nobody heard in time and dropped after two seconds, twice, and the level had no music from then on.
#[test]
fn a_track_that_starts_while_the_sound_is_held_waits_for_as_long_as_it_takes() {
    let mut rig = rig();
    rig.engine.set_suspended(true);
    rig.play(4_096);
    let slots = [slot("music/a.ogg", 1, 1.0)];
    rig.player.update(&rig.engine, &slots);
    let voice = rig.player.voice(0);
    rig.wait_stream(0, 4_096);
    // Three seconds.
    for _ in 0..30 {
        rig.play(4_410);
        rig.player.update(&rig.engine, &slots);
    }
    assert_eq!(rig.player.voice(0), voice, "the same voice waits");
    assert_eq!(rig.player.stats().lost, 0);
    let before = rig.device.captured_frames();
    rig.engine.set_suspended(false);
    rig.play(8_192);
    assert!(
        rig.device.captured()[before * 2..]
            .iter()
            .any(|s| s.abs() > 0.01),
        "and it is heard when the sound is back"
    );
}

fn first_sound(captured: &[f32]) -> usize {
    captured
        .chunks(2)
        .position(|f| f[0] != 0.0 || f[1] != 0.0)
        .expect("not silent")
}

#[test]
fn a_started_slot_plays_its_track_at_its_gain() {
    let mut rig = rig();
    let slots = [slot("Music/A.OGG", 1, 0.5), MusicSlot::default()];
    rig.player.update(&rig.engine, &slots);
    // In pieces: on a busy machine the decoder may not keep up with a device that never pauses.
    for _ in 0..10 {
        rig.wait_stream(0, 4_096);
        rig.play(2_000);
    }
    let out = rig.device.captured();
    let start = first_sound(&out);
    let frames = rig.stereo.len() / 2;
    // After the first block's ramp, the output is the file at half gain on the music bus (full), centred.
    for f in 512..8_000usize {
        let k = f % frames;
        let want = rig.stereo[k * 2] * 0.5 * CENTRE;
        assert!((out[(start + f) * 2] - want).abs() < 1e-5, "frame {f}");
    }
    assert_eq!(rig.player.stats().streams, 1);
    assert_eq!(rig.player.stats().underruns, 0);
}

#[test]
fn a_new_generation_cuts_the_old_track_and_starts_again_from_the_beginning() {
    let mut rig = rig();
    rig.player
        .update(&rig.engine, &[slot("music/a.ogg", 1, 1.0)]);
    rig.wait_stream(0, 4_096);
    rig.play(3_000);
    let first_voice = rig.player.voice(0).unwrap();
    rig.player
        .update(&rig.engine, &[slot("music/a.ogg", 2, 1.0)]);
    let second_voice = rig.player.voice(0).unwrap();
    assert_ne!(first_voice, second_voice);
    wait_for("the old voice to end", || {
        rig.play(256);
        !rig.engine.is_playing(first_voice)
    });
    // The same generation again changes nothing.
    rig.player
        .update(&rig.engine, &[slot("music/a.ogg", 2, 1.0)]);
    assert_eq!(rig.player.voice(0), Some(second_voice));
}

#[test]
fn a_held_slot_takes_nothing_from_its_stream_and_resumes_where_it_was() {
    let mut rig = rig();
    rig.player
        .update(&rig.engine, &[slot("music/a.ogg", 1, 1.0)]);
    rig.wait_stream(0, 8_192);
    rig.play(2_000);
    let mut held = slot("music/a.ogg", 1, 1.0);
    held.paused = true;
    rig.player.update(&rig.engine, &[held.clone()]);
    // What the mixer rendered ahead of the device (40 ms or more) plays out first.
    rig.play(6_000);
    let taken = rig.player.stream(0).unwrap().status().consumed_frames;
    let before = rig.device.captured_frames();
    rig.play(8_192);
    assert_eq!(
        rig.player.stream(0).unwrap().status().consumed_frames,
        taken
    );
    let out = rig.device.captured();
    assert!(
        out[(before + 64) * 2..].iter().all(|s| *s == 0.0),
        "a held track is silent"
    );
    assert_eq!(rig.player.stats().held, 1);
    held.paused = false;
    rig.player.update(&rig.engine, &[held]);
    rig.play(4_096);
    let out = rig.device.captured();
    assert!(
        out[(before + 8_192 + 3_000) * 2..]
            .iter()
            .any(|s| s.abs() > 0.01),
        "and it plays again"
    );
}

#[test]
fn a_track_that_does_not_loop_reports_its_end_once() {
    let mut rig = rig();
    let mut s = slot("music/b.ogg", 1, 1.0);
    s.looped = false;
    assert!(rig.player.update(&rig.engine, &[s.clone()]).is_empty());
    let mut reported = Vec::new();
    wait_for("the end of the track", || {
        rig.play(256);
        reported.extend(rig.player.update(&rig.engine, &[s.clone()]));
        !reported.is_empty()
    });
    assert_eq!(reported, vec![0]);
    rig.play(2_048);
    assert!(rig.player.update(&rig.engine, &[s]).is_empty(), "only once");
}

#[test]
fn a_track_that_cannot_be_read_is_silent_and_a_non_looping_one_ends() {
    let mut rig = rig();
    let mut s = slot("music/nothing.ogg", 1, 1.0);
    s.looped = false;
    let mut reported = Vec::new();
    wait_for("the end", || {
        rig.play(256);
        reported.extend(rig.player.update(&rig.engine, &[s.clone()]));
        !reported.is_empty()
    });
    assert!(rig.device.captured().iter().all(|v| *v == 0.0));
}

#[test]
fn stop_all_silences_the_music_and_forgets_the_slots() {
    let mut rig = rig();
    rig.player.update(
        &rig.engine,
        &[slot("music/a.ogg", 1, 1.0), slot("music/b.ogg", 1, 1.0)],
    );
    rig.wait_stream(0, 4_096);
    rig.wait_stream(1, 4_096);
    rig.play(2_000);
    assert_eq!(rig.player.stats().streams, 2);
    rig.player.stop_all(&rig.engine, 20.0);
    assert_eq!(rig.player.stats().streams, 0);
    rig.play(4_096);
    let before = rig.device.captured_frames();
    rig.play(2_048);
    assert!(
        rig.device.captured()[before * 2..]
            .iter()
            .all(|s| *s == 0.0)
    );
    // The next level's first generation starts again.
    rig.player
        .update(&rig.engine, &[slot("music/a.ogg", 1, 1.0)]);
    assert_eq!(rig.player.stats().streams, 1);
}

#[test]
fn the_music_bus_volume_and_the_suspend_apply_to_the_music() {
    use ss2_audio_api::Bus;
    let mut rig = rig();
    rig.engine.set_bus_volume(Bus::Music, 0.25);
    rig.player
        .update(&rig.engine, &[slot("music/a.ogg", 1, 1.0)]);
    rig.wait_stream(0, 4_096);
    rig.play(6_000);
    let out = rig.device.captured();
    let start = first_sound(&out);
    let frames = rig.stereo.len() / 2;
    for f in 512..2_000usize {
        let want = rig.stereo[(f % frames) * 2] * 0.25 * CENTRE;
        assert!((out[(start + f) * 2] - want).abs() < 1e-5, "frame {f}");
    }
    rig.engine.set_suspended(true);
    rig.play(6_000);
    let before = rig.device.captured_frames();
    rig.play(2_048);
    assert!(
        rig.device.captured()[before * 2..]
            .iter()
            .all(|s| s.abs() < 1e-6),
        "suspended is silent"
    );
    rig.engine.set_suspended(false);
    rig.play(4_096);
    assert!(
        rig.device.captured()[(before + 2_048) * 2..]
            .iter()
            .any(|s| s.abs() > 0.001),
        "and it comes back"
    );
}
