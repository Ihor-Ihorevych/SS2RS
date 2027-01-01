//! Full-screen movies (T06-011, T06-060): the story movies that bracket the levels and the ending.
//!
//! A [`MovieScreen`] plays a list of movies one after another over the whole window, letterboxed to the picture's
//! shape, with the movie's sound, the voice-over lines and subtitles of the movie's `.srt` file and the credits of its
//! `.crt` file. The app owns one while a movie plays ([`App::movie`](crate::app)), gives it the frame time, draws
//! [`MovieScreen::frame`] and learns from [`MovieScreen::update`] when the list is done.
//!
//! What it does, from the original's movie player (read for behaviour; the code is ours):
//! * a movie can be skipped only after it has played for a second; the skip then fades the picture and sound out
//!   over half a second, linearly (`ibcStopMoviePlayback`; here Esc, Enter, Space, a mouse button, the pad's A, B, Start and Back
//!   buttons or a trigger);
//! * the voice lines are not in the movie's own sound: the subtitle file names a `.wav` for each cue and the cue starts
//!   it, so the movie is silent where the characters speak;
//! * a movie file that is missing or cannot be decoded is skipped with a log line, never an error.
//!
//! **Time.** The picture clock follows the audio's play position when the movie has sound (it holds at the start
//! until the sound is heard, for at most a second) and the frame times otherwise, so picture and sound stay together.
//! The position is what is *heard*, not what the mixer has played: the mix-ahead and the output's own delay
//! ([`output_lead`]) are taken off it, and a voice-over line is started that much before its cue so that it is heard
//! when the cue's subtitle appears (T06-091). A window that lost focus stops the clock and the sound.
//!
//! **Pictures.** Each picture is written into one texture that the movie keeps ([`ss2_render::Renderer::update_image`]);
//! a new image is made only for the first picture of a movie.
//!
//! **Fades and volume (T06-062).** The original has no fade in: a movie starts at full picture and sound. A skip fades
//! both out linearly over [`FADE_OUT`] (half a second): a black cover over the picture and the lettering, and the sound
//! down to nothing. The movie's sound level is the options' movie volume (`snd_fMovieVolume`, its own slider on the
//! sound page, default 0.9), used as it is, not scaled by the effects volume ([`movie_gain`]).
//!
//! **Lettering (T06-062).** The original draws the subtitle lines and the credits on a 640 by 480 screen (forced to
//! 4:3 when the window is not): subtitles centred in a stack that ends 60 units above the bottom, each line on a half
//! transparent black bar, no fade; credits are not scrolled but placed: each cue's text sits centred on the cue's `pos`
//! (the cue's place is the corner of a 100 by 100 box the lines are centred in), the first line in a larger face, and
//! fades in over the first second of the cue and out over the last. Ours follows that, with the player's subtitle
//! size, bar and colour choice (`AccessibilitySettings::subtitle_style`) on the subtitles, long lines wrapped to the
//! screen and the speakers the player turned off left out (T06-012b, `movie_subtitles`).
//!
//! **Stand-ins:** the movie's sound on the interface bus (the mixer keeps that bus while the level is suspended), so the
//! interface slider is divided out of the movie volume; the sound's fade starts from the movie volume (the original's
//! start value for it is not seen set anywhere); the font sizes (the original's are the fonts' own, scaled) and the
//! width of the subtitle bars (estimated from the text, there is no text measure here).

use crate::movie_subtitles;
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use ss2_audio::{GameAudio, StreamConfig, StreamHandle, StreamHub};
use ss2_audio_api::{Audio, PlayParams, SoundId, VoiceId, VoiceUpdate};
use ss2_game::settings::SpeechSettings;
use ss2_render::{Filter, ImageHandle, ImageRgba8, Renderer, UiFrame, UvRect};
use ss2_ui::accessibility::SubtitleStyle;
use ss2_ui::{Color, Rect, TextAlign, Vec2};
use ss2_vfs::{Vfs, VfsPath};
use ss2_video::{Cue, Movie, MovieOutcome, Playback, companion_path, parse_cues, resolve_movie};

/// A movie can be skipped once it has played this long (seconds).
pub(crate) const SKIP_AFTER: f64 = 1.0;
/// A skip fades the picture, the lettering and the sound out over this long (seconds), linearly.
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
    /// The movie volume the options give (`0..=1`; see [`movie_gain`]): the sound's fade is multiplied by it.
    pub volume: f32,
    /// How the player wants subtitles to look (size, bar behind them, colour).
    pub style: SubtitleStyle,
    /// Whose subtitles the player wants written (the Game options' boxes, T06-012b).
    pub speech: SpeechSettings,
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
    /// The volume last sent.
    gain: f32,
    /// The furthest the heard position has been (it never goes back, whatever the lead does).
    heard: f64,
}

