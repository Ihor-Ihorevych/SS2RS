use crate::{Chroma, Movie, MovieError, Playback, YuvFrame};

/// 70x46 Theora (4:2:0, 10 fps, 12 frames, a key frame every 4th) with 1.2 s of mono Vorbis at 22050 Hz, made by
/// ffmpeg from `testsrc2` and `sine` (no game data).
const MOVIE: &[u8] = include_bytes!("../../../testdata/video/synthetic_70x46.ogg");
/// The same movie's pictures as the `theora_nrp` crate (a port of libtheora checked byte for byte against it)
/// decodes them: planar 4:2:0, 70x46, 12 frames back to back. ffmpeg's own decoder gives the same samples for nine
/// of the twelve; it differs in the three first inter frames after a key frame (1, 5 and 9), so it is not the oracle.
const EXPECTED_YUV: &[u8] = include_bytes!("../../../testdata/video/synthetic_70x46_yuv420p.yuv");
/// The same movie's sound as ffmpeg wrote it: little-endian f32, mono, 22050 Hz.
const EXPECTED_PCM: &[u8] = include_bytes!("../../../testdata/video/synthetic_70x46_audio_f32.pcm");

const W: usize = 70;
const H: usize = 46;
const FRAME_BYTES: usize = W * H + 2 * (W / 2) * (H / 2);

fn movie() -> Movie {
    Movie::open(MOVIE.to_vec()).expect("the synthetic movie opens")
}

fn all_frames(m: &mut Movie) -> Vec<YuvFrame> {
    std::iter::from_fn(|| m.next_frame()).collect()
}

#[test]
fn info_describes_the_picture_and_the_sound() {
    let m = movie();
    let i = m.info();
    assert_eq!((i.width, i.height), (70, 46));
    assert_eq!(i.fps, (10, 1));
    assert_eq!(i.chroma, Chroma::C420);
    assert_eq!(i.frame_count, 12);
    assert_eq!(i.audio, Some((22050, 1)));
    assert!((i.duration() - 1.2).abs() < 1e-9);
    assert!((i.frame_seconds() - 0.1).abs() < 1e-9);
    assert!((i.display_aspect() - 70.0 / 46.0).abs() < 1e-4);
}

#[test]
fn every_picture_equals_the_reference_decoders() {
    let mut m = movie();
    let frames = all_frames(&mut m);
    assert_eq!(frames.len(), 12);
    assert_eq!(EXPECTED_YUV.len(), 12 * FRAME_BYTES);
    assert_eq!(m.damaged_frames(), 0);
    for (n, f) in frames.iter().enumerate() {
        let want = &EXPECTED_YUV[n * FRAME_BYTES..(n + 1) * FRAME_BYTES];
        assert_eq!((f.width, f.height), (70, 46));
        assert_eq!(f.index, n as u64);
        assert!(
            (f.time - n as f64 * 0.1).abs() < 1e-9,
            "frame {n} at {}",
            f.time
        );
        assert_eq!(f.chroma_size(), (35, 23));
        assert!(f.y[..] == want[..W * H], "luma of frame {n} differs");
        assert!(
            f.cb[..] == want[W * H..W * H + 35 * 23],
            "cb of frame {n} differs"
        );
        assert!(
            f.cr[..] == want[W * H + 35 * 23..],
            "cr of frame {n} differs"
        );
    }
}

#[test]
fn the_sound_track_is_a_vorbis_file_that_decodes_like_ffmpegs() {
    let m = movie();
    let ogg = m.audio_ogg().expect("the movie has sound");
    let mut stream =
        lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(ogg.as_slice())).unwrap();
    assert_eq!(stream.ident_hdr.audio_sample_rate, 22050);
    assert_eq!(stream.ident_hdr.audio_channels, 1);
    let mut got = Vec::new();
    while let Some(block) = stream.read_dec_packet_itl().unwrap() {
        got.extend(block);
    }
    let want: Vec<f32> = EXPECTED_PCM
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(want.len(), 26460);
    // The two decoders agree to rounding; the file's own end trims the last block in ffmpeg's, so compare what both have.
    assert!(got.len() >= want.len() - 2048, "{} samples", got.len());
    let n = want.len().min(got.len());
    let mut worst = 0f32;
    for (g, w) in got[..n].iter().zip(&want[..n]) {
        // lewton gives 16-bit integers; ffmpeg gives floats in -1..1.
        worst = worst.max((f32::from(*g) / 32768.0 - w).abs());
    }
    assert!(worst < 0.002, "worst difference {worst}");
}

