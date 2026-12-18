//! Full-screen movies (T06-011, T06-060): the story movies that bracket the levels and the ending.
//!
//! A [`MovieScreen`] plays a list of movies one after another over the whole window, letterboxed to the picture's
//! shape, with the movie's sound, the voice-over lines and subtitles of the movie's `.srt` file and the credits of its
//! `.crt` file. The app owns one while a movie plays ([`App::movie`](crate::app)), gives it the frame time, draws
//! [`MovieScreen::frame`] and learns from [`MovieScreen::update`] when the list is done.
//!
//! What it does, from the original's movie player (read for behaviour; the code is ours):
//! * a movie can be skipped only after it has played for a second; the skip then fades the picture and sound out
//!   over half a second (`ibcStopMoviePlayback`; here Esc, Enter, Space, a mouse button, the pad's A, B, Start and Back
//!   buttons or a trigger);
//! * the voice lines are not in the movie's own sound: the subtitle file names a `.wav` for each cue and the cue starts
//!   it, so the movie is silent where the characters speak;
//! * a movie file that is missing or cannot be decoded is skipped with a log line, never an error.
//!
//! **Time.** The picture clock follows the audio's play position when the movie has sound (it holds at the start
//! until the sound is running, for at most a second) and the frame times otherwise, so picture and sound stay together.
//! A window that lost focus stops the clock and the sound.
//!
//! **Stand-ins:** the fade lengths (the original's are not read), the movie's sound on the interface bus (the original has
//! its own movie volume; the interface bus is the one the mixer plays while the level is suspended), the subtitle and
//! credits lettering (the default font, white with a shadow).

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use ss2_audio::{GameAudio, StreamConfig, StreamHandle, StreamHub};
use ss2_audio_api::{Audio, PlayParams, SoundId, VoiceId, VoiceUpdate};
use ss2_render::{Filter, ImageHandle, ImageRgba8, Renderer, UiFrame, UvRect};
use ss2_ui::scale::ScreenMetrics;
use ss2_ui::{CANVAS_H, CANVAS_W, Color, Rect, TextAlign, Vec2};
use ss2_vfs::{Vfs, VfsPath};
use ss2_video::{Cue, Movie, MovieOutcome, Playback, companion_path, parse_cues, resolve_movie};

/// A movie can be skipped once it has played this long (seconds).
pub(crate) const SKIP_AFTER: f64 = 1.0;
/// The picture and sound fade in over this long when a movie starts (seconds).
const FADE_IN: f64 = 0.4;
/// A skip fades the picture and sound out over this long (seconds).
pub(crate) const FADE_OUT: f64 = 0.5;
/// The clock waits this long for the sound to start before it runs on its own (seconds).
const AUDIO_START_WAIT: f64 = 1.0;
/// Picture and sound further apart than this are put together at once; closer ones are eased (seconds).
const SYNC_JUMP: f64 = 0.1;
/// A voice-over line later than this when its cue is reached is not played (seconds).
const VOICE_LATE: f64 = 0.5;

/// What a movie screen needs from the app while it runs.
pub(crate) struct MovieEnv<'a> {
    /// Where the movies and their text files are read from.
    pub vfs: Option<Arc<dyn Vfs>>,
    /// The sound system.
    pub audio: Option<&'a mut GameAudio>,
    /// The renderer the pictures are uploaded to (a headless run has none).
    pub renderer: Option<&'a mut Renderer>,
    /// The window's size in pixels.
    pub window: (u32, u32),
    /// Whether the window has the focus.
    pub focused: bool,
}

/// A movie opened on its own thread.
struct Opened {
    movie: Movie,
    subtitles: Vec<Cue>,
    credits: Vec<Cue>,
}

enum Current {
    /// Being read and opened.
    Opening {
        path: String,
        done: Receiver<Result<Opened, String>>,
    },
    Showing(Box<Show>),
}

/// The sound of a movie as a voice of the mixer.
struct MovieSound {
    voice: VoiceId,
    handle: StreamHandle,
    paused: bool,
    /// The volume last sent.
    gain: f32,
}

