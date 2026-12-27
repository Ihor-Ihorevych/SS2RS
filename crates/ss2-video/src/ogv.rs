//! Reading an `.ogv` movie: Ogg with one Theora video stream and, usually, one Vorbis audio stream (T06-010).
//!
//! [`Movie::open`] takes the bytes of the file. It scans the container once (the headers, the number of frames, and
//! the audio packets), then hands out decoded pictures one by one with [`Movie::next_frame`]. The audio is not decoded
//! here: [`Movie::audio_ogg`] returns it as a plain Ogg Vorbis file, which the audio crate's stream path (`ss2-audio`
//! `StreamHub::open_source`) plays like any music file, so the movie's sound uses the mixer, the resampler and the
//! volume buses the rest of the game uses.
//!
//! The Theora decoder is the pure-Rust `theora-rs` crate (no C code, no `unsafe`). Pictures come out as three planes
//! of 8-bit samples, cropped to the picture area of the stream (a 4:2:0 stream of 640 by 480 stores 640 by 480, one of
//! 70 by 46 stores 80 by 48 and shows the 70 by 46 inside it). [`YuvFrame::to_rgba`] converts one to the display's
//! colours (the BT.601 matrix, studio range, which is what Theora streams use).

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ogg::reading::PacketReader;
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use theora_rs::{
    DecoderContext, HeaderParser, Info, OggPacket, PixelFmt, TheoraError, th_decode_packetin,
    th_decode_ycbcr_ref,
};

/// Why a movie could not be opened or read. Never fatal for the game: the caller skips the movie.
#[derive(Debug, thiserror::Error)]
pub enum MovieError {
    /// The bytes are not an Ogg file.
    #[error("not an Ogg file: {0}")]
    NotOgg(String),
    /// The file has no Theora video stream.
    #[error("the file has no Theora video stream")]
    NoVideo,
    /// The Theora headers are damaged, incomplete or of a kind the decoder does not support.
    #[error("bad Theora headers: {0:?}")]
    BadHeaders(TheoraError),
    /// The stream describes a picture the player does not handle (empty, or enormous).
    #[error("unsupported picture size {width}x{height}")]
    BadSize {
        /// Width of the picture area.
        width: u32,
        /// Height of the picture area.
        height: u32,
    },
    /// The container broke while reading.
    #[error("Ogg read error: {0}")]
    Read(String),
    /// The Theora decoder panicked on the headers (a damaged file): the movie is not played.
    #[error("the Theora decoder panicked: {0}")]
    Panicked(String),
}

/// How the colour planes are subsampled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// Colour at half the width and half the height (nearly every movie).
    C420,
    /// Colour at half the width, full height.
    C422,
    /// Colour at full size.
    C444,
}

impl Chroma {
    /// `(horizontal, vertical)` shift from a luma coordinate to a colour coordinate.
    fn shifts(self) -> (u32, u32) {
        match self {
            Self::C420 => (1, 1),
            Self::C422 => (1, 0),
            Self::C444 => (0, 0),
        }
    }

    /// `(width, height)` of each colour plane of a picture of `width` by `height`.
    fn plane_size(self, width: u32, height: u32) -> (u32, u32) {
        let (hs, vs) = self.shifts();
        (width.div_ceil(1 << hs), height.div_ceil(1 << vs))
    }
}

/// What the file says about its picture and sound.
#[derive(Clone, Debug, PartialEq)]
pub struct MovieInfo {
    /// Width of the picture in pixels.
    pub width: u32,
    /// Height of the picture in pixels.
    pub height: u32,
    /// Frames per second as a fraction (`numerator / denominator`).
    pub fps: (u32, u32),
    /// The shape of one pixel as a fraction (`width / height`); `(1, 1)` when the file does not say.
    pub pixel_aspect: (u32, u32),
    /// How the colour planes are subsampled.
    pub chroma: Chroma,
    /// Frames in the file (every video packet is one frame time, a repeated frame included).
    pub frame_count: u64,
    /// Sample rate and channel count of the Vorbis track, if the file has one.
    pub audio: Option<(u32, u8)>,
}