#[test]
fn a_file_with_only_sound_is_no_movie() {
    let m = movie();
    let audio = m.audio_ogg().unwrap();
    assert!(matches!(
        Movie::open(audio.as_ref().clone()),
        Err(MovieError::NoVideo)
    ));
}

#[test]
fn garbage_and_empty_files_are_errors_not_panics() {
    assert!(matches!(
        Movie::open(Vec::new()),
        Err(MovieError::NotOgg(_))
    ));
    assert!(matches!(
        Movie::open(b"RIFF....WAVEfmt ".repeat(40)),
        Err(MovieError::NotOgg(_))
    ));
    // Starts like Ogg but is not.
    let mut bad = b"OggS".to_vec();
    bad.extend(std::iter::repeat_n(0xAB, 500));
    assert!(Movie::open(bad).is_err());
}

/// The fixture with another frame and picture size in its first header, and checksums that are right.
fn with_size(frame: (u32, u32), picture: (u32, u32)) -> Vec<u8> {
    use ogg::reading::PacketReader;
    use ogg::writing::{PacketWriteEndInfo, PacketWriter};
    let mut reader = PacketReader::new(std::io::Cursor::new(MOVIE));
    let mut out = Vec::new();
    let mut writer = PacketWriter::new(&mut out);
    while let Some(mut packet) = reader.read_packet().unwrap() {
        if packet.data.starts_with(b"\x80theora") {
            // The frame in blocks of 16 (two bytes a side), the picture in pixels (three a side) and its corner; all of it
            // with the highest byte first, after the type, the word and the version.
            packet.data[10..12].copy_from_slice(&((frame.0 / 16) as u16).to_be_bytes());
            packet.data[12..14].copy_from_slice(&((frame.1 / 16) as u16).to_be_bytes());
            packet.data[14..17].copy_from_slice(&picture.0.to_be_bytes()[1..]);
            packet.data[17..20].copy_from_slice(&picture.1.to_be_bytes()[1..]);
            packet.data[20..22].fill(0);
        }
        let end = if packet.last_in_stream() {
            PacketWriteEndInfo::EndStream
        } else if packet.last_in_page() {
            PacketWriteEndInfo::EndPage
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        let (serial, granule) = (packet.stream_serial(), packet.absgp_page());
        writer
            .write_packet(packet.data.into_boxed_slice(), serial, end, granule)
            .unwrap();
    }
    out
}

/// T06-071: the decoder reserves its planes for the *frame*, which may be larger than the picture shown.
#[test]
fn an_enormous_frame_is_refused_before_anything_is_reserved_for_it() {
    const MOST: u32 = 0xFFFF * 16;
    for (frame, picture) in [
        ((MOST, MOST), (MOST, MOST)),
        ((MOST, MOST), (320, 240)),
        ((MOST, 240), (320, 240)),
        ((8192, 8192), (320, 8192)),
    ] {
        let opened = Movie::open(with_size(frame, picture));
        assert!(
            matches!(opened, Err(MovieError::BadSize { width, height }) if (width, height) == frame),
            "{frame:?} {picture:?}: {:?}",
            opened.err()
        );
    }
    // What the helper writes is a movie when the size is one.
    let (w, h) = (W as u32, H as u32);
    let same = with_size((w.next_multiple_of(16), h.next_multiple_of(16)), (w, h));
    assert_eq!(Movie::open(same).unwrap().info().width, w);
}

#[test]
fn a_file_cut_short_plays_up_to_the_cut() {
    let cut = &MOVIE[..MOVIE.len() * 8 / 10];
    let mut m = Movie::open(cut.to_vec()).expect("the headers are intact");
    let frames = all_frames(&mut m);
    assert!(
        !frames.is_empty() && frames.len() < 12,
        "{} frames",
        frames.len()
    );
    assert!(m.next_frame().is_none(), "the end stays the end");
}

#[test]
fn damaged_frames_never_panic_and_the_clock_keeps_its_place() {
    // Flip bytes all over the frame data (not in the first pages, which hold the headers).
    for seed in 0..16usize {
        let mut bytes = MOVIE.to_vec();
        let start = bytes.len() / 3;
        for k in 0..12 {
            let at = start + (seed * 797 + k * 211) % (bytes.len() - start);
            bytes[at] ^= 0x5A ^ (seed as u8);
        }
        let Ok(mut m) = Movie::open(bytes) else {
            continue;
        };
        let frames = all_frames(&mut m);
        let mut last = -1.0;
        for f in &frames {
            assert!(f.time > last, "frame times only grow");
            last = f.time;
            assert_eq!(
                (f.y.len(), f.cb.len(), f.cr.len()),
                (W * H, 35 * 23, 35 * 23)
            );
        }
    }
}

#[test]
fn rgba_of_the_reference_colours() {
    let flat = |y, cb, cr| YuvFrame {
        index: 0,
        time: 0.0,
        width: 2,
        height: 2,
        chroma: Chroma::C420,
        y: vec![y; 4],
        cb: vec![cb],
        cr: vec![cr],
    };
    let mut out = Vec::new();
    let px = |f: &YuvFrame, out: &mut Vec<u8>| {
        f.to_rgba(out);
        assert_eq!(out.len(), 16);
        [out[0], out[1], out[2], out[3]]
    };
    assert_eq!(px(&flat(16, 128, 128), &mut out), [0, 0, 0, 255]);
    assert_eq!(px(&flat(235, 128, 128), &mut out), [255, 255, 255, 255]);
    let red = px(&flat(81, 90, 240), &mut out);
    assert!(red[0] >= 250 && red[1] <= 6 && red[2] <= 6, "{red:?}");
    let green = px(&flat(145, 54, 34), &mut out);
    assert!(
        green[1] >= 250 && green[0] <= 6 && green[2] <= 6,
        "{green:?}"
    );
    let blue = px(&flat(41, 240, 110), &mut out);
    assert!(blue[2] >= 250 && blue[0] <= 6 && blue[1] <= 6, "{blue:?}");
}

#[test]
fn rgba_repeats_each_colour_sample_over_the_pixels_it_covers() {
    // 4:2:0, 4x2: two colour samples, the left red, the right blue.
    let f = YuvFrame {
        index: 0,
        time: 0.0,
        width: 4,
        height: 2,
        chroma: Chroma::C420,
        y: vec![100; 8],
        cb: vec![90, 240],
        cr: vec![240, 110],
    };
    assert_eq!(f.chroma_size(), (2, 1));
    let mut out = Vec::new();
    f.to_rgba(&mut out);
    for row in 0..2 {
        let at = |x: usize| &out[(row * 4 + x) * 4..(row * 4 + x) * 4 + 4];
        assert_eq!(at(0), at(1));
        assert_eq!(at(2), at(3));
        assert_ne!(at(1), at(2));
    }
    // Odd sizes round the colour planes up.
    let odd = YuvFrame {
        index: 0,
        time: 0.0,
        width: 3,
        height: 3,
        chroma: Chroma::C420,
        y: vec![128; 9],
        cb: vec![128; 4],
        cr: vec![128; 4],
    };
    assert_eq!(odd.chroma_size(), (2, 2));
    odd.to_rgba(&mut out);
    assert_eq!(out.len(), 36);
}

#[test]
fn playback_shows_the_due_frame_and_ends_after_the_last_one() {
    let mut p = Playback::new(movie());
    assert!(p.current().is_none());
    assert!(!p.is_finished(0.0));
    // Frame 0 is due at 0; nothing newer yet at 0.05.
    assert!(p.update(0.0));
    assert_eq!(p.current().unwrap().index, 0);
    assert!(!p.update(0.05));
    // 0.1 shows frame 1, 0.25 shows frame 2 (the clock moved by 1.5 frames).
    assert!(p.update(0.1));
    assert_eq!(p.current().unwrap().index, 1);
    assert!(p.update(0.25));
    assert_eq!(p.current().unwrap().index, 2);
    assert_eq!(p.dropped_frames(), 0);
    // A long stall: the clock jumps to 0.95, so frames 3..=8 are late and only 9 (due at 0.9) is shown.
    assert!(p.update(0.95));
    assert_eq!(p.current().unwrap().index, 9);
    assert!(p.dropped_frames() >= 1);
    // The rest.
    p.update(1.15);
    assert_eq!(p.current().unwrap().index, 11);
    assert!(!p.is_finished(1.15));
    p.update(1.15);
    assert!(p.is_finished(1.25));
    assert!(!p.update(5.0));
    assert!(p.is_finished(5.0));
}

/// The rule that keeps picture and sound together (the clock is the audio's play position): a clock before the next
/// picture's time holds the current picture, a clock that moved on shows the newest picture due and counts the
/// ones it skipped as dropped, and a clock that is put back (the sound seeked backwards) shows nothing new.
#[test]
fn playback_holds_early_pictures_and_drops_late_ones_against_a_clock() {
    let mut p = Playback::new(movie());
    // Before the first picture's time (a clock that has not started) nothing is shown.
    assert!(!p.update(-0.5));
    assert!(p.current().is_none());
    // On time: frame 0, then the clock just short of frame 1 (due at 0.1) holds frame 0.
    assert!(p.update(0.0));
    assert!(!p.update(0.0999));
    assert_eq!(p.current().unwrap().index, 0);
    assert_eq!(p.dropped_frames(), 0);
    // Exactly at a picture's time it is shown.
    assert!(p.update(0.1));
    assert_eq!(p.current().unwrap().index, 1);
    // Three pictures late (0.2, 0.3 and 0.4 are due at 0.45): the last due is shown, two earlier ones are dropped.
    assert!(p.update(0.45));
    assert_eq!(p.current().unwrap().index, 4);
    assert_eq!(p.dropped_frames(), 2);
    // The clock goes back (the sound jumped back): the picture shown stays, nothing is shown twice.
    assert!(!p.update(0.2));
    assert_eq!(p.current().unwrap().index, 4);
    assert_eq!(p.dropped_frames(), 2);
    // And forward again: the next picture comes without a drop.
    assert!(p.update(0.5));
    assert_eq!(p.current().unwrap().index, 5);
    assert_eq!(p.dropped_frames(), 2);
}

#[test]
fn playback_in_steps_of_one_frame_drops_nothing() {
    let mut p = Playback::new(movie());
    let mut seen = Vec::new();
    for n in 0..40 {
        let t = f64::from(n) * 0.1;
        if p.is_finished(t) {
            break;
        }
        if p.update(t) {
            seen.push(p.current().unwrap().index);
        }
    }
    assert_eq!(seen, (0..12).collect::<Vec<_>>());
    assert_eq!(p.dropped_frames(), 0);
}

// ---------------------------------------------------------------------------------------------------------------------
// Other colour formats and a picture cropped out of a larger frame (ffmpeg's libtheora encoder, 5 frames each; the
// expected samples are the `theora_nrp` crate's, as above).

const M444: &[u8] = include_bytes!("../../../testdata/video/synthetic_24x28_444.ogg");
const M444_YUV: &[u8] = include_bytes!("../../../testdata/video/synthetic_24x28_444.yuv");
const M422: &[u8] = include_bytes!("../../../testdata/video/synthetic_32x30_422.ogg");
const M422_YUV: &[u8] = include_bytes!("../../../testdata/video/synthetic_32x30_422.yuv");

fn check_planes(bytes: &[u8], yuv: &[u8], size: (u32, u32), chroma: Chroma, cwh: (u32, u32)) {
    let mut m = Movie::open(bytes.to_vec()).unwrap();
    assert_eq!((m.info().width, m.info().height), size);
    assert_eq!(m.info().chroma, chroma);
    assert_eq!(m.info().frame_count, 5);
    assert_eq!(m.info().audio, None);
    assert!(m.audio_ogg().is_none());
    let frames = all_frames(&mut m);
    assert_eq!(frames.len(), 5);
    let (y_len, c_len) = ((size.0 * size.1) as usize, (cwh.0 * cwh.1) as usize);
    assert_eq!(yuv.len(), 5 * (y_len + 2 * c_len));
    for (n, f) in frames.iter().enumerate() {
        let want = &yuv[n * (y_len + 2 * c_len)..][..y_len + 2 * c_len];
        assert_eq!(f.chroma_size(), cwh);
        assert!(f.y[..] == want[..y_len], "luma {n}");
        assert!(f.cb[..] == want[y_len..y_len + c_len], "cb {n}");
        assert!(f.cr[..] == want[y_len + c_len..], "cr {n}");
        // Every colour format converts, to the right amount of pixels.
        let mut rgba = Vec::new();
        f.to_rgba(&mut rgba);
        assert_eq!(rgba.len(), y_len * 4);
    }
}

#[test]
fn colour_format_444_in_a_larger_frame() {
    check_planes(M444, M444_YUV, (24, 28), Chroma::C444, (24, 28));
}

#[test]
fn colour_format_422_in_a_larger_frame() {
    check_planes(M422, M422_YUV, (32, 30), Chroma::C422, (16, 30));
}

/// Data-gated: a real movie of the install opens, its first second decodes, its sound is a Vorbis file.
#[test]
fn a_real_movie_of_the_install_plays_its_first_second() {
    use ss2_vfs::{Vfs, VfsPath};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = VfsPath::new("Content/SeriousSam2/Movies/Ntsc/medallion_1.ogv").unwrap();
    let mut m = Movie::open(vfs.read(&path).unwrap()).expect("the real movie opens");
    let i = m.info().clone();
    eprintln!("medallion_1: {i:?}");
    assert_eq!((i.width, i.height), (640, 368));
    assert_eq!(i.chroma, Chroma::C420);
    assert!(i.frame_count > 300 && i.duration() > 10.0, "{i:?}");
    assert_eq!(i.audio, Some((44100, 2)));
    let ogg = m.audio_ogg().expect("sound");
    let stream = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(ogg.as_slice()));
    assert!(stream.is_ok(), "the sound track is a Vorbis file");
    let mut last = -1.0;
    for n in 0..30 {
        let f = m.next_frame().expect("frame");
        assert_eq!(f.index, n);
        assert!(f.time > last);
        last = f.time;
    }
    assert_eq!(m.damaged_frames(), 0);
}