impl MovieSound {
    /// Seconds of the movie's sound the mixer has played; `None` before it has started or when the stream is not
    /// running (failed or over).
    fn position(&self) -> Option<f64> {
        let status = self.handle.status();
        let (rate, _) = status.format?;
        if status.failed.is_some() || status.ended || rate == 0 {
            return None;
        }
        let played = status.consumed_frames.saturating_sub(status.window_frames);
        (played > 0).then(|| played as f64 / f64::from(rate))
    }
}

/// A movie that is playing.
pub(crate) struct Show {
    play: Playback,
    subtitles: Vec<Cue>,
    credits: Vec<Cue>,
    /// The sounds of the subtitle cues, in the cues' order (`None` for a cue without or a sound the bank refused).
    voices: Vec<Option<SoundId>>,
    /// The next subtitle cue whose voice has not been started.
    next_voice: usize,
    sound: Option<MovieSound>,
    /// The movie's time in seconds.
    clock: f64,
    /// Seconds played (the clock without the easing), for the skip gate and the fade in.
    real: f64,
    /// Seconds spent waiting for the sound to start.
    waited: f64,
    audio_started: bool,
    /// Seconds since a skip was asked for.
    skip: Option<f64>,
    image: Option<ImageHandle>,
    rgba: Vec<u8>,
    /// The picture and sound level now (fades), `0..=1`.
    level: f32,
}

/// The list of movies being played, and what is drawn for the current one.
pub(crate) struct MovieScreen {
    queue: VecDeque<String>,
    current: Option<Current>,
    hub: Option<StreamHub>,
    frame: UiFrame,
}

#[derive(Debug)]
struct SharedBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// `true` for an input that skips a movie.
pub(crate) fn is_skip_input(input: &ss2_platform_api::InputEvent) -> bool {
    use ss2_platform_api::{GamepadAxis, GamepadButton, InputEvent, KeyCode, MouseButton};
    match *input {
        InputEvent::Key {
            key: KeyCode::Escape | KeyCode::Enter | KeyCode::Space,
            pressed: true,
            repeat: false,
        } => true,
        InputEvent::MouseButton {
            button: MouseButton::Left | MouseButton::Right,
            pressed: true,
        } => true,
        InputEvent::GamepadButton {
            button:
                GamepadButton::South
                | GamepadButton::East
                | GamepadButton::Start
                | GamepadButton::Select,
            pressed: true,
            ..
        } => true,
        InputEvent::GamepadAxis {
            axis: GamepadAxis::LeftTrigger | GamepadAxis::RightTrigger,
            value,
            ..
        } => value > 0.6,
        _ => false,
    }
}

/// The largest rectangle of shape `aspect` (width over height) centred in `area`.
pub(crate) fn letterbox(area: Rect, aspect: f32) -> Rect {
    if !(aspect.is_finite() && aspect > 0.0) || area.w <= 0.0 || area.h <= 0.0 {
        return area;
    }
    let (w, h) = if area.w / area.h > aspect {
        (area.h * aspect, area.h)
    } else {
        (area.w, area.w / aspect)
    };
    Rect {
        x: area.x + (area.w - w) / 2.0,
        y: area.y + (area.h - h) / 2.0,
        w,
        h,
    }
}

/// The picture and sound level at `real` seconds into a movie, `skip` seconds after a skip was asked for.
pub(crate) fn fade_level(real: f64, skip: Option<f64>) -> f32 {
    let fade_in = (real / FADE_IN).clamp(0.0, 1.0);
    let fade_out = skip.map_or(1.0, |s| 1.0 - (s / FADE_OUT).clamp(0.0, 1.0));
    (fade_in.min(fade_out)) as f32
}

fn read_text(vfs: &dyn Vfs, path: &str) -> Vec<Cue> {
    let Ok(path) = VfsPath::new(path) else {
        return Vec::new();
    };
    vfs.read(&path)
        .map(|bytes| parse_cues(&bytes))
        .unwrap_or_default()
}

