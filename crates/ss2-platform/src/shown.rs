//! Whether anybody sees the window, on a desktop that tells it by silence alone (T03-118).
//!
//! On Wayland a program hears after each picture that it was shown and the next one may come. A window that is minimised,
//! on another workspace or behind another one hears nothing: there is no other news of it. With vertical sync on the
//! graphics driver waits for that word inside its own call, for as long as the window is hidden, and the game with all it
//! does stood still in it: a co-op host who looked something up froze the game of everybody. So the picture is drawn, kept
//! back, and handed over when the word for the one before it has come ([`crate::window::PlatformApp::show_picture`]), which
//! is when the driver would have gone on; and without the word the frames go on with nothing drawn.

use std::time::{Duration, Instant};

/// Without the word for this long the frames go on without a picture.
const BLIND_AFTER: Duration = Duration::from_millis(100);
/// Without the word for this long the window counts as hidden. (Shorter gaps are a slow graphics card.)
const HIDDEN_AFTER: Duration = Duration::from_secs(1);
/// A window that was hidden a moment ago is so again after [`BLIND_AFTER`]: some desktops let a hidden window draw once a
/// second.
const LATELY: Duration = Duration::from_secs(3);
/// The time from one frame without a picture to the next.
const STEP: Duration = Duration::from_micros(16_667);
/// How long the loop sleeps while it waits for the word; the pads are read in between.
const NAP: Duration = Duration::from_millis(4);

/// What to do while the word has not come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Idle {
    /// Sleep for so long, or until something happens.
    Wait(Duration),
    /// A frame is due; its picture cannot be shown.
    Frame,
    /// The same, and from now on the window is hidden.
    Hide,
}

/// Follows the words of the desktop.
#[derive(Debug, Default)]
pub(crate) struct Shown {
    asked: Option<Instant>,
    hidden: bool,
    seen_again: Option<Instant>,
}

impl Shown {
    /// Whether the next picture was asked for and has not come yet.
    pub(crate) fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// The word has come: the next picture may be shown. Returns whether the window was hidden until now.
    pub(crate) fn word(&mut self, now: Instant) -> bool {
        self.asked = None;
        if self.hidden {
            self.seen_again = Some(now);
        }
        std::mem::take(&mut self.hidden)
    }

    /// The desktop says itself that nobody sees the window.
    pub(crate) fn hide(&mut self) {
        self.hidden = true;
    }

    /// Nothing else is to be done at `now`; the last frame began at `last_frame`.
    pub(crate) fn idle(&mut self, now: Instant, last_frame: Instant) -> Idle {
        let asked = *self.asked.get_or_insert(now);
        let waited = now.saturating_duration_since(asked);
        if waited < BLIND_AFTER && !self.hidden {
            return Idle::Wait(NAP);
        }
        let lately = self
            .seen_again
            .is_some_and(|at| asked.saturating_duration_since(at) < LATELY);
        if !self.hidden && (lately || waited >= HIDDEN_AFTER) {
            self.hidden = true;
            return Idle::Hide;
        }
        let since = now.saturating_duration_since(last_frame);
        if since >= STEP {
            Idle::Frame
        } else {
            Idle::Wait(NAP.min(STEP - since))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Runs a second of `shown` in steps of a millisecond with a word every `every` ms (0: none): frames without a picture,
    /// and how often it went into hiding.
    fn run(shown: &mut Shown, from: Instant, ms: u32, every: u32) -> (u32, u32, Instant) {
        let (mut blind, mut hid) = (0, 0);
        let mut last_frame = from;
        for i in 1..=ms {
            let now = from + MS * i;
            if every != 0 && i % every == 0 {
                shown.word(now);
                last_frame = now;
            }
            match shown.idle(now, last_frame) {
                Idle::Wait(nap) => assert!(nap > Duration::ZERO && nap <= NAP),
                Idle::Frame => (blind, last_frame) = (blind + 1, now),
                Idle::Hide => (blind, hid, last_frame) = (blind + 1, hid + 1, now),
            }
        }
        (blind, hid, from + MS * ms)
    }

    #[test]
    fn a_window_that_is_seen_draws_with_the_screen() {
        let mut shown = Shown::default();
        // 60 and 11 pictures a second: a slow card is no reason to run ahead of it.
        let (blind, hid, now) = run(&mut shown, Instant::now(), 2000, 16);
        assert_eq!((blind, hid), (0, 0));
        assert_eq!(run(&mut shown, now, 2000, 90).0, 0);
    }

    /// T03-118: a co-op host on another workspace stood still for as long as he stayed there, and everybody with him.
    #[test]
    fn a_hidden_window_goes_on_and_is_told_hidden_once() {
        let mut shown = Shown::default();
        let (_, _, now) = run(&mut shown, Instant::now(), 500, 16);
        let (blind, hid, now) = run(&mut shown, now, 10_000, 0);
        assert!((550..=600).contains(&blind), "{blind} frames in 9.9 s");
        assert_eq!(hid, 1);
        assert!(shown.is_hidden());
        assert!(shown.word(now), "seen again");
        assert!(!shown.word(now), "told once");
        assert_eq!(run(&mut shown, now, 1000, 16).0, 0);
    }

    /// Hitches of a graphics card with much to do are not a hidden window.
    #[test]
    fn a_long_hitch_hides_nothing() {
        let mut shown = Shown::default();
        let (blind, hid, _) = run(&mut shown, Instant::now(), 3000, 700);
        assert!(blind > 0);
        assert_eq!(hid, 0);
    }

    /// A desktop that lets a hidden window draw once a second must not cost it half of its frames.
    #[test]
    fn one_picture_a_second_does_not_slow_the_game() {
        let mut shown = Shown::default();
        let (_, _, now) = run(&mut shown, Instant::now(), 2000, 0);
        let (blind, _, _) = run(&mut shown, now, 10_000, 1000);
        assert!(blind >= 510, "{blind} frames in 10 s");
    }
}