impl MovieInfo {
    /// Seconds one frame lasts.
    #[must_use]
    pub fn frame_seconds(&self) -> f64 {
        f64::from(self.fps.1) / f64::from(self.fps.0.max(1))
    }

    /// The play time of the video in seconds.
    #[must_use]
    pub fn duration(&self) -> f64 {
        self.frame_count as f64 * self.frame_seconds()
    }

    /// The shape the picture is shown in (`width / height` after the pixel shape is applied), the number a player
    /// uses to letterbox it.
    #[must_use]
    pub fn display_aspect(&self) -> f32 {
        let (an, ad) = self.pixel_aspect;
        (self.width as f32 * an as f32) / (self.height as f32 * ad as f32)
    }
}

/// One decoded picture: three planes of samples, tightly packed (no row padding), cropped to the picture area.
#[derive(Clone, Debug, PartialEq)]
pub struct YuvFrame {
    /// Number of the frame in the file, from 0.
    pub index: u64,
    /// When it is due, in seconds from the start of the movie.
    pub time: f64,
    /// Width of the picture (and of the luma plane).
    pub width: u32,
    /// Height of the picture (and of the luma plane).
    pub height: u32,
    /// How the colour planes are subsampled.
    pub chroma: Chroma,
    /// The luma plane, `width * height` samples.
    pub y: Vec<u8>,
    /// The blue-difference plane, [`YuvFrame::chroma_size`] samples.
    pub cb: Vec<u8>,
    /// The red-difference plane, [`YuvFrame::chroma_size`] samples.
    pub cr: Vec<u8>,
}

impl YuvFrame {
    /// `(width, height)` of each colour plane.
    #[must_use]
    pub fn chroma_size(&self) -> (u32, u32) {
        self.chroma.plane_size(self.width, self.height)
    }

    /// Convert to packed RGBA, 4 bytes per pixel, row by row from the top, alpha 255. `out` is resized to
    /// `width * height * 4`. BT.601, studio range (luma 16..235, colour 16..240), the colour of Theora video;
    /// colour planes smaller than the picture are repeated over the pixels they cover.
    pub fn to_rgba(&self, out: &mut Vec<u8>) {
        let (w, h) = (self.width as usize, self.height as usize);
        out.clear();
        out.resize(w * h * 4, 255);
        let (hs, vs) = self.chroma.shifts();
        let (cw, _) = self.chroma_size();
        let cw = cw as usize;
        for row in 0..h {
            let y_row = &self.y[row * w..(row + 1) * w];
            let c_off = (row >> vs) * cw;
            let cb_row = &self.cb[c_off..c_off + cw];
            let cr_row = &self.cr[c_off..c_off + cw];
            let dst = &mut out[row * w * 4..(row + 1) * w * 4];
            let (pixels, _) = dst.as_chunks_mut::<4>();
            for (x, (px, &luma)) in pixels.iter_mut().zip(y_row).enumerate() {
                let cx = x >> hs;
                let c = 298 * (i32::from(luma) - 16) + 128;
                let d = i32::from(cb_row[cx]) - 128;
                let e = i32::from(cr_row[cx]) - 128;
                px[0] = clamp8((c + 409 * e) >> 8);
                px[1] = clamp8((c - 100 * d - 208 * e) >> 8);
                px[2] = clamp8((c + 516 * d) >> 8);
            }
        }
    }
}

fn clamp8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// What a panic said, for the log.
fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "no message".to_owned()
    }
}

/// The biggest side the player accepts, of the picture and of the frame around it (a header could ask for a gigabyte of planes).
const MAX_SIDE: u32 = 8192;
/// The most pixels of a frame: 7680 by 4320 with room to spare.
const MAX_PIXELS: u32 = MAX_SIDE * 4608;

type FileReader = PacketReader<Cursor<Arc<[u8]>>>;

/// An opened movie: pictures on demand, the sound as a file.
pub struct Movie {
    info: MovieInfo,
    reader: FileReader,
    video_serial: u32,
    decoder: DecoderContext,
    theora: Info,
    next_index: u64,
    /// Video packets the decoder refused (damaged frames are skipped, the clock goes on).
    damaged: u64,
    audio: Option<Arc<Vec<u8>>>,
    /// The decoder or the container reader panicked on a picture (T07-096): the movie ends there and gives no more pictures.
    failed: bool,
    /// A test makes the decode of this picture panic.
    #[cfg(test)]
    pub(crate) panic_at: Option<u64>,
}

