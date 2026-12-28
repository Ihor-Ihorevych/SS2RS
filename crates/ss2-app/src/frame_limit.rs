//! The options' "Maximum FPS" (T10-130): after each frame the app waits out what is left of the time one frame may take.
//!
//! The original's box lists no limit, 30, 60, 90, 120, 144 and 240 frames a second (`ss2_game::settings::MAX_FPS_WORDS`).
//! The wait is a sleep for most of the time and a short spin for the end of it, so that a 144 fps limit is not rounded up
//! to the operating system's timer step. A frame that ran over its time starts the next period from now (no catching up
//! with a burst of fast frames afterwards).

use std::time::{Duration, Instant};

use ss2_platform::system_ui::SystemUi;

/// The part of the wait that is spun, not slept: the sleep may end late by about this much.
const SPIN: Duration = Duration::from_micros(1500);

/// The most frames a second of a window without the focus (the original's `gfx_iMaxFPSInactive`).
const UNFOCUSED_FPS: u32 = 20;

/// The most frames a second of a minimised window that others wait for (a co-op host): nothing is drawn, so nothing paces the
/// frames (no picture is presented, and a picture is what the vertical sync waits for), and without a limit the loop would
/// spin a core. The host's own tick is 60 a second (`ss2_game::coop::TICK_HZ`) and a frame catches up with five of them.
const HIDDEN_HOST_FPS: u32 = 60;

/// The limit in force: `max_fps` of the options (`0`: none), held to [`UNFOCUSED_FPS`] while the window has no focus.
/// `keeps_rate` is a run others wait for or one that is measured (a co-op host, a dedicated server, `--smoke-frames`,
/// `SS2_FRAME_STATS=1`): the focus does not slow it, but a `hidden` (minimised) window, which has nothing to draw, is held
/// to [`HIDDEN_HOST_FPS`] even then, and to [`UNFOCUSED_FPS`] if the system says it still has the focus.
pub(crate) fn in_force(max_fps: u32, focused: bool, keeps_rate: bool, hidden: bool) -> u32 {
    let held_to = |limit: u32, to: u32| if limit == 0 { to } else { limit.min(to) };
    match max_fps {
        _ if hidden && keeps_rate => held_to(max_fps, HIDDEN_HOST_FPS),
        _ if hidden => held_to(max_fps, UNFOCUSED_FPS),
        _ if focused || keeps_rate => max_fps,
        limit => held_to(limit, UNFOCUSED_FPS),
    }
}

/// How often the screen's refresh rate is read again: the system changes it by itself (its battery saver, another app).
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// So many times the limit in frames within that time, and the screen does not hold the game. Well over what a second that
/// begins between two pictures, or one with the frames of a late one, can have more.
const TOO_FAST: f32 = 1.25;

/// The screen's part in the limit, where the system can be asked for one (a phone, T03-129): pictures come evenly only when
/// each is shown for as many of the screen's refreshes as the next. So the screen is asked for a rate that fits the limit, and
/// where it then shows no more than that by itself, its own sync is the limit: a wait beside it would drift against it and now
/// and then miss one. The frames are counted all the same (T03-137): where they come faster than the screen is said to be, its
/// sync holds nothing, and the game waits by itself, or a phone would draw as fast as it can and get hot.
#[derive(Default)]
pub(crate) struct ScreenRate {
    asked: Option<u32>,
    /// The rate, and when it was read.
    seen: Option<(Instant, Option<f32>)>,
    /// The frames since then.
    frames: u32,
    /// They came faster than the screen is said to be.
    holds_nothing: bool,
}

impl ScreenRate {
    /// Call once a frame: asks for a rate when `limit` (0: none) is another one than before. Whether the screen itself holds
    /// the game to `limit`, which takes its sync (`vsync`).
    pub(crate) fn holds(&mut self, limit: u32, vsync: bool, ui: Option<&dyn SystemUi>) -> bool {
        self.holds_at(Instant::now(), limit, vsync, ui)
    }

