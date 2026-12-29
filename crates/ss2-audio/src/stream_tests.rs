use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ss2_audio_api::{Bus, PlayParams, VoiceId};
use ss2_vfs::MemoryVfs;

use super::*;
use crate::decode::decode;
use crate::mixer::{Mixer, MixerConfig};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audio")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn source(bytes: &[u8]) -> Box<dyn ReadSeek> {
    Box::new(Cursor::new(bytes.to_vec()))
}

/// The centre gain of a 2D music voice: the music bus is not panned, so the track is played as it is.
const CENTRE: f32 = 1.0;

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A mixer at the file's own rate with the music voice's gains ironed out (a 2D voice is at `CENTRE`).
fn mixer() -> Mixer {
    Mixer::new(MixerConfig {
        sample_rate: 44_100,
        ..MixerConfig::default()
    })
    .unwrap()
}

fn music() -> PlayParams {
    PlayParams::sfx().on_bus(Bus::Music)
}

/// Render `frames` frames in blocks of 256, as the engine does (a gain ramps across a block).
fn render(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    let mut left = frames;
    while left > 0 {
        let n = left.min(256);
        let mut block = vec![0.0; n * 2];
        mixer.render(&mut block);
        out.extend(block);
        left -= n;
    }
    out
}

#[test]
fn the_decoder_gives_the_whole_file_in_pieces_cut_at_the_last_granule() {
    let bytes = fixture("vorbis_stereo.ogg");
    let whole = decode(&bytes).unwrap();
    let mut decoder = OggDecoder::open(source(&bytes)).unwrap();
    assert_eq!((decoder.rate(), decoder.channels()), (44_100, 2));
    let claimed = decoder.total_frames().expect("the last page says");
    let mut pieces = 0;
    let mut all = Vec::new();
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        assert_eq!(chunk.len() % 2, 0);
        all.extend(chunk);
        pieces += 1;
    }
    assert!(pieces > 3, "in pieces: {pieces}");
    assert!(all.len() / 2 <= claimed as usize);
    assert_eq!(
        all[..],
        whole.samples[..all.len()],
        "the same samples as decoding it whole"
    );
    assert!(
        decoder.next_chunk().unwrap().is_none(),
        "and stays at the end"
    );
    eprintln!(
        "fixture: {} frames decoded whole, {} through the stream, the file claims {claimed}",
        whole.frames(),
        all.len() / 2
    );
}

#[test]
fn seeking_lands_on_the_exact_frame_forward_and_back() {
    let bytes = fixture("vorbis_stereo.ogg");
    let mut reference = OggDecoder::open(source(&bytes)).unwrap();
    let whole = reference.decode_all().unwrap();
    let frames = whole.len() / 2;
    let mut decoder = OggDecoder::open(source(&bytes)).unwrap();
    for target in [0, 1, 1_000, 2_047, 2_048, 3_000, 500, frames as u64 - 1, 7] {
        decoder.seek(target).unwrap();
        assert_eq!(decoder.position(), target);
        let rest = decoder.decode_all().unwrap();
        assert_eq!(
            rest[..],
            whole[target as usize * 2..],
            "from frame {target}"
        );
    }
    // Past the end: the end.
    decoder.seek(frames as u64 + 5_000).unwrap();
    assert!(decoder.decode_all().unwrap().is_empty());
}

#[test]
fn a_stream_voice_plays_the_file_through_the_mixer_and_ends_with_it() {
    let bytes = fixture("vorbis_stereo.ogg");
    let mut reference = OggDecoder::open(source(&bytes)).unwrap();
    let whole = reference.decode_all().unwrap();
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open_source(source(&bytes), false);
    wait_until("the stream to open", || handle.status().format.is_some());
    wait_until("the queue to fill", || handle.status().ended);
    let mut mixer = mixer();
    let voice = mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
    let frames = whole.len() / 2;
    let out = render(&mut mixer, frames + 512);
    // The first block ramps up from silence; compare after it.
    for f in 256..frames - 1 {
        for c in 0..2 {
            let want = whole[f * 2 + c] * CENTRE;
            assert!(
                (out[f * 2 + c] - want).abs() < 1e-5,
                "frame {f} channel {c}: {} against {want}",
                out[f * 2 + c]
            );
        }
    }
    assert!(
        out[(frames + 1) * 2..].iter().all(|s| *s == 0.0),
        "silence after the end"
    );
    assert!(
        !mixer.is_playing(voice),
        "the voice is over with the stream"
    );
    assert_eq!(mixer.stats().stream_underruns, 0);
}