/// How long the movie's sound takes to get from the mixer to the ears, in seconds: the mix-ahead the engine keeps plus the
/// output's own delay (T06-091).
pub(crate) fn output_lead(latency_ms: f32, output_delay_ms: Option<f32>) -> f64 {
    let ms = |v: f32| {
        if v.is_finite() {
            f64::from(v.max(0.0))
        } else {
            0.0
        }
    };
    (ms(latency_ms) + output_delay_ms.map_or(0.0, ms)) / 1000.0
}

/// Seconds of a movie's sound that have been heard: the frames the mixer has played, less the `lead` they are still on their way
/// (never below zero, never less than `before`). `None` while nothing has been heard yet.
pub(crate) fn heard_seconds(played_frames: u64, rate: u32, lead: f64, before: f64) -> Option<f64> {
    if rate == 0 {
        return None;
    }
    let heard = played_frames as f64 / f64::from(rate) - lead.max(0.0);
    (heard > 0.0).then(|| heard.max(before))
}

impl MovieSound {
    /// Seconds of the movie's sound that were heard, `lead` seconds behind what the mixer has played ([`output_lead`]); `None`
    /// before it is heard or when the stream is not running (failed or over).
    fn position(&mut self, lead: f64) -> Option<f64> {
        let status = self.handle.status();
        let (rate, _) = status.format?;
        if status.failed.is_some() || status.ended {
            return None;
        }
        let played = status.consumed_frames.saturating_sub(status.window_frames);
        let heard = heard_seconds(played, rate, lead, self.heard)?;
        self.heard = heard;
        Some(heard)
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
    /// The voice-over lines started so far that may still be heard.
    spoken: Vec<VoiceId>,
    /// The window has no focus: the picture, the sound and the voice-over stand still.
    held: bool,
    /// The focus is back and no frame has been since.
    returned: bool,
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
    /// The options' movie volume, `0..=1`.
    volume: f32,
}

/// The list of movies being played, and what is drawn for the current one.
pub(crate) struct MovieScreen {
    queue: VecDeque<String>,
    current: Option<Current>,
    hub: Option<StreamHub>,
    frame: UiFrame,
    /// The line at the foot of the screen (T08-171).
    note: Option<String>,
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
            key: KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space,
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

/// The picture, lettering and sound level `skip` seconds after a skip was asked for (1 before it): a straight line down
/// to 0 over [`FADE_OUT`], as the original's.
pub(crate) fn fade_level(skip: Option<f64>) -> f32 {
    skip.map_or(1.0, |s| (1.0 - s / FADE_OUT).clamp(0.0, 1.0) as f32)
}

/// The volume of a movie's sound on its bus, from the options. The original plays the movie at the movie volume
/// (`snd_fMovieVolume`, its own slider, T06-062) as it stands: neither the effects volume nor anything else scales it.
/// Ours plays on the interface bus (the one bus the mixer keeps while it holds the level behind the movie quiet), and
/// that bus has its own slider, so the movie volume is divided by the interface bus's: the two cancel and the sound is
/// as loud as the movie volume says (an interface volume of zero keeps the movie quiet, as it keeps every sound on that
/// bus, and a movie volume above the interface bus's cannot be reached).
pub(crate) fn movie_gain(movie: f32, interface_bus: f32) -> f32 {
    if !(movie.is_finite() && interface_bus.is_finite()) || interface_bus <= 0.0 {
        return 0.0;
    }
    (movie.clamp(0.0, 1.0) / interface_bus.clamp(0.0, 1.0)).min(1.0)
}

/// The original's text screen is 640 by 480 units (its 4:3 shape is [`text_area`]'s).
const TEXT_W: f32 = 640.0;
/// The bottom of the subtitle stack on that screen (the last line ends 2 units above it).
const SUBTITLE_BOTTOM: f32 = 420.0;
/// Between two lines of text (units of the 640 by 480 screen).
const LINE_GAP: f32 = 2.0;
/// The line about the others (T08-171): under the subtitles.
const NOTE_TOP: f32 = 440.0;
const NOTE_SIZE: f32 = 16.0;
/// The lettering sizes (units of the 640 by 480 screen); stand-ins for the original's fonts.
const SUBTITLE_SIZE: f32 = 22.0;
const CREDIT_TITLE_SIZE: f32 = 24.0;
const CREDIT_BODY_SIZE: f32 = 18.0;
/// The credits centre their lines in a box this many units square whose corner is the cue's place.
const CREDIT_BOX: f32 = 100.0;
/// A credit cue fades in and out over this long (seconds).
const CREDIT_FADE: f64 = 1.0;

/// How opaque the credit cue `start..end` is at `clock`: in over its first second, out over its last, 0 outside.
pub(crate) fn credit_alpha(clock: f64, start: f64, end: f64) -> f32 {
    if clock <= start || clock >= end {
        return 0.0;
    }
    (((clock - start) / CREDIT_FADE).clamp(0.0, 1.0))
        .min(((end - clock) / CREDIT_FADE).clamp(0.0, 1.0)) as f32
}

/// The area the lettering is laid out in: the largest 4:3 rectangle of the window (all of it when the window is 4:3).
pub(crate) fn text_area(window: (u32, u32)) -> Option<Rect> {
    picture_rect(window, 4.0 / 3.0)
}

/// The picture's rectangle in a window of `window` pixels, in the canvas units the screens are drawn in (the whole
/// window is `ScreenMetrics::visible_area`): the largest rectangle of the picture's shape, centred.
pub(crate) fn picture_rect(window: (u32, u32), aspect: f32) -> Option<Rect> {
    let metrics = crate::window_metrics(window.0, window.1)?;
    Some(letterbox(metrics.visible_area(), aspect))
}

/// How the movie's clock follows the audio's play position: `clock` is moved by `dt`, then put at `position` when
/// they are further apart than [`SYNC_JUMP`] and a tenth of the way to it otherwise (no visible steps).
fn follow_audio(clock: f64, dt: f64, position: f64) -> f64 {
    let clock = clock + dt;
    let apart = position - clock;
    if apart.abs() > SYNC_JUMP {
        position
    } else {
        clock + apart * 0.1
    }
}

/// The opening movies the install has, in the order they play.
pub(crate) fn boot_movies(vfs: &dyn Vfs) -> Vec<String> {
    const OTHER: &str = "Content/SeriousSam2/Movies/NTSC/Boot_3rdParty.ogv";
    const BOOT: &str = "Content/SeriousSam2/Movies/NTSC/Boot.ogv";
    let has = |path: &str| VfsPath::new(path).is_ok_and(|p| vfs.exists(&p));
    // The original names the first only when the file is there, and plays the second without asking.
    let mut movies = Vec::new();
    if has(OTHER) {
        movies.push(OTHER.to_owned());
    }
    if has(BOOT) {
        movies.push(BOOT.to_owned());
    }
    movies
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
            note: None,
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

    /// Whether the movie that plays has been seen for long enough to be skipped (T08-171).
    pub(crate) fn may_be_skipped(&self) -> bool {
        matches!(&self.current, Some(Current::Showing(show)) if show.real >= SKIP_AFTER)
    }

    /// T08-171: it is over for the whole team: what plays fades out, however short it was seen, and nothing follows it.
    /// One that stands still for want of the focus has no time to fade in: it is gone at once.
    pub(crate) fn end(&mut self, env: &mut MovieEnv<'_>) {
        self.note = None;
        self.queue.clear();
        match &mut self.current {
            Some(Current::Showing(show)) if !show.held => {
                show.skip.get_or_insert(0.0);
            }
            _ => self.release(env),
        }
    }

    /// T08-171: a line at the foot of the screen: who else wants to skip, or that the others are waited for.
    pub(crate) fn write(&mut self, note: Option<String>, env: &MovieEnv<'_>) {
        self.note = note;
        self.draw(env);
    }

    /// The focus went or came back: hold the movie or let it go on, now. A phone draws no frame once the app has left the screen, so
    /// [`Self::update`] would come too late (T03-155).
    pub(crate) fn follow_focus(&mut self, env: &MovieEnv<'_>) {
        if let Some(Current::Showing(show)) = &mut self.current {
            show.hold(env);
        }
    }

    /// Whether a movie is on the screen and runs.
    pub(crate) fn is_seen(&self) -> bool {
        matches!(&self.current, Some(Current::Showing(show)) if !show.held)
    }

    /// Whether the movie that plays stands still for want of the focus.
    pub(crate) fn is_held(&self) -> bool {
        matches!(&self.current, Some(Current::Showing(show)) if show.held)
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
        if let Some(Current::Showing(show)) = &self.current
            && let Some(shown) = picture_rect(env.window, show.play.info().display_aspect())
        {
            let text = text_area(env.window).unwrap_or(shown);
            show.draw(&mut self.frame, shown, text, &env.style, &env.speech);
        }
        if let (Some(note), Some(text)) = (&self.note, text_area(env.window)) {
            let unit = text.w / TEXT_W;
            let at = Vec2 {
                x: text.x + text.w / 2.0,
                y: text.y + NOTE_TOP * unit,
            };
            let size = NOTE_SIZE * unit;
            self.frame
                .text(at, note.clone(), size, Color([1.0; 4]), TextAlign::Center);
        }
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
                        gain: 0.0,
                        heard: 0.0,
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
            spoken: Vec::new(),
            held: false,
            returned: false,
            clock: 0.0,
            real: 0.0,
            waited: 0.0,
            audio_started: false,
            skip: None,
            image: None,
            rgba: Vec::new(),
            level: 1.0,
            volume: env.volume.clamp(0.0, 1.0),
        }
    }