impl std::fmt::Debug for Movie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Movie")
            .field("info", &self.info)
            .field("next_index", &self.next_index)
            .finish_non_exhaustive()
    }
}

/// Which codec a stream's first packet announces.
enum Codec {
    Theora,
    Vorbis,
    Other,
}

fn classify(first_packet: &[u8]) -> Codec {
    if first_packet.starts_with(b"\x80theora") {
        Codec::Theora
    } else if first_packet.starts_with(b"\x01vorbis") {
        Codec::Vorbis
    } else {
        Codec::Other
    }
}

/// A Theora header packet has the top bit of its first byte set; a frame packet has it clear.
fn is_header(packet: &[u8]) -> bool {
    packet.first().is_some_and(|b| b & 0x80 != 0)
}

/// What one pass over the container found.
struct Scan {
    video_serial: u32,
    theora_headers: Vec<Vec<u8>>,
    frame_count: u64,
    audio: Option<(Arc<Vec<u8>>, u32, u8)>,
}

struct AudioPacket {
    data: Vec<u8>,
    absgp: u64,
    last_in_page: bool,
    last_in_stream: bool,
}

impl Movie {
    /// Open a movie from the bytes of an `.ogv` file.
    ///
    /// # Errors
    /// The bytes are not Ogg, hold no Theora stream, or the Theora headers are bad.
    pub fn open(bytes: Vec<u8>) -> Result<Self, MovieError> {
        // T07-096: a damaged file may make the container reader or the Theora header parser panic: that is a movie that is not played.
        catch_unwind(AssertUnwindSafe(|| Self::open_unguarded(bytes)))
            .unwrap_or_else(|panic| Err(MovieError::Panicked(payload_text(&*panic))))
    }

    fn open_unguarded(bytes: Vec<u8>) -> Result<Self, MovieError> {
        let shared: Arc<[u8]> = bytes.into();
        let scan = scan(&shared)?;

        let mut parser = HeaderParser::new();
        for (n, data) in scan.theora_headers.iter().enumerate() {
            let op = OggPacket {
                packet: data.clone(),
                b_o_s: n == 0,
                e_o_s: false,
                granulepos: 0,
                packetno: n as i64,
            };
            parser.push(&op).map_err(MovieError::BadHeaders)?;
        }
        if !parser.is_ready() {
            return Err(MovieError::BadHeaders(TheoraError::BadHeader));
        }
        // The decoder reserves its planes for the whole frame, and memory that is not there ends the program (T06-071): the sizes
        // are looked at first.
        let (width, height) = (parser.info.pic_width, parser.info.pic_height);
        for (width, height) in [
            (parser.info.frame_width, parser.info.frame_height),
            (width, height),
        ] {
            if width == 0
                || height == 0
                || width > MAX_SIDE
                || height > MAX_SIDE
                || width * height > MAX_PIXELS
            {
                return Err(MovieError::BadSize { width, height });
            }
        }
        let decoder = parser.decoder().map_err(MovieError::BadHeaders)?;
        let theora = parser.info;
        let chroma = match theora.pixel_fmt {
            PixelFmt::Pf420 => Chroma::C420,
            PixelFmt::Pf422 => Chroma::C422,
            PixelFmt::Pf444 => Chroma::C444,
            PixelFmt::Reserved => return Err(MovieError::BadHeaders(TheoraError::BadHeader)),
        };
        if theora.fps_numerator == 0 || theora.fps_denominator == 0 {
            return Err(MovieError::BadHeaders(TheoraError::BadHeader));
        }
        let pixel_aspect = if theora.aspect_numerator == 0 || theora.aspect_denominator == 0 {
            (1, 1)
        } else {
            (theora.aspect_numerator, theora.aspect_denominator)
        };
        let info = MovieInfo {
            width,
            height,
            fps: (theora.fps_numerator, theora.fps_denominator),
            pixel_aspect,
            chroma,
            frame_count: scan.frame_count,
            audio: scan.audio.as_ref().map(|(_, rate, ch)| (*rate, *ch)),
        };
        Ok(Self {
            info,
            reader: PacketReader::new(Cursor::new(shared)),
            video_serial: scan.video_serial,
            decoder,
            theora,
            next_index: 0,
            damaged: 0,
            audio: scan.audio.map(|(ogg, _, _)| ogg),
            failed: false,
            #[cfg(test)]
            panic_at: None,
        })
    }