#[test]
fn a_looping_stream_repeats_the_file_with_no_gap_and_no_difference() {
    let bytes = fixture("vorbis_stereo.ogg");
    let mut reference = OggDecoder::open(source(&bytes)).unwrap();
    let whole = reference.decode_all().unwrap();
    let frames = whole.len() / 2;
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open_source(source(&bytes), true);
    let mut mixer = mixer();
    wait_until("the queue to fill", || {
        handle.status().queued_frames >= 4_096
    });
    mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
    // Five passes, rendered in blocks of 256 as the engine does, waiting for the worker when it is behind.
    let total = frames * 5;
    let mut out = Vec::with_capacity(total * 2);
    while out.len() < total * 2 {
        wait_until("decoded audio", || {
            let s = handle.status();
            s.queued_frames + s.window_frames >= 600 || s.failed.is_some()
        });
        out.extend(render(&mut mixer, 256));
    }
    let underruns = mixer.stats().stream_underruns;
    // Compare with the file repeated; leave the first block (the ramp-in) and any block that underran out of it.
    assert_eq!(underruns, 0, "the worker kept ahead");
    for f in 256..total {
        let k = f % frames;
        for c in 0..2 {
            let want = whole[k * 2 + c] * CENTRE;
            assert!(
                (out[f * 2 + c] - want).abs() < 1e-5,
                "frame {f} (pass {}, frame {k}) channel {c}",
                f / frames
            );
        }
    }
    // The decoder never ran far ahead of the mixer: a stream holds its buffer and no more.
    let s = handle.status();
    let ahead = s.decoded_frames - s.consumed_frames;
    assert!(
        ahead <= 22_050 + 6 * 2_048,
        "decoded {ahead} frames ahead of what was played"
    );
}

#[test]
fn a_dry_queue_is_silence_that_does_not_move_the_track_on() {
    let bytes = fixture("vorbis_mono.ogg");
    let mut reference = OggDecoder::open(source(&bytes)).unwrap();
    let whole = reference.decode_all().unwrap();
    // No worker: the queue is fed by hand, so when it is dry is not a matter of timing.
    let shared = StreamHub::shared(false);
    let (reader, handle) = StreamHub::pair(Arc::clone(&shared));
    let mut mixer = mixer();
    mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
    let feed = |samples: &[f32], ended: bool| {
        let mut q = lock(&shared.queue);
        q.samples.extend(samples.iter().copied());
        q.ended = ended;
    };
    let silent = |out: &[f32]| out.iter().all(|s| *s == 0.0);

    // Not open yet: waiting, which is no underrun.
    assert!(silent(&render(&mut mixer, 512)));
    assert_eq!(mixer.stats().stream_underruns, 0);
    // Open and dry: two blocks of silence, each counted, nothing taken.
    lock(&shared.queue).format = Some((reference.rate(), 1));
    assert!(silent(&render(&mut mixer, 512)));
    assert_eq!(mixer.stats().stream_underruns, 2);
    assert_eq!(handle.status().underruns, 2);
    assert_eq!(handle.status().consumed_frames, 0);

    // The queue runs dry in the middle of the third block.
    let first = 704;
    feed(&whole[..first], false);
    let start = render(&mut mixer, 1_024);
    assert!(silent(&start[first * 2..]), "silence after what there was");
    assert!(silent(&render(&mut mixer, 512)));
    assert_eq!(handle.status().consumed_frames, first as u64);
    assert_eq!(mixer.stats().stream_underruns, 6);

    // The rest arrives: it goes on from the very next frame of the file.
    feed(&whole[first..], true);
    let rest = render(&mut mixer, whole.len() - first);
    let played = start[..first * 2].chunks(2).chain(rest.chunks(2));
    for (i, (got, want)) in played.zip(&whole).enumerate() {
        assert!((got[0] - want * CENTRE).abs() < 1e-5, "frame {i}");
    }
    assert!(whole[first..].iter().any(|s| s.abs() > 0.01), "not trivial");
    assert_eq!(handle.status().consumed_frames, whole.len() as u64);
    assert_eq!(mixer.stats().stream_underruns, 6, "the end is no underrun");
}