/// Read and open the movie `reference` with its text files (on a thread of its own).
fn open_movie(vfs: &dyn Vfs, reference: &str) -> Result<Opened, String> {
    let path = match resolve_movie(vfs, reference) {
        MovieOutcome::Play(path) => path,
        other => return Err(format!("not played: {other:?}")),
    };
    let bytes = vfs.read(&path).map_err(|e| format!("cannot read: {e}"))?;
    let movie = Movie::open(bytes).map_err(|e| e.to_string())?;
    let subtitles = companion_path(path.as_str(), "srt")
        .map(|p| read_text(vfs, &p))
        .unwrap_or_default();
    let credits = companion_path(path.as_str(), "crt")
        .map(|p| read_text(vfs, &p))
        .unwrap_or_default();
    Ok(Opened {
        movie,
        subtitles,
        credits,
    })
}

impl MovieScreen {
    /// A screen that plays `movies` (install paths) in order.
    pub(crate) fn new(movies: Vec<String>) -> Self {
        Self {
            queue: movies.into(),
            current: None,
            hub: None,
            frame: UiFrame::new(),
        }
    }

    /// The frame to draw.
    pub(crate) fn frame(&self) -> &UiFrame {
        &self.frame
    }

    /// Ask to skip the movie that plays. Returns whether the skip was taken (a movie plays for a second before it
    /// can be skipped, and a skip already under way is not asked twice).
    pub(crate) fn request_skip(&mut self) -> bool {
        match &mut self.current {
            Some(Current::Showing(show)) => show.request_skip(),
            // A movie that is still being read has not been seen: it is dropped at once.
            Some(Current::Opening { .. }) => false,
            None => false,
        }
    }

    /// Go on by `dt` seconds. Returns `true` when every movie has been played (or skipped) and nothing is left.
    pub(crate) fn update(&mut self, dt: f64, env: &mut MovieEnv<'_>) -> bool {
        loop {
            match self.current.take() {
                None => {
                    let Some(next) = self.queue.pop_front() else {
                        return true;
                    };
                    let Some(vfs) = env.vfs.clone() else {
                        tracing::info!(movie = %next, "no game data: the movie is skipped");
                        continue;
                    };
                    let (tx, done) = mpsc::channel();
                    let reference = next.clone();
                    let spawned = std::thread::Builder::new()
                        .name("ss2-movie-open".into())
                        .spawn(move || {
                            let _ = tx.send(open_movie(vfs.as_ref(), &reference));
                        });
                    match spawned {
                        Ok(_) => self.current = Some(Current::Opening { path: next, done }),
                        Err(e) => tracing::warn!(
                            movie = %next, error = %e,
                            "cannot start the thread that opens a movie; skipped"
                        ),
                    }
                }
                Some(Current::Opening { path, done }) => match done.try_recv() {
                    Ok(Ok(opened)) => {
                        let info = opened.movie.info();
                        tracing::info!(
                            movie = %path,
                            size = ?(info.width, info.height),
                            frames = info.frame_count,
                            seconds = info.duration(),
                            sound = info.audio.is_some(),
                            subtitles = opened.subtitles.len(),
                            "movie starts"
                        );
                        let show = Show::start(opened, self.hub_for(env), env);
                        self.current = Some(Current::Showing(Box::new(show)));
                    }
                    Ok(Err(why)) => tracing::warn!(movie = %path, %why, "movie skipped"),
                    Err(TryRecvError::Empty) => {
                        self.current = Some(Current::Opening { path, done });
                        self.draw(env);
                        return false;
                    }
                    Err(TryRecvError::Disconnected) => tracing::warn!(
                        movie = %path,
                        "the thread that opens a movie ended without an answer; skipped"
                    ),
                },
                Some(Current::Showing(mut show)) => {
                    if show.step(dt, env) {
                        show.release(env);
                        continue;
                    }
                    self.current = Some(Current::Showing(show));
                    self.draw(env);
                    return false;
                }
            }
        }
    }

    fn hub_for(&mut self, env: &MovieEnv<'_>) -> Option<&StreamHub> {
        if self.hub.is_none() && env.audio.is_some() {
            self.hub = StreamHub::new(StreamConfig::default())
                .map_err(|e| tracing::warn!("movie sound: the stream worker did not start: {e}"))
                .ok();
        }
        self.hub.as_ref()
    }

    /// Build this frame's picture.
    fn draw(&mut self, env: &MovieEnv<'_>) {
        self.frame.clear();
        let Some(Current::Showing(show)) = &self.current else {
            return;
        };
        let Some(metrics) = ScreenMetrics::for_window(env.window.0, env.window.1) else {
            return;
        };
        show.draw(&mut self.frame, metrics.visible_area());
    }

