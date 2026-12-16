//! Data-gated (skips without `SS2_DATA_DIR`): the music files of the install through the streaming decoder (roadmap T06-005, T06-009).
//!
//! * every music file streams to its end without an error, in pieces, and the numbers (frames, seconds, the step at the loop seam, the
//!   Vorbis comments) are printed with `--nocapture`;
//! * a real track loops through the stream and the mixer with no gap and no difference from the file decoded once;
//! * what streaming costs in memory and in time.
//!
//! The decoding is a lot of audio (about two and a half hours): run it in release mode, `cargo test --release -p ss2-audio --test
//! music_install -- --nocapture`.

use std::time::Instant;

use ss2_audio::{Mixer, MixerConfig, OggDecoder, StreamConfig, StreamHub};
use ss2_audio_api::{Bus, PlayParams, VoiceId};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

/// The centre gain of a 2D music voice: the music bus is not panned, so the track is played as it is.
const CENTRE: f32 = 1.0;

fn music_files(vfs: &dyn Vfs) -> Vec<VfsPath> {
    let mut files = Vec::new();
    let mut stack = vec![VfsPath::root()];
    while let Some(dir) = stack.pop() {
        for e in vfs.list(&dir).unwrap() {
            let path = dir.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("ogg") && path.as_str().contains("/music/") {
                files.push(path);
            }
        }
    }
    files.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    files
}

/// Statistics of a pass over one file.
struct Pass {
    frames: u64,
    claimed: Option<u64>,
    channels: u16,
    rate: u32,
    chunks: usize,
    biggest_chunk: usize,
    /// The largest step between the last frame of the file and its first (the loop seam), over the channels.
    seam_step: f32,
    /// The 99.9th percentile of the steps between neighbouring frames inside the file.
    typical_step: f32,
    comments: Vec<(String, String)>,
}

fn pass(vfs: &dyn Vfs, path: &VfsPath) -> Pass {
    let mut decoder =
        OggDecoder::open(vfs.open(path).unwrap()).unwrap_or_else(|e| panic!("{path}: {e}"));
    let channels = usize::from(decoder.channels());
    let (mut frames, mut chunks, mut biggest) = (0u64, 0usize, 0usize);
    let mut first: Option<Vec<f32>> = None;
    let mut last: Vec<f32> = vec![0.0; channels];
    let mut histogram = vec![0u64; 2_001];
    let mut steps = 0u64;
    while let Some(chunk) = decoder
        .next_chunk()
        .unwrap_or_else(|e| panic!("{path}: {e}"))
    {
        if chunk.is_empty() {
            continue;
        }
        chunks += 1;
        biggest = biggest.max(chunk.len() / channels);
        if first.is_none() {
            first = Some(chunk[..channels].to_vec());
        } else {
            for c in 0..channels {
                let step = (chunk[c] - last[c]).abs();
                histogram[((step * 1_000.0) as usize).min(2_000)] += 1;
                steps += 1;
            }
        }
        for f in 1..chunk.len() / channels {
            for c in 0..channels {
                let step = (chunk[f * channels + c] - chunk[(f - 1) * channels + c]).abs();
                histogram[((step * 1_000.0) as usize).min(2_000)] += 1;
                steps += 1;
            }
        }
        frames += (chunk.len() / channels) as u64;
        last.copy_from_slice(&chunk[chunk.len() - channels..]);
    }
    let first = first.unwrap_or_else(|| panic!("{path}: no audio"));
    let seam_step = (0..channels)
        .map(|c| (first[c] - last[c]).abs())
        .fold(0.0, f32::max);
    let mut seen = 0u64;
    let mut typical = 2.0;
    for (bin, n) in histogram.iter().enumerate() {
        seen += n;
        if seen as f64 >= steps as f64 * 0.999 {
            typical = (bin + 1) as f32 / 1_000.0;
            break;
        }
    }
    Pass {
        frames,
        claimed: decoder.total_frames(),
        channels: decoder.channels(),
        rate: decoder.rate(),
        chunks,
        biggest_chunk: biggest,
        seam_step,
        typical_step: typical,
        comments: decoder.comments().to_vec(),
    }
}