    fn holds_at(
        &mut self,
        now: Instant,
        limit: u32,
        vsync: bool,
        ui: Option<&dyn SystemUi>,
    ) -> bool {
        let Some(ui) = ui else {
            return false;
        };
        if self.asked != Some(limit) {
            *self = Self {
                asked: Some(limit),
                ..Self::default()
            };
            ui.prefer_frame_rate(limit);
        }
        self.frames += 1;
        if limit == 0 || !vsync {
            return false;
        }
        let fits =
            |rate: Option<f32>| rate.is_some_and(|rate| rate > 0.0 && rate < limit as f32 * 1.02);
        let since = |at: Instant| now.saturating_duration_since(at);
        let rate = match self.seen {
            Some((at, rate)) if since(at) < LOOK_EVERY => rate,
            before => {
                let rate = ui.refresh_rate();
                if let Some((at, before)) = before
                    && fits(before)
                    && fits(rate)
                    && self.frames as f32 > limit as f32 * TOO_FAST * since(at).as_secs_f32()
                    && !self.holds_nothing
                {
                    tracing::info!(
                        "the screen lets {} frames through where it says {rate:?} a second: the game waits by itself",
                        self.frames
                    );
                    self.holds_nothing = true;
                }
                self.frames = 0;
                self.seen = Some((now, rate));
                rate
            }
        };
        fits(rate) && !self.holds_nothing
    }
}

/// Sleeps until `due`, to the point.
fn wait_until(due: Instant) {
    let rest = due.saturating_duration_since(Instant::now());
    if rest > SPIN {
        std::thread::sleep(rest - SPIN);
    }
    while Instant::now() < due {
        std::hint::spin_loop();
    }
}

/// What is left of the wait for the screen where it was: enough that a frame that takes a little longer than the last still
/// gets its picture in time.
const MARGIN: Duration = Duration::from_millis(3);

/// The longest wait before a frame, whatever the screen.
const LONGEST: Duration = Duration::from_millis(25);

/// Waits for the screen before the player's input is read and not after it (T03-130). With the screen's sync on, a game that
/// is done early waits in the middle of its next frame until the screen gives back a picture to draw into; all that time what
/// the player did is already read, and gets old. So the frame begins later by as much as the last ones waited there. The game
/// still waits there a little in every frame, and so the screen still sets the pace.
#[derive(Default)]
pub(crate) struct ScreenWait {
    delay: Duration,
}

impl ScreenWait {
    /// How much later the next frame begins, when the last one waited `waited` for the screen: more by small steps, less at once.
    fn next(&mut self, waited: Duration) -> Duration {
        self.delay = if waited > MARGIN {
            (self.delay + (waited - MARGIN) / 8).min(LONGEST)
        } else if waited > MARGIN / 6 {
            self.delay.saturating_sub(MARGIN - waited)
        } else {
            // The frame was late, or nothing holds the game.
            self.delay.saturating_sub(MARGIN) / 2
        };
        self.delay
    }

    /// Call once at the end of a frame.
    pub(crate) fn wait(&mut self, waited: Duration) {
        let delay = self.next(waited);
        // Not worth a sleep.
        if delay > MARGIN / 6 {
            wait_until(Instant::now() + delay);
        }
    }
}

/// Paces the frames to the most the options allow.
#[derive(Default)]
pub(crate) struct FrameLimiter {
    /// When the last frame was due to end.
    last: Option<Instant>,
}

/// How long to wait when the last frame was due `since_due` ago, at `max_fps` (`0`: no limit): the rest of the period.
pub(crate) fn wait_for(since_due: Duration, max_fps: u32) -> Duration {
    if max_fps == 0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64(1.0 / f64::from(max_fps)).saturating_sub(since_due)
}