    /// Stop everything and give the picture back to the renderer.
    pub(crate) fn release(&mut self, env: &mut MovieEnv<'_>) {
        self.queue.clear();
        if let Some(Current::Showing(show)) = &mut self.current {
            show.release(env);
        }
        self.current = None;
    }
}

impl Show {
    fn start(opened: Opened, hub: Option<&StreamHub>, env: &mut MovieEnv<'_>) -> Self {
        let Opened {
            movie,
            subtitles,
            credits,
        } = opened;
        let mut sound = None;
        if let (Some(ogg), Some(hub), Some(audio)) = (movie.audio_ogg(), hub, env.audio.as_deref())
        {
            let (reader, handle) = hub.open_source(Box::new(Cursor::new(SharedBytes(ogg))), false);
            match audio
                .engine()
                .play_stream(reader, &PlayParams::ui().with_volume(0.0))
            {
                Ok(voice) => {
                    sound = Some(MovieSound {
                        voice,
                        handle,
                        paused: false,
                        gain: 0.0,
                    });
                }
                Err(e) => tracing::warn!("movie sound not played: {e}"),
            }
        }
        // The voice-over lines are asked for now so that they are loaded by the time their cues come.
        let voices = subtitles
            .iter()
            .map(|cue| {
                let path = cue.sound.as_deref()?;
                let audio = env.audio.as_deref_mut()?;
                Some(audio.resources().sound(path))
            })
            .collect();
        Self {
            play: Playback::new(movie),
            subtitles,
            credits,
            voices,
            next_voice: 0,
            sound,
            clock: 0.0,
            real: 0.0,
            waited: 0.0,
            audio_started: false,
            skip: None,
            image: None,
            rgba: Vec::new(),
            level: 0.0,
        }
    }

    fn request_skip(&mut self) -> bool {
        if self.skip.is_some() || self.real < SKIP_AFTER {
            return false;
        }
        self.skip = Some(0.0);
        true
    }

    /// Move the clock by `dt` seconds, following the sound. Returns whether the movie's time is over.
    fn step(&mut self, dt: f64, env: &mut MovieEnv<'_>) -> bool {
        // A window without the focus stops the picture and the sound.
        if let Some(sound) = &mut self.sound
            && sound.paused == env.focused
            && let Some(audio) = env.audio.as_deref()
        {
            sound.paused = !env.focused;
            audio.engine().set_voice_paused(sound.voice, sound.paused);
        }
        if !env.focused {
            return false;
        }
        self.real += dt;
        if let Some(skip) = &mut self.skip {
            *skip += dt;
            if *skip >= FADE_OUT {
                return true;
            }
        }
        self.advance_clock(dt);
        self.level = fade_level(self.real, self.skip);
        if let (Some(sound), Some(audio)) = (&mut self.sound, env.audio.as_deref())
            && (sound.gain - self.level).abs() > 0.004
        {
            sound.gain = self.level;
            let update = VoiceUpdate {
                volume: Some(self.level),
                ..VoiceUpdate::default()
            };
            let _ = audio.engine().update_voice(sound.voice, &update);
        }
        self.start_voices(env);
        if self.play.update(self.clock) {
            self.upload(env);
        }
        let seconds = self.play.info().duration();
        self.play.is_finished(self.clock) || self.clock > seconds + 2.0
    }

    fn advance_clock(&mut self, dt: f64) {
        let heard = self.sound.as_ref().and_then(MovieSound::position);
        match heard {
            Some(position) if !self.audio_started => {
                self.audio_started = true;
                self.clock = position;
            }
            Some(position) => {
                self.clock += dt;
                let apart = position - self.clock;
                if apart.abs() > SYNC_JUMP {
                    self.clock = position;
                } else {
                    self.clock += apart * 0.1;
                }
            }
            None if self.sound.is_some()
                && !self.audio_started
                && self.waited < AUDIO_START_WAIT =>
            {
                self.waited += dt;
            }
            None => self.clock += dt,
        }
    }