/// T07-096: a Theora decoder that panics on a picture ends the movie there. It does not panic the caller (the game's main thread), and the
/// playback says it is finished at once, so the game goes on where it would have after the movie.
#[test]
fn a_decoder_that_panics_ends_the_movie_and_the_game_goes_on() {
    let mut m = movie();
    m.panic_at = Some(5);
    let mut p = Playback::new(m);
    // Three pictures are decoded ahead.
    p.update(0.0);
    assert!(!p.movie().failed() && !p.is_finished(0.0));
    // The clock goes on, and the decoder reaches the picture it panics on.
    p.update(0.25);
    assert!(p.movie().failed());
    assert!(
        p.is_finished(0.0),
        "a failed movie is over whatever the clock says"
    );
    let mut again = movie();
    again.panic_at = Some(0);
    assert!(again.next_frame().is_none() && again.failed());
    assert!(again.next_frame().is_none());
}

/// Found by the nightly fuzz run (T12-032): a picture that starts on an odd column of its frame got colour planes one sample
/// wider than [`YuvFrame::chroma_size`] says, so its colours were read askew.
#[test]
fn a_picture_that_starts_on_an_odd_column_has_colour_planes_of_the_size_they_say() {
    let mut bytes = MOVIE.to_vec();
    // The first page holds the first header packet alone; the column the picture starts at is one byte of it.
    let start = bytes.windows(7).position(|w| w == b"\x80theora").unwrap();
    bytes[start + 20] = 1;
    let end = start + usize::from(bytes[26 + usize::from(bytes[26])]);
    bytes[22..26].fill(0);
    let sum = bytes[..end].iter().fold(0u32, |sum, &b| {
        (0..8).fold(sum ^ (u32::from(b) << 24), |s, _| {
            (s << 1) ^ if s >> 31 == 1 { 0x04c1_1db7 } else { 0 }
        })
    });
    bytes[22..26].copy_from_slice(&sum.to_le_bytes());
    let mut m = Movie::open(bytes).unwrap();
    let frames = all_frames(&mut m);
    assert_eq!(frames.len(), 12);
    for (n, f) in frames.iter().enumerate() {
        let want = &EXPECTED_YUV[n * FRAME_BYTES..(n + 1) * FRAME_BYTES];
        assert_eq!((f.width, f.height, f.y.len()), (70, 46, W * H));
        assert!(f.y[..W - 1] == want[1..W], "one column further, frame {n}");
        assert!(f.cb[..] == want[W * H..W * H + 35 * 23], "cb {n}");
        assert!(f.cr[..] == want[W * H + 35 * 23..], "cr {n}");
    }
}