impl FrameLimiter {
    /// Call once at the end of a frame: waits until a frame at `max_fps` would have ended.
    pub(crate) fn wait(&mut self, max_fps: u32) {
        let now = Instant::now();
        let Some(last) = self.last.filter(|_| max_fps != 0) else {
            self.last = Some(now);
            return;
        };
        let due = now + wait_for(now.saturating_duration_since(last), max_fps);
        wait_until(due);
        // A frame that took longer than its period does not make the next one shorter.
        self.last = Some(due.max(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A phone whose screen has 60 and 120 and follows, or stays at 120.
    struct Phone {
        follows: bool,
        rate: Mutex<f32>,
        asked: Mutex<Vec<u32>>,
    }

    impl SystemUi for Phone {
        fn enter_immersive(&self) {}

        fn safe_insets(&self) -> ss2_platform::system_ui::SafeInsets {
            ss2_platform::system_ui::SafeInsets::ZERO
        }

        fn prefer_frame_rate(&self, limit: u32) {
            self.asked.lock().unwrap().push(limit);
            if self.follows {
                let rate = ss2_platform::system_ui::refresh_for(limit, &[60.000_004, 120.0]);
                *self.rate.lock().unwrap() = rate.unwrap_or(120.0);
            }
        }

        fn refresh_rate(&self) -> Option<f32> {
            Some(*self.rate.lock().unwrap())
        }
    }

    fn phone(follows: bool) -> Phone {
        Phone {
            follows,
            rate: Mutex::new(120.0),
            asked: Mutex::default(),
        }
    }

    #[test]
    fn a_phones_screen_is_asked_once_and_then_holds_the_game_itself() {
        let (ui, mut screen) = (phone(true), ScreenRate::default());
        assert!(screen.holds(60, true, Some(&ui)));
        assert!(screen.holds(60, true, Some(&ui)));
        assert_eq!(*ui.asked.lock().unwrap(), [60], "not in every frame");
        // 30 on a screen of 60 is the game's to hold.
        assert!(!screen.holds(30, true, Some(&ui)));
        assert!(!screen.holds(0, true, Some(&ui)), "no limit, none to hold");
        assert_eq!(*ui.asked.lock().unwrap(), [60, 30, 0]);
        assert_eq!(ui.refresh_rate(), Some(120.0), "the system's own again");
        assert!(screen.holds(120, true, Some(&ui)));
        assert!(!screen.holds(120, false, Some(&ui)), "without its sync");
    }

    /// T03-137: a driver that shows pictures as fast as they come leaves the limit to the game.
    #[test]
    fn a_screen_that_holds_nothing_does_not_cost_the_limit() {
        let start = Instant::now();
        // What `holds_at` said in the last second of three with `fps` frames each.
        let play = |screen: &mut ScreenRate, ui: &Phone, from: Instant, fps: u32| {
            let at = |i: u32| from + Duration::from_secs(1) * i / fps;
            let said: Vec<bool> = (0..3 * fps)
                .map(|i| screen.holds_at(at(i), 60, true, Some(ui)))
                .collect();
            assert!(
                said[2 * fps as usize..]
                    .iter()
                    .all(|s| *s == said[2 * fps as usize])
            );
            said[2 * fps as usize]
        };
        let (ui, mut screen) = (phone(true), ScreenRate::default());
        assert!(play(&mut screen, &ui, start, 60), "the screen's sync does");
        let later = |s: u64| start + Duration::from_secs(s);
        assert!(play(&mut screen, &ui, later(10), 40), "a slow game");
        assert!(!play(&mut screen, &ui, later(20), 300), "none at all");
        assert!(!play(&mut screen, &ui, later(30), 60), "and so it stays");
        // Another limit is asked for anew.
        assert!(screen.holds_at(later(40), 120, true, Some(&ui)));
    }

    /// A game on a screen that shows a picture every `period` ms and has three of them: one shown, one that waits, one to draw
    /// into. A frame needs `before` ms until it asks for its picture, `after` ms then, and `chip` ms on the graphics chip. The
    /// mean age of the player's input when it is seen, and how many times the screen had nothing new to show.
    fn play(
        period: f64,
        early: bool,
        frames: usize,
        work: impl Fn(usize) -> (f64, f64, f64),
    ) -> (f64, usize) {
        let mut screen = ScreenWait::default();
        let (mut shown, mut now, mut drawn) = (vec![0.0, period], 0.0f64, 0.0f64);
        let (mut age, mut missed) = (0.0, 0);
        for i in 0..frames {
            let (before, after, chip) = work(i);
            let input = now;
            // The picture of three frames ago is free once the one after it is on the screen.
            let asked = now + before;
            let given = asked.max(shown[shown.len() - 2]);
            now = given + after;
            drawn = drawn.max(now) + chip;
            let last = shown[shown.len() - 1];
            let at = ((drawn / period).ceil() * period).max(last + period);
            // The first second is for finding the pace.
            if i >= frames / 4 {
                missed += usize::from(at > last + 1.5 * period);
                age += at - input;
            }
            shown.push(at);
            if early {
                let waited = Duration::from_secs_f64((given - asked) / 1e3);
                now += screen.next(waited).as_secs_f64() * 1e3;
            }
        }
        (age / (frames - frames / 4) as f64, missed)
    }

    #[test]
    fn the_players_input_is_newer_and_no_picture_is_late_for_it() {
        // Frames of 5 to 9 ms, in no order.
        let work = |i: usize| {
            (
                2.0 + (i * 7 % 5) as f64 * 0.5,
                3.0 + (i * 11 % 5) as f64 * 0.5,
                0.0,
            )
        };
        let (old, old_missed) = play(16.667, false, 2000, work);
        let (new, new_missed) = play(16.667, true, 2000, work);
        assert_eq!((old_missed, new_missed), (0, 0));
        assert!(new < old - 5.0, "{new:.1} ms old against {old:.1}");
    }

    #[test]
    fn a_game_that_is_only_just_fast_enough_or_too_slow_is_not_made_slower() {
        for whole in [14.0, 16.0, 20.0, 30.0] {
            let work = |i: usize| (whole / 2.0 + (i % 3) as f64 * 0.4, whole / 2.0, 0.0);
            let (_, old) = play(16.667, false, 2000, work);
            let (_, new) = play(16.667, true, 2000, work);
            assert!(new <= old + 1, "{whole} ms: {new} missed against {old}");
        }
    }

    #[test]
    fn a_chip_that_is_too_slow_keeps_its_frames_and_shows_newer_input() {
        let work = |i: usize| (3.0, 2.0, 14.0 + (i * 7 % 9) as f64);
        for period in [16.667, 8.333] {
            let (old, old_missed) = play(period, false, 4000, work);
            let (new, new_missed) = play(period, true, 4000, work);
            assert!(new < old - 5.0, "{new:.1} ms old against {old:.1}");
            assert!(
                new_missed <= old_missed + 3,
                "{new_missed} against {old_missed}"
            );
        }
    }

    #[test]
    fn a_long_frame_now_and_then_is_no_worse_than_before() {
        // 6 ms, and every hundredth 25: the picture that waits in line covers a part of it.
        let work = |i: usize| (if i % 100 == 99 { 22.0 } else { 3.0 }, 3.0, 0.0);
        let (_, old) = play(16.667, false, 4000, work);
        let (_, new) = play(16.667, true, 4000, work);
        assert_eq!((old, new), (0, 0));
    }

    #[test]
    fn a_game_that_nothing_holds_begins_its_frames_at_once() {
        let mut screen = ScreenWait::default();
        for _ in 0..300 {
            screen.next(Duration::from_millis(9));
        }
        assert!(screen.delay > Duration::from_millis(9));
        assert!(screen.delay <= LONGEST);
        // The sync goes off, or a heavy fight begins.
        for _ in 0..5 {
            screen.next(Duration::ZERO);
        }
        assert_eq!(screen.delay, Duration::ZERO);
    }

    #[test]
    fn a_screen_that_stays_faster_or_a_pc_leaves_the_limit_to_the_game() {
        assert!(!ScreenRate::default().holds(60, true, Some(&phone(false))));
        assert!(!ScreenRate::default().holds(60, true, None));
    }

    #[test]
    fn a_window_without_the_focus_is_held_to_20_frames_a_second() {
        assert_eq!(in_force(0, false, false, false), 20);
        assert_eq!(in_force(144, false, false, false), 20);
        assert_eq!(in_force(15, false, false, false), 15, "a lower limit stays");
        assert_eq!(in_force(0, true, false, false), 0);
        assert_eq!(in_force(144, true, false, false), 144);
        // A host, a server, a smoke or a measuring run.
        assert_eq!(in_force(0, false, true, false), 0);
        assert_eq!(in_force(60, false, true, false), 60);
    }

    /// T03-101: a minimised window draws nothing and nothing waits for a picture, so a co-op host with no limit chosen (the
    /// default) ran its loop flat out behind the task bar.
    #[test]
    fn a_minimised_window_never_spins_even_when_it_hosts_a_game() {
        // The host, whatever the options say, and a window the system still calls focused.
        assert_eq!(in_force(0, false, true, true), 60);
        assert_eq!(in_force(144, true, true, true), 60);
        assert_eq!(in_force(30, false, true, true), 30, "a lower limit stays");
        assert_eq!(in_force(0, true, false, true), 20);
        assert_eq!(in_force(0, false, false, true), 20);
    }

    #[test]
    fn no_limit_never_waits() {
        assert_eq!(wait_for(Duration::ZERO, 0), Duration::ZERO);
    }

    #[test]
    fn a_frame_waits_out_the_rest_of_its_period() {
        // 60 frames a second: 16.667 ms.
        let wait = wait_for(Duration::from_millis(10), 60);
        assert!(
            (wait.as_secs_f64() - (1.0 / 60.0 - 0.010)).abs() < 1e-6,
            "{wait:?}"
        );
        assert_eq!(wait_for(Duration::from_millis(40), 60), Duration::ZERO);
        let fast = wait_for(Duration::ZERO, 240);
        assert!((fast.as_secs_f64() - 1.0 / 240.0).abs() < 1e-9);
    }

    #[test]
    fn the_limiter_holds_a_busy_loop_to_the_rate() {
        let mut limiter = FrameLimiter::default();
        limiter.wait(100);
        let started = Instant::now();
        for _ in 0..5 {
            limiter.wait(100);
        }
        // Five frames at 100 a second take at least 50 ms (and a loaded machine may take longer).
        assert!(
            started.elapsed() >= Duration::from_millis(48),
            "{:?}",
            started.elapsed()
        );
        // Without a limit it does not wait.
        let started = Instant::now();
        for _ in 0..5 {
            limiter.wait(0);
        }
        assert!(started.elapsed() < Duration::from_millis(40));
    }
}