    /// Start the voice-over of every subtitle cue the clock has reached.
    fn start_voices(&mut self, env: &mut MovieEnv<'_>) {
        while let Some(cue) = self.subtitles.get(self.next_voice) {
            if cue.start > self.clock {
                break;
            }
            let late = self.clock - cue.start;
            if let (Some(Some(sound)), Some(audio)) =
                (self.voices.get(self.next_voice), env.audio.as_deref_mut())
                && late <= VOICE_LATE
                && self.skip.is_none()
                && let Err(e) = audio.play(*sound, &PlayParams::ui())
            {
                tracing::warn!("a movie's voice-over was not played: {e}");
            }
            self.next_voice += 1;
        }
    }

    /// Put the picture due now on the GPU in place of the last one.
    fn upload(&mut self, env: &mut MovieEnv<'_>) {
        let (Some(frame), Some(renderer)) = (self.play.current(), env.renderer.as_deref_mut())
        else {
            return;
        };
        frame.to_rgba(&mut self.rgba);
        let image = ImageRgba8 {
            width: frame.width,
            height: frame.height,
            pixels: std::mem::take(&mut self.rgba),
        };
        match renderer.create_image(&image) {
            Ok(handle) => {
                if let Some(old) = self.image.replace(handle) {
                    renderer.destroy_image(old);
                }
            }
            Err(e) => tracing::warn!(error = %e, "a movie picture was not uploaded"),
        }
        self.rgba = image.pixels;
    }

    fn draw(&self, frame: &mut UiFrame, area: Rect) {
        let info = self.play.info();
        let shown = letterbox(area, info.display_aspect());
        let v = self.level;
        if let Some(image) = self.image {
            frame.image_ex(
                image,
                shown,
                UvRect::FULL,
                Color([v, v, v, 1.0]),
                Filter::Linear,
            );
        }
        // The lines that belong to the clock: subtitles at the foot of the picture, credits where they say.
        let size = (shown.h / 16.0).clamp(14.0, 56.0);
        let lines: Vec<&str> = self
            .subtitles
            .iter()
            .filter(|c| c.start <= self.clock && self.clock < c.end && !c.text.is_empty())
            .flat_map(|c| c.text.lines())
            .collect();
        let mut y = shown.y + shown.h - size * 1.3 * lines.len() as f32 - size * 1.5;
        for line in lines {
            shadowed(
                frame,
                Vec2 {
                    x: shown.x + shown.w / 2.0,
                    y,
                },
                line,
                size,
                v,
                TextAlign::Center,
            );
            y += size * 1.3;
        }
        let (sx, sy) = (CANVAS_W / 640.0, CANVAS_H / 480.0);
        for cue in self
            .credits
            .iter()
            .filter(|c| c.start <= self.clock && self.clock < c.end)
        {
            let Some((px, py)) = cue.pos else { continue };
            let mut y = shown.y + py * sy * (shown.h / CANVAS_H);
            let x = shown.x + px * sx * (shown.w / CANVAS_W);
            for (i, line) in cue.text.lines().enumerate() {
                let line_size = if i == 0 { size * 1.1 } else { size };
                shadowed(frame, Vec2 { x, y }, line, line_size, v, TextAlign::Left);
                y += line_size * 1.3;
            }
        }
    }

    fn release(&mut self, env: &mut MovieEnv<'_>) {
        if let (Some(sound), Some(audio)) = (&self.sound, env.audio.as_deref()) {
            audio.engine().stop(sound.voice, 30.0);
        }
        self.sound = None;
        if let (Some(image), Some(renderer)) = (self.image.take(), env.renderer.as_deref_mut()) {
            renderer.destroy_image(image);
        }
    }
}

/// White lettering with a dark shadow, at `level` brightness.
fn shadowed(frame: &mut UiFrame, at: Vec2, text: &str, size: f32, level: f32, align: TextAlign) {
    let shadow = Vec2 {
        x: at.x + size * 0.06,
        y: at.y + size * 0.06,
    };
    frame.text(
        shadow,
        text.to_owned(),
        size,
        Color([0.0, 0.0, 0.0, 0.85 * level]),
        align,
    );
    frame.text(
        at,
        text.to_owned(),
        size,
        Color([1.0, 1.0, 1.0, level]),
        align,
    );
}

#[cfg(test)]
#[path = "movie_screen_tests.rs"]
mod tests;