    /// What the file says about itself.
    #[must_use]
    pub fn info(&self) -> &MovieInfo {
        &self.info
    }

    /// The sound track as the bytes of an Ogg Vorbis file (the Vorbis packets of the movie, unchanged), or `None`
    /// if the movie has no sound.
    #[must_use]
    pub fn audio_ogg(&self) -> Option<Arc<Vec<u8>>> {
        self.audio.clone()
    }

    /// Frames the decoder refused so far.
    #[must_use]
    pub fn damaged_frames(&self) -> u64 {
        self.damaged
    }

    /// Whether the decoder panicked on a picture (a damaged file): the movie gave its last picture before it, and gives no more.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Decode the next picture; `None` at the end of the movie. A damaged frame is skipped (the clock of the
    /// frames after it is not moved), and a container that breaks halfway ends the movie there. A decoder that panics
    /// (T07-096) ends the movie there too, and [`failed`](Self::failed) says so: the game goes on where it would have after
    /// the movie, and does not stop with the decoder.
    pub fn next_frame(&mut self) -> Option<YuvFrame> {
        if self.failed {
            return None;
        }
        match catch_unwind(AssertUnwindSafe(|| self.next_frame_unguarded())) {
            Ok(frame) => frame,
            Err(panic) => {
                self.failed = true;
                tracing::warn!(
                    frame = self.next_index,
                    "the Theora decoder panicked ({}); the movie ends here",
                    payload_text(&*panic)
                );
                None
            }
        }
    }

    fn next_frame_unguarded(&mut self) -> Option<YuvFrame> {
        loop {
            let packet = match self.reader.read_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return None,
                Err(e) => {
                    tracing::warn!(error = %e, "movie container ended early");
                    return None;
                }
            };
            if packet.stream_serial() != self.video_serial || is_header(&packet.data) {
                continue;
            }
            let index = self.next_index;
            self.next_index += 1;
            #[cfg(test)]
            assert!(self.panic_at != Some(index), "the decoder fell over");
            let op = OggPacket {
                granulepos: if packet.last_in_page() {
                    packet.absgp_page() as i64
                } else {
                    -1
                },
                packet: packet.data,
                b_o_s: false,
                e_o_s: false,
                packetno: index as i64 + 3,
            };
            if let Err(e) = th_decode_packetin(&mut self.decoder, &op) {
                self.damaged += 1;
                tracing::debug!(frame = index, error = ?e, "movie frame refused by the decoder; skipped");
                continue;
            }
            match self.picture(index) {
                Some(frame) => return Some(frame),
                None => {
                    self.damaged += 1;
                    continue;
                }
            }
        }
    }

    /// Copy the picture area of the decoder's last frame out.
    fn picture(&self, index: u64) -> Option<YuvFrame> {
        let planes = th_decode_ycbcr_ref(&self.decoder).ok()?;
        let (hs, vs) = self.info.chroma.shifts();
        let (px, py) = (self.theora.pic_x, self.theora.pic_y);
        let (w, h) = (self.info.width, self.info.height);
        let crop = |plane: &theora_rs::ImgPlaneRef<'_>, x0: u32, y0: u32, cw: u32, ch: u32| {
            let mut out = Vec::with_capacity(cw as usize * ch as usize);
            for row in 0..ch {
                let start = plane.data_offset as isize
                    + (y0 + row) as isize * plane.stride as isize
                    + x0 as isize;
                let start = usize::try_from(start).ok()?;
                out.extend_from_slice(plane.data.get(start..start + cw as usize)?);
            }
            Some(out)
        };
        // The colour planes start at the colour sample the picture's first pixel lies in, and are as large as `chroma_size` says: a picture
        // that starts on an odd column or row would reach half into one sample more, which nothing could tell apart from the next row.
        let (cx0, cy0) = (px >> hs, py >> vs);
        let (cw, ch) = self.info.chroma.plane_size(w, h);
        Some(YuvFrame {
            index,
            time: index as f64 * self.info.frame_seconds(),
            width: w,
            height: h,
            chroma: self.info.chroma,
            y: crop(&planes[0], px, py, w, h)?,
            cb: crop(&planes[1], cx0, cy0, cw, ch)?,
            cr: crop(&planes[2], cx0, cy0, cw, ch)?,
        })
    }
}