    fn request_skip(&mut self) -> bool {
        if self.skip.is_some() || self.real < SKIP_AFTER {
            return false;
        }
        self.skip = Some(0.0);
        true
    }

    /// A window without the focus stops the picture, the sound and the line being spoken; with it they go on.
    fn hold(&mut self, env: &MovieEnv<'_>) {
        if self.held != env.focused {
            return;
        }
        self.held = !env.focused;
        self.returned = env.focused;
        if let Some(audio) = env.audio.as_deref() {
            for voice in self
                .sound
                .iter()
                .map(|s| s.voice)
                .chain(self.spoken.iter().copied())
            {
                audio.engine().set_voice_paused(voice, self.held);
            }
        }
    }

    /// Move the clock by `dt` seconds, following the sound. Returns whether the movie's time is over.
    fn step(&mut self, dt: f64, env: &mut MovieEnv<'_>) -> bool {
        self.hold(env);
        if self.held {
            return false;
        }
        // The first frame after it brings the whole time away (a phone draws none in the background).
        let dt = if std::mem::take(&mut self.returned) {
            0.0
        } else {
            dt
        };
        self.real += dt;
        if let Some(skip) = &mut self.skip {
            *skip += dt;
            if *skip >= FADE_OUT {
                return true;
            }
        }
        let lead = env.audio.as_deref().map_or(0.0, |audio| {
            let status = audio.engine().status();
            output_lead(status.latency_ms, status.output_delay_ms)
        });
        self.advance_clock(dt, lead);
        self.level = fade_level(self.skip);
        self.volume = env.volume.clamp(0.0, 1.0);
        let heard = self.level * self.volume;
        if let (Some(sound), Some(audio)) = (&mut self.sound, env.audio.as_deref())
            && (sound.gain - heard).abs() > 0.004
        {
            sound.gain = heard;
            let update = VoiceUpdate {
                volume: Some(heard),
                ..VoiceUpdate::default()
            };
            let _ = audio.engine().update_voice(sound.voice, &update);
            if self.skip.is_some() {
                for voice in &self.spoken {
                    let _ = audio.engine().update_voice(*voice, &update);
                }
            }
        }
        self.start_voices(env, lead);
        if self.play.update(self.clock) {
            self.upload(env);
        }
        let seconds = self.play.info().duration();
        self.play.is_finished(self.clock) || self.clock > seconds + 2.0
    }