#[test]
fn every_music_file_streams_to_its_end() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let files = music_files(&vfs);
    eprintln!("{} music files", files.len());
    assert!(files.len() >= 75, "{} music files", files.len());
    let started = Instant::now();
    let (mut seconds, mut file_bytes, mut stereo) = (0.0f64, 0u64, 0usize);
    let mut worst_seam: (f32, String) = (0.0, String::new());
    let mut comment_names = std::collections::BTreeSet::new();
    let mut biggest_chunk = 0usize;
    let mut off_by = 0u64;
    for path in &files {
        let p = pass(&vfs, path);
        assert_eq!(p.rate, 44_100, "{path}");
        assert!((1..=2).contains(&p.channels), "{path}");
        assert!(p.chunks > 100, "{path}: in pieces ({})", p.chunks);
        let claimed = p.claimed.unwrap_or(p.frames);
        assert!(
            p.frames <= claimed,
            "{path}: {} against {claimed}",
            p.frames
        );
        off_by = off_by.max(claimed - p.frames);
        assert!(
            claimed - p.frames <= 2_048,
            "{path}: ends {} frames early",
            claimed - p.frames
        );
        seconds += p.frames as f64 / 44_100.0;
        file_bytes += vfs.stat(path).unwrap().size;
        stereo += usize::from(p.channels == 2);
        biggest_chunk = biggest_chunk.max(p.biggest_chunk);
        for (k, _) in &p.comments {
            comment_names.insert(k.to_uppercase());
        }
        let ratio = p.seam_step / p.typical_step.max(1e-4);
        eprintln!(
            "{path}: {:.1} s, {} ch, {} chunks, seam step {:.4} (typical {:.4}, x{ratio:.1})",
            p.frames as f64 / 44_100.0,
            p.channels,
            p.chunks,
            p.seam_step,
            p.typical_step
        );
        if ratio > worst_seam.0 {
            worst_seam = (ratio, path.to_string());
        }
    }
    eprintln!(
        "{} files, {:.0} s of audio ({:.1} min), {:.1} MB of Ogg ({stereo} stereo), decoded in {:.1} s; the biggest piece is {biggest_chunk} frames; at most {off_by} frames short of the last granule; the widest loop seam is {:.1} times the 99.9th-percentile step ({}); comment names {comment_names:?}",
        files.len(),
        seconds,
        seconds / 60.0,
        file_bytes as f64 / 1e6,
        started.elapsed().as_secs_f32(),
        worst_seam.0,
        worst_seam.1
    );
    assert!(
        !comment_names.iter().any(|n| n.contains("LOOP")),
        "a file carries loop points: {comment_names:?}"
    );
}

/// The shortest track, looped through the stream and the mixer for two passes and a bit: the same samples as the file decoded once, over
/// the seam, with the mixer never short of audio; and the memory the stream held.
#[test]
fn a_real_track_loops_through_the_stream_with_no_gap_and_a_small_memory() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = std::sync::Arc::new(ss2_vfs::mount_install(&dir).unwrap());
    let files = music_files(vfs.as_ref());
    let shortest = files
        .iter()
        .min_by_key(|p| vfs.stat(p).unwrap().size)
        .unwrap()
        .clone();
    let mut reference = OggDecoder::open(vfs.open(&shortest).unwrap()).unwrap();
    let channels = usize::from(reference.channels());
    let whole = reference.decode_all().unwrap();
    let frames = whole.len() / channels;
    eprintln!(
        "{shortest}: {frames} frames ({:.1} s), {} ch; decoded whole it is {:.1} MB as f32",
        frames as f64 / 44_100.0,
        channels,
        whole.len() as f64 * 4.0 / 1e6
    );

    let hub = StreamHub::new(StreamConfig::default()).unwrap();
    let (reader, handle) = hub.open(vfs.clone(), &shortest, true);
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: 44_100,
        ..MixerConfig::default()
    })
    .unwrap();
    let params = PlayParams::sfx().on_bus(Bus::Music);
    while handle.status().queued_frames < 8_192 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    mixer.play_stream_as(VoiceId(1), reader, &params).unwrap();
    let total = frames * 2 + 44_100;
    let (mut rendered, mut worst, mut peak_bytes) = (0usize, 0.0f32, 0u64);
    let started = Instant::now();
    let mut block = vec![0.0f32; 512];
    while rendered < total {
        // Wait for the worker as the engine would not have to: it has 40 ms of slack, a test has none.
        while handle.status().queued_frames < 600 {
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        mixer.render(&mut block);
        if rendered >= 256 {
            for f in 0..256usize {
                let at = (rendered + f) % frames;
                let want = whole[at * channels] * CENTRE;
                worst = worst.max((block[f * 2] - want).abs());
            }
        }
        rendered += 256;
        peak_bytes = peak_bytes.max(handle.buffered_bytes());
    }
    let s = handle.status();
    eprintln!(
        "{rendered} frames rendered in {:.2} s; worst difference from the file repeated {worst:.2e}; underruns {} (mixer {}); peak held {:.0} KiB; decoded {} frames, took {}",
        started.elapsed().as_secs_f32(),
        s.underruns,
        mixer.stats().stream_underruns,
        peak_bytes as f64 / 1024.0,
        s.decoded_frames,
        s.consumed_frames
    );
    assert!(worst < 1e-5, "{worst}");
    assert!(peak_bytes < 400 * 1024, "{peak_bytes} bytes held");
    assert_eq!(mixer.stats().stream_underruns, 0);
}