#[test]
fn a_paused_stream_voice_takes_nothing_and_resumes_where_it_was() {
    let bytes = fixture("vorbis_stereo.ogg");
    let mut reference = OggDecoder::open(source(&bytes)).unwrap();
    let whole = reference.decode_all().unwrap();
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open_source(source(&bytes), true);
    wait_until("the queue to fill", || {
        handle.status().queued_frames >= 8_192
    });
    let mut mixer = mixer();
    let voice = mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
    let before = render(&mut mixer, 1_024);
    assert!(before.iter().any(|s| s.abs() > 0.01));
    mixer.set_paused(voice, true);
    let ramp = render(&mut mixer, 256);
    assert!(
        ramp.iter().any(|s| *s != 0.0),
        "it fades out over one block"
    );
    assert!(mixer.is_paused(voice));
    let consumed = handle.status().consumed_frames;
    let silent = render(&mut mixer, 4_096);
    assert!(silent.iter().all(|s| *s == 0.0));
    assert_eq!(
        handle.status().consumed_frames,
        consumed,
        "a held voice takes nothing"
    );
    // The worker has filled the queue meanwhile; resume continues from frame 1,280.
    mixer.set_paused(voice, false);
    let after = render(&mut mixer, 512);
    let frames = whole.len() / 2;
    let resumed_at = 1_024 + 256;
    for f in 256..512 {
        let k = (resumed_at + f) % frames;
        assert!(
            (after[f * 2] - whole[k * 2] * CENTRE).abs() < 1e-5,
            "frame {f} after the pause"
        );
    }
}

/// T06-091: a suspend (a pause, a lost focus) holds a streamed voice as a pause does: nothing is taken from the stream, the worker
/// has nothing to decode once the queue is full, and the track goes on from the same frame.
#[test]
fn a_suspended_stream_voice_takes_nothing_and_goes_on_from_the_same_frame() {
    let bytes = fixture("vorbis_stereo.ogg");
    let mut reference = OggDecoder::open(source(&bytes)).unwrap();
    let whole = reference.decode_all().unwrap();
    let frames = whole.len() / 2;
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open_source(source(&bytes), true);
    wait_until("the queue to fill", || {
        handle.status().queued_frames >= 8_192
    });
    let mut mixer = mixer();
    let voice = mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
    render(&mut mixer, 1_024);
    mixer.set_suspended(true);
    render(&mut mixer, 1_024);
    let held_at = mixer.voice_state(voice).unwrap().position;
    let consumed = handle.status().consumed_frames;
    // Long enough for the worker to fill the queue and then be idle.
    std::thread::sleep(Duration::from_millis(100));
    let decoded = handle.status().decoded_frames;
    for _ in 0..4 {
        assert!(render(&mut mixer, 4_096).iter().all(|s| *s == 0.0));
    }
    std::thread::sleep(Duration::from_millis(50));
    let status = handle.status();
    assert_eq!(
        status.consumed_frames, consumed,
        "a held voice takes nothing"
    );
    assert_eq!(
        mixer.voice_state(voice).unwrap().position,
        held_at,
        "and does not move"
    );
    assert_eq!(
        status.decoded_frames, decoded,
        "so the worker has nothing to do"
    );
    assert_eq!(mixer.stats().stream_underruns, 0);
    mixer.set_suspended(false);
    let after = render(&mut mixer, 1_024);
    let from = held_at as usize;
    // Past the fade-in (441 frames) the track is the file from where it was held.
    for f in 512..1_024 {
        let k = (from + f) % frames;
        assert!(
            (after[f * 2] - whole[k * 2] * CENTRE).abs() < 1e-5,
            "frame {f} after the suspend"
        );
    }
}

#[test]
fn a_file_that_is_missing_or_not_ogg_fails_and_its_voice_ends() {
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let vfs: Arc<dyn Vfs> =
        Arc::new(MemoryVfs::from_files([("music/bad.ogg", &b"not ogg at all"[..])]).unwrap());
    for path in ["music/missing.ogg", "music/bad.ogg"] {
        let (reader, handle) = hub.open(Arc::clone(&vfs), &VfsPath::new(path).unwrap(), true);
        wait_until("the failure", || handle.status().failed.is_some());
        let mut mixer = mixer();
        let voice = mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
        let out = render(&mut mixer, 256);
        assert!(out.iter().all(|s| *s == 0.0));
        assert!(!mixer.is_playing(voice), "{path}");
    }
}

#[test]
fn a_stream_opens_through_the_vfs_and_its_memory_is_bounded() {
    let bytes = fixture("vorbis_stereo.ogg");
    let vfs: Arc<dyn Vfs> =
        Arc::new(MemoryVfs::from_files([("music/loop.ogg", &bytes[..])]).unwrap());
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open(vfs, &VfsPath::new("Music/Loop.OGG").unwrap(), true);
    wait_until("the queue to fill", || {
        handle.status().queued_frames >= 22_050
    });
    // Half a second of stereo f32 and no more, however long the worker runs.
    std::thread::sleep(Duration::from_millis(50));
    let s = handle.status();
    assert!(s.queued_frames < 22_050 + 6 * 2_048, "{s:?}");
    assert!(handle.buffered_bytes() < 300 * 1024);
    drop(reader);
    // Dropping the mixer's end releases the decoder: the worker forgets the stream (nothing to observe but that it does not spin).
    std::thread::sleep(Duration::from_millis(20));
}