    fn advance_clock(&mut self, dt: f64, lead: f64) {
        let heard = self.sound.as_mut().and_then(|sound| sound.position(lead));
        match heard {
            Some(position) if !self.audio_started => {
                self.audio_started = true;
                self.clock = position;
            }
            Some(position) => self.clock = follow_audio(self.clock, dt, position),
            None if self.sound.is_some()
                && !self.audio_started
                && self.waited < AUDIO_START_WAIT =>
            {
                self.waited += dt;
            }
            None => self.clock += dt,
        }
    }

    /// Start the voice-over of every subtitle cue the clock will have reached when the voice is heard, `lead` seconds on
    /// (the subtitle shows at the cue's time by the clock, which is what is heard).
    fn start_voices(&mut self, env: &mut MovieEnv<'_>, lead: f64) {
        let due = self.clock + lead;
        while let Some(cue) = self.subtitles.get(self.next_voice) {
            if cue.start > due {
                break;
            }
            let late = due - cue.start;
            if let (Some(Some(sound)), Some(audio)) =
                (self.voices.get(self.next_voice), env.audio.as_deref_mut())
                && late <= VOICE_LATE
                && self.skip.is_none()
            {
                match audio.play(*sound, &PlayParams::ui().with_volume(self.volume)) {
                    Ok(voice) => {
                        self.spoken.retain(|v| audio.engine().is_playing(*v));
                        self.spoken.push(voice);
                    }
                    Err(e) => tracing::warn!("a movie's voice-over was not played: {e}"),
                }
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
        // The picture goes into the one texture the movie keeps; a new one is made only for the first picture or when the
        // size changes.
        let updated = match self.image {
            Some(handle) if renderer.image_size(handle) == Some((image.width, image.height)) => {
                match renderer.update_image(handle, &image) {
                    Ok(()) => true,
                    Err(e) => {
                        tracing::warn!(error = %e, "a movie picture was not updated");
                        false
                    }
                }
            }
            _ => false,
        };
        if !updated {
            match renderer.create_image(&image) {
                Ok(handle) => {
                    if let Some(old) = self.image.replace(handle) {
                        renderer.destroy_image(old);
                    }
                }
                Err(e) => tracing::warn!(error = %e, "a movie picture was not uploaded"),
            }
        }
        self.rgba = image.pixels;
    }

    fn draw(
        &self,
        frame: &mut UiFrame,
        shown: Rect,
        text: Rect,
        style: &SubtitleStyle,
        speech: &SpeechSettings,
    ) {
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
        // The lines that belong to the clock: subtitles in a stack above the foot of the screen, credits where they say.
        let unit = text.w / TEXT_W;
        let size = SUBTITLE_SIZE * style.size_factor;
        // T06-012b: only the speakers the player wants written, wrapped to the text screen.
        let room = (SUBTITLE_BOTTOM, LINE_GAP);
        let (lines, size) =
            movie_subtitles::fitting(&self.subtitles, self.clock, speech, size, room);
        let step = size + LINE_GAP;
        let mut y = SUBTITLE_BOTTOM - step * lines.len() as f32;
        for line in lines {
            let center = text.x + text.w / 2.0;
            // The bar is as wide as the line is estimated to be, with a margin.
            let half =
                (movie_subtitles::width(&line, size) + movie_subtitles::BAR_PAD) * unit / 2.0;
            if style.background_alpha > 0.0 {
                frame.quad(
                    Rect {
                        x: center - half,
                        y: text.y + y * unit,
                        w: half * 2.0,
                        h: size * unit,
                    },
                    Color([0.0, 0.0, 0.0, style.background_alpha * v]),
                );
            }
            let [r, g, b] = style.text;
            frame.text(
                Vec2 {
                    x: center,
                    y: text.y + y * unit,
                },
                line,
                size * unit,
                Color([r, g, b, v]),
                TextAlign::Center,
            );
            y += step;
        }
        for cue in &self.credits {
            let alpha = credit_alpha(self.clock, cue.start, cue.end) * v;
            let Some((px, py)) = cue.pos.filter(|_| alpha > 0.0) else {
                continue;
            };
            let x = text.x + (px + CREDIT_BOX / 2.0) * unit;
            let mut y = py;
            for (i, line) in cue.text.lines().enumerate() {
                let line_size = if i == 0 {
                    CREDIT_TITLE_SIZE
                } else {
                    CREDIT_BODY_SIZE
                };
                // Centred in the box: the line's own height is centred on the box's middle, line after line.
                frame.text(
                    Vec2 {
                        x,
                        y: text.y + (y + (CREDIT_BOX - line_size) / 2.0) * unit,
                    },
                    line.to_owned(),
                    line_size * unit,
                    Color([1.0, 1.0, 1.0, alpha]),
                    TextAlign::Center,
                );
                y += CREDIT_BODY_SIZE + LINE_GAP;
            }
        }
    }

    fn release(&mut self, env: &mut MovieEnv<'_>) {
        if let (Some(sound), Some(audio)) = (&self.sound, env.audio.as_deref()) {
            audio.engine().stop(sound.voice, 30.0);
        }
        self.sound = None;
        // T08-172: a movie that was skipped or left takes the line being spoken with it; one seen to its end lets it finish.
        if (self.skip.is_some() || !self.play.is_finished(self.clock))
            && let Some(audio) = env.audio.as_deref()
        {
            for voice in self.spoken.drain(..) {
                audio.engine().stop(voice, 30.0);
            }
        }
        if let (Some(image), Some(renderer)) = (self.image.take(), env.renderer.as_deref_mut()) {
            renderer.destroy_image(image);
        }
    }
}

#[cfg(test)]
#[path = "movie_screen_tests.rs"]
pub(crate) mod tests;
