//! What the operating system's own screen furniture asks of the app (T03-008): hiding the system bars (immersive
//! mode) and the **safe insets**, the strips along the window's edges that a notch, rounded corners or a gesture bar
//! cover.
//!
//! The windowing library knows neither, so a platform that has them registers a [`SystemUi`] once at start-up
//! ([`set_system_ui`]; Android's entry point does, with JNI calls); everywhere else nothing is registered and the
//! window has no insets. For a try-out on a PC, `SS2_SAFE_INSETS=left,top,right,bottom` (pixels) stands in for a
//! phone's cut-outs.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

#[cfg(feature = "gamepad")]
use crate::gamepad::android_pads::PadDevice;

/// The environment variable that gives the insets on a platform that has none of its own.
pub const SAFE_INSETS_ENV: &str = "SS2_SAFE_INSETS";

/// How far into the window, from each edge, the system may cover it, in physical pixels. Everything the player has to
/// see or touch stays inside the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SafeInsets {
    /// From the left edge.
    pub left: f32,
    /// From the top edge.
    pub top: f32,
    /// From the right edge.
    pub right: f32,
    /// From the bottom edge.
    pub bottom: f32,
}

impl SafeInsets {
    /// No insets: the whole window is safe.
    pub const ZERO: SafeInsets = SafeInsets {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    /// Whether every side is zero.
    pub fn is_zero(&self) -> bool {
        *self == Self::ZERO
    }

    /// The larger inset on each side (the system bars and a cut-out each report their own).
    pub fn union(self, other: SafeInsets) -> SafeInsets {
        SafeInsets {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// The insets made fit for a window of `width` by `height` pixels: a side that is negative or not a number counts
    /// as 0, and no side takes more than a third of its axis, so that a wrong answer can never leave a window with
    /// no room (or less than a third of it) for the picture.
    pub fn sanitized(self, width: u32, height: u32) -> SafeInsets {
        let side = |value: f32, axis: u32| {
            if value.is_finite() && value > 0.0 {
                value.min(axis as f32 / 3.0)
            } else {
                0.0
            }
        };
        SafeInsets {
            left: side(self.left, width),
            top: side(self.top, height),
            right: side(self.right, width),
            bottom: side(self.bottom, height),
        }
    }

    /// Parse `left,top,right,bottom` (pixels, decimal, any spaces); `None` for anything else.
    pub fn parse(text: &str) -> Option<SafeInsets> {
        let mut parts = text.split(',').map(|part| part.trim().parse::<f32>());
        let insets = SafeInsets {
            left: parts.next()?.ok()?,
            top: parts.next()?.ok()?,
            right: parts.next()?.ok()?,
            bottom: parts.next()?.ok()?,
        };
        (parts.next().is_none()).then_some(insets)
    }
}

/// What a platform does for the system's screen furniture. Methods may be called from the window thread at any time
/// and must not block for long.
pub trait SystemUi: Send + Sync {
    /// Hide the system bars (status and navigation) and let a swipe from the edge show them briefly. Called when the
    /// window appears and whenever the app regains the focus, since the system shows the bars again after a dialog.
    fn enter_immersive(&self);

    /// The insets now (they change with the orientation and when the bars come and go).
    fn safe_insets(&self) -> SafeInsets;

    /// The text on the system clipboard, if there is any and the platform has one.
    fn clipboard_text(&self) -> Option<String> {
        None
    }

    /// Show a web address in the app the system has for it (T10-171, [`crate::link::open_link`]). `false` when there is none.
    fn open_link(&self, _url: &str) -> bool {
        false
    }

    /// Ask, in the platform's own dialog, whether to open the group at `url` or to send a report of this run (Android, T03-123).
    /// `false` when the platform has no such dialog; the link is then opened as any other.
    fn ask_about_group(&self, _url: &str) -> bool {
        false
    }

    /// Where the page `url` leads to (its `Location`), without going there; empty when it leads nowhere, `None` without an answer
    /// (T12-029). Blocks on the network, so it is called from a thread of its own.
    fn redirect_of(&self, _url: &str) -> Option<String> {
        None
    }

    /// The language the player has set, as `ru-RU` or `zh-Hant-TW` (T10-175); `None` when the platform says it otherwise.
    fn language(&self) -> Option<String> {
        None
    }

    /// The seconds to add to UTC for the player's clock at `at` (T10-175); `None` when the platform says it otherwise.
    fn utc_offset_seconds(&self, _at: SystemTime) -> Option<i32> {
        None
    }

    /// Whether the system has destroyed the app's screen for good (Android: the app was swiped away, T03-097). The window
    /// loop asks while there is no window, and ends when it is so.
    fn is_gone(&self) -> bool {
        false
    }

    /// The gamepads the system has now (Android, T03-111). `None` when it cannot say.
    #[cfg(feature = "gamepad")]
    fn pads(&self) -> Option<Vec<PadDevice>> {
        None
    }

    /// Ask for the refresh rate of the screen that suits `limit` frames a second ([`refresh_for`]); 0: the system's own choice.
    /// The system may not follow: [`SystemUi::refresh_rate`] says what came of it (T03-129).
    fn prefer_frame_rate(&self, _limit: u32) {}

    /// How many times a second the screen shows a new picture now; `None` when the platform says it otherwise.
    fn refresh_rate(&self) -> Option<f32> {
        None
    }

    /// Keep the system's own swipes (Android's Back gesture from the left and right edges) off the lower part of the window's
    /// two side edges while `on`, and give them back when not: a thumb that lands there to steer or to look is not asking to
    /// go back (T03-144). `width` and `height` are the window's, in pixels. Called every frame, so an implementation does
    /// nothing when the answer has not changed.
    fn keep_edge_swipes(&self, _on: bool, _width: u32, _height: u32) {}

    /// Keep the screen from going dark while `on`, or let it (Android, T03-168). Called every frame, so an implementation does
    /// nothing when the answer has not changed. On from the start and after every [`SystemUi::enter_immersive`].
    fn keep_screen_on(&self, _on: bool) {}

    /// Take every touch and key that waits and answer it unseen ([`answer_input`]). Returns how many there were.
    fn answer_input(&self) -> usize {
        0
    }

    /// A short tick under the finger that has pressed a button on the screen (T03-073). It follows the system's own setting for
    /// touch vibration, so that a player who has turned that off feels nothing. It must not wait for the system, and one the system
    /// refuses is told once and then left alone. Nothing on a platform that has none.
    fn haptic_tick(&self) {}
}

/// Of the refresh rates a screen has (`offered`), the lowest that shows every one of `limit` frames a second for equally long:
/// `limit` itself or a multiple of it. `None` without a limit, or when no rate fits (T03-129).
pub fn refresh_for(limit: u32, offered: &[f32]) -> Option<f32> {
    if limit == 0 {
        return None;
    }
    offered
        .iter()
        .copied()
        .filter(|rate| {
            // Screens say 59.94 or 60.000004 for 60.
            let times = rate / limit as f32;
            times > 0.98 && (times - times.round()).abs() < 0.02
        })
        .min_by(f32::total_cmp)
}

static SYSTEM_UI: OnceLock<Box<dyn SystemUi>> = OnceLock::new();

/// Register the platform's [`SystemUi`]. The first call wins; later calls do nothing.
pub fn set_system_ui(ui: Box<dyn SystemUi>) {
    let _ = SYSTEM_UI.set(ui);
}

/// The registered [`SystemUi`], if the platform has one.
pub fn system_ui() -> Option<&'static dyn SystemUi> {
    SYSTEM_UI.get().map(|ui| &**ui)
}

/// How tall a stretch of each side edge Android lets an app take the system's swipes off, in dp (it ignores the rest).
const EDGE_SWIPE_HEIGHT_DP: f32 = 200.0;

/// How wide the strip along the edge is, in dp: the Back swipe begins within about 30 dp of the edge, wider when the player has
/// turned its sensitivity up.
const EDGE_SWIPE_WIDTH_DP: f32 = 48.0;

/// The strips (left, top, right, bottom, in pixels) of a window `wide` by `high` pixels on a display of `density` pixels to
/// the dp, that keep the system's edge swipes off (T03-144): one along each side edge, as tall as the system allows and at the
/// bottom, where the thumbs are. None for a window with no size or a density that is no number.
pub fn edge_swipe_strips(density: f32, wide: i32, high: i32) -> Vec<(i32, i32, i32, i32)> {
    if wide <= 0 || high <= 0 || !density.is_finite() || density <= 0.0 {
        return Vec::new();
    }
    let tall = (EDGE_SWIPE_HEIGHT_DP * density).round() as i32;
    let strip = ((EDGE_SWIPE_WIDTH_DP * density).round() as i32).min(wide / 2);
    let top = (high - tall).max(0);
    vec![(0, top, strip, high), (wide - strip, top, wide, high)]
}

/// A short tick under the finger ([`SystemUi::haptic_tick`]); nothing on a PC.
pub fn haptic_tick() {
    if let Some(ui) = system_ui() {
        ui.haptic_tick();
    }
}

/// Whether the screen is kept from going dark ([`SystemUi::keep_screen_on`]); nothing on a PC, where
/// [`crate::awake`] does it.
pub fn keep_screen_on(on: bool) {
    if let Some(ui) = system_ui() {
        ui.keep_screen_on(on);
    }
}

/// While `on` (a level is played with the touch controls), the system's edge swipes stay off the lower part of the window's
/// side edges ([`SystemUi::keep_edge_swipes`]); nothing on a PC.
pub fn keep_edge_swipes(on: bool, width: u32, height: u32) {
    if let Some(ui) = system_ui() {
        ui.keep_edge_swipes(on, width, height);
    }
}

/// How often [`answer_input`] asks the platform.
const ANSWER_EVERY: Duration = Duration::from_millis(100);

thread_local! {
    static ANSWERED: Cell<Option<Instant>> = const { Cell::new(None) };
}
static DROPPED: AtomicBool = AtomicBool::new(false);
static DROPS: AtomicU32 = AtomicU32::new(0);

/// For work on the window thread that takes long and cannot be split over frames (T03-095): call it between its parts.
/// Android shows "isn't responding" when a touch or a key has waited five seconds; this answers those that wait, unseen.
/// Afterwards [`take_dropped_input`] tells whether any was lost. Cheap to call often, and nothing on a PC.
pub fn answer_input() {
    let Some(ui) = system_ui() else {
        return;
    };
    let now = Instant::now();
    if ANSWERED
        .get()
        .is_some_and(|at| now.duration_since(at) < ANSWER_EVERY)
    {
        return;
    }
    ANSWERED.set(Some(now));
    if ui.answer_input() > 0 {
        DROPPED.store(true, Ordering::Relaxed);
        DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// How often [`answer_input`] has thrown input away, for a reader of its own that keeps what is held (it wraps).
pub fn dropped_inputs() -> u32 {
    DROPS.load(Ordering::Relaxed)
}

/// Whether [`answer_input`] threw input away since the last call: a key or a finger that went down before may be up now.
pub fn take_dropped_input() -> bool {
    DROPPED.swap(false, Ordering::Relaxed)
}

/// The insets of a window of `width` by `height` pixels: the platform's, or `SS2_SAFE_INSETS`, or none.
pub fn current_insets(width: u32, height: u32) -> SafeInsets {
    let raw = match system_ui() {
        Some(ui) => ui.safe_insets(),
        None => std::env::var(SAFE_INSETS_ENV)
            .ok()
            .and_then(|text| SafeInsets::parse(&text))
            .unwrap_or(SafeInsets::ZERO),
    };
    raw.sanitized(width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insets(left: f32, top: f32, right: f32, bottom: f32) -> SafeInsets {
        SafeInsets {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn the_union_takes_the_larger_side_of_each_edge() {
        let bars = insets(0.0, 24.0, 0.0, 48.0);
        let notch = insets(90.0, 0.0, 30.0, 10.0);
        assert_eq!(bars.union(notch), insets(90.0, 24.0, 30.0, 48.0));
        assert!(SafeInsets::ZERO.union(SafeInsets::ZERO).is_zero());
    }

    #[test]
    fn a_wrong_answer_cannot_swallow_the_window() {
        let wild = insets(f32::NAN, -5.0, 5000.0, f32::INFINITY);
        let fixed = wild.sanitized(2400, 1080);
        assert_eq!(fixed.left, 0.0, "not a number");
        assert_eq!(fixed.top, 0.0, "negative");
        assert_eq!(fixed.right, 800.0, "at most a third of the width");
        assert_eq!(fixed.bottom, 0.0, "infinite");
        let sane = insets(100.0, 0.0, 60.0, 20.0);
        assert_eq!(
            sane.sanitized(2400, 1080),
            sane,
            "a real notch passes untouched"
        );
    }

    #[test]
    fn the_screens_rate_shows_every_frame_for_equally_long() {
        let phone = [60.000_004, 90.0, 120.000_01];
        assert_eq!(refresh_for(60, &phone), Some(60.000_004));
        assert_eq!(refresh_for(30, &phone), Some(60.000_004));
        assert_eq!(refresh_for(90, &phone), Some(90.0));
        assert_eq!(refresh_for(120, &phone), Some(120.000_01));
        assert_eq!(refresh_for(60, &[59.94, 143.9]), Some(59.94));
        assert_eq!(
            refresh_for(60, &[120.0]),
            Some(120.0),
            "two of its own each"
        );
        // Nothing fits: 144 is not on the screen, and 90 is one and a half times 60.
        assert_eq!(refresh_for(144, &phone), None);
        assert_eq!(refresh_for(60, &[90.0]), None);
        assert_eq!(
            refresh_for(0, &phone),
            None,
            "no limit, the system's choice"
        );
        assert_eq!(refresh_for(60, &[]), None);
    }

    #[test]
    fn the_edge_strips_are_the_lower_200_dp_of_both_side_edges() {
        // A 2400 by 1080 phone at 2.625 pixels to the dp (420 dpi): 200 dp are 525 pixels.
        let strips = edge_swipe_strips(2.625, 2400, 1080);
        assert_eq!(strips, vec![(0, 555, 126, 1080), (2274, 555, 2400, 1080)]);
        for (_, top, _, bottom) in &strips {
            assert!(
                (bottom - top) as f32 <= 200.0 * 2.625 + 1.0,
                "no more than the system allows"
            );
        }
        // A window shorter than 200 dp takes its whole edge; a narrow one never overlaps itself.
        assert_eq!(
            edge_swipe_strips(1.0, 100, 150),
            vec![(0, 0, 48, 150), (52, 0, 100, 150)]
        );
        // Nonsense takes nothing.
        for (density, wide, high) in [
            (0.0, 100, 100),
            (f32::NAN, 100, 100),
            (2.0, 0, 100),
            (2.0, 100, -1),
        ] {
            assert!(edge_swipe_strips(density, wide, high).is_empty());
        }
    }

    #[test]
    fn insets_are_read_from_four_numbers() {
        assert_eq!(
            SafeInsets::parse("90, 0,60.5,20"),
            Some(insets(90.0, 0.0, 60.5, 20.0))
        );
        assert_eq!(SafeInsets::parse("1,2,3"), None);
        assert_eq!(SafeInsets::parse("1,2,3,4,5"), None);
        assert_eq!(SafeInsets::parse("a,b,c,d"), None);
        assert_eq!(SafeInsets::parse(""), None);
    }

    #[test]
    fn a_pc_has_no_insets_unless_asked() {
        // No `SystemUi` is registered in the tests (`set_system_ui` is never called here).
        assert!(system_ui().is_none());
        if std::env::var(SAFE_INSETS_ENV).is_err() {
            assert!(current_insets(1920, 1080).is_zero());
        }
    }
}