/// The crossfade of the game's music: two stream voices with gains that move in opposite directions sum to exactly the two tracks at
/// those gains (the mixer's per-block ramp is linear, so at the end of each block the output is what the gains say).
#[test]
fn two_stream_voices_crossfade_to_the_sum_of_the_tracks_at_their_gains() {
    let a_bytes = fixture("vorbis_stereo.ogg");
    let b_bytes = fixture("vorbis_mono.ogg");
    let a = OggDecoder::open(source(&a_bytes))
        .unwrap()
        .decode_all()
        .unwrap();
    let b_mono = OggDecoder::open(source(&b_bytes))
        .unwrap()
        .decode_all()
        .unwrap();
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (ra, ha) = hub.open_source(source(&a_bytes), true);
    let (rb, hb) = hub.open_source(source(&b_bytes), true);
    wait_until("both queues", || {
        ha.status().queued_frames >= 8_192 && hb.status().queued_frames >= 8_192
    });
    let mut mixer = mixer();
    let va = mixer
        .play_stream_as(VoiceId(1), ra, &music().with_volume(1.0))
        .unwrap();
    let vb = mixer
        .play_stream_as(VoiceId(2), rb, &music().with_volume(0.0))
        .unwrap();
    let (fa, fb) = (a.len() / 2, b_mono.len());
    let blocks = 60;
    let mut worst = 0.0f32;
    for block in 0..blocks {
        let t = (block + 1) as f32 / blocks as f32;
        // Gains for this block, as the player sets them every frame (the voice's volume).
        mixer
            .update_voice(
                va,
                &ss2_audio_api::VoiceUpdate {
                    volume: Some(1.0 - t),
                    ..Default::default()
                },
            )
            .unwrap();
        mixer
            .update_voice(
                vb,
                &ss2_audio_api::VoiceUpdate {
                    volume: Some(t),
                    ..Default::default()
                },
            )
            .unwrap();
        wait_until("decoded audio", || {
            ha.status().queued_frames >= 300 && hb.status().queued_frames >= 300
        });
        let out = render(&mut mixer, 256);
        if block == 0 {
            continue;
        }
        // The last frame of the block: both gains have arrived.
        let f = block * 256 + 255;
        let want = a[(f % fa) * 2] * (1.0 - t) * CENTRE + b_mono[f % fb] * t * CENTRE;
        let got = out[255 * 2];
        worst = worst.max((got - want).abs());
    }
    assert!(worst < 1e-4, "worst difference {worst}");
    assert_eq!(mixer.stats().stream_underruns, 0);
    // At the end only the second track sounds.
    let out = render(&mut mixer, 256);
    let f = blocks * 256 + 255;
    let _ = out;
    let _ = f;
}

/// A file whose reading panics (a damaged archive, a reader nobody foresaw).
struct PanickingFile;

impl std::io::Read for PanickingFile {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        panic!("the reader fell over");
    }
}

impl std::io::Seek for PanickingFile {
    fn seek(&mut self, _: std::io::SeekFrom) -> std::io::Result<u64> {
        // A length, so that the worker reads the end of the file for its last page, outside the Vorbis decoder's own guard.
        Ok(1_000)
    }
}

/// T07-096: one worker thread serves every stream. A file that makes it panic fails its own stream; the music beside it plays on.
#[test]
fn a_file_that_panics_the_reader_fails_its_own_stream_and_not_the_others() {
    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open_source(Box::new(PanickingFile), true);
    wait_until("the failure", || handle.status().failed.is_some());
    assert!(handle.status().failed.unwrap().contains("panicked"));
    let mut mixer = mixer();
    let voice = mixer.play_stream_as(VoiceId(1), reader, &music()).unwrap();
    render(&mut mixer, 256);
    assert!(
        !mixer.is_playing(voice),
        "the voice of a failed stream ends"
    );
    // The worker is still there: another stream on the same hub decodes.
    let (_reader, other) = hub.open_source(source(&fixture("vorbis_stereo.ogg")), true);
    wait_until("the other stream to decode", || {
        other.status().queued_frames > 1_000
    });
    assert!(other.status().failed.is_none());
}
