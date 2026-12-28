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

/// The screen's part in the limit, where the system can be asked for one (a phone, T03-129): pictures come evenly only when
/// each is shown for as many of the screen's refreshes as the next. So the screen is asked for a rate that fits the limit, and
/// where it then shows no more than that by itself, its own sync is the limit: a wait beside it would drift against it and now
/// and then miss one.
#[derive(Default)]
pub(crate) struct ScreenRate {
    asked: Option<u32>,
    /// The rate, and when it was read.
    seen: Option<(Instant, Option<f32>)>,
}

impl ScreenRate {
    /// Call once a frame: asks for a rate when `limit` (0: none) is another one than before. Whether the screen itself holds
    /// the game to `limit`, which takes its sync (`vsync`).
    pub(crate) fn holds(&mut self, limit: u32, vsync: bool, ui: Option<&dyn SystemUi>) -> bool {
        let Some(ui) = ui else {
            return false;
        };
        if self.asked != Some(limit) {
            self.asked = Some(limit);
            self.seen = None;
            ui.prefer_frame_rate(limit);
        }
        if limit == 0 || !vsync {
            return false;
        }
        let rate = match self.seen {
            Some((at, rate)) if at.elapsed() < LOOK_EVERY => rate,
            _ => {
                let rate = ui.refresh_rate();
                self.seen = Some((Instant::now(), rate));
                rate
            }
        };
        rate.is_some_and(|rate| rate > 0.0 && rate < limit as f32 * 1.02)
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
        if due > now {
            let rest = due - now;
            if rest > SPIN {
                std::thread::sleep(rest - SPIN);
            }
            while Instant::now() < due {
                std::hint::spin_loop();
            }
        }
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