/// One pass over the container: find the streams, keep the three Theora headers, count the frames, collect the
/// Vorbis packets and write them out as an Ogg file of their own.
fn scan(bytes: &Arc<[u8]>) -> Result<Scan, MovieError> {
    if !bytes.starts_with(b"OggS") {
        return Err(MovieError::NotOgg("no capture pattern".into()));
    }
    let mut reader = PacketReader::new(Cursor::new(Arc::clone(bytes)));
    let mut video: Option<u32> = None;
    let mut audio: Option<(u32, u32, u8)> = None;
    let mut theora_headers = Vec::new();
    let mut frame_count = 0u64;
    let mut vorbis: Vec<AudioPacket> = Vec::new();
    loop {
        let packet = match reader.read_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // A file cut short or damaged late still plays up to there; one that is bad from the start is no movie.
            Err(e) if theora_headers.len() < 3 => return Err(MovieError::Read(e.to_string())),
            Err(e) => {
                tracing::warn!(error = %e, "movie container is damaged; playing what is readable");
                break;
            }
        };
        let serial = packet.stream_serial();
        if packet.first_in_stream() {
            match classify(&packet.data) {
                Codec::Theora if video.is_none() => video = Some(serial),
                Codec::Vorbis if audio.is_none() && packet.data.len() >= 16 => {
                    let channels = packet.data[11];
                    let rate = u32::from_le_bytes([
                        packet.data[12],
                        packet.data[13],
                        packet.data[14],
                        packet.data[15],
                    ]);
                    audio = Some((serial, rate, channels));
                }
                _ => {}
            }
        }
        if Some(serial) == video {
            if is_header(&packet.data) {
                if theora_headers.len() < 3 {
                    theora_headers.push(packet.data);
                }
            } else {
                frame_count += 1;
            }
        } else if audio.is_some_and(|(s, _, _)| s == serial) {
            vorbis.push(AudioPacket {
                absgp: packet.absgp_page(),
                last_in_page: packet.last_in_page(),
                last_in_stream: packet.last_in_stream(),
                data: packet.data,
            });
        }
    }
    let video_serial = video.ok_or(MovieError::NoVideo)?;
    if theora_headers.len() < 3 {
        return Err(MovieError::BadHeaders(TheoraError::BadHeader));
    }
    let audio = audio.and_then(|(_, rate, channels)| {
        let ogg = remux_vorbis(&vorbis)?;
        Some((Arc::new(ogg), rate, channels))
    });
    Ok(Scan {
        video_serial,
        theora_headers,
        frame_count,
        audio,
    })
}

/// Write Vorbis packets into an Ogg file of their own, with the page breaks and granule positions they had.
fn remux_vorbis(packets: &[AudioPacket]) -> Option<Vec<u8>> {
    // Three headers and at least one block of sound, or there is nothing to play.
    if packets.len() < 4 {
        return None;
    }
    let serial = 0x5353_3232;
    let mut writer = PacketWriter::new(Vec::new());
    let last = packets.len() - 1;
    for (n, p) in packets.iter().enumerate() {
        let end = if p.last_in_stream || n == last {
            PacketWriteEndInfo::EndStream
        } else if p.last_in_page || n < 3 {
            // A header packet always ends a page (the file's headers sit on pages of their own).
            PacketWriteEndInfo::EndPage
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        let absgp = if n < 3 { 0 } else { p.absgp };
        writer
            .write_packet(p.data.clone().into_boxed_slice(), serial, end, absgp)
            .ok()?;
    }
    Some(writer.into_inner())
}
