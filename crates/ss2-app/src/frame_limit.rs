//! The options' "Maximum FPS" (T10-130): after each frame the app waits out what is left of the time one frame may take.
//!
//! The original's box lists no limit, 30, 60, 90, 120, 144 and 240 frames a second (`ss2_game::settings::MAX_FPS_WORDS`).
//! The wait is a sleep for most of the time and a short spin for the end of it, so that a 144 fps limit is not rounded up
//! to the operating system's timer step. A frame that ran over its time starts the next period from now (no catching up
//! with a burst of fast frames afterwards).

use std::time::{Duration, Instant};

/// The part of the wait that is spun, not slept: the sleep may end late by about this much.
const SPIN: Duration = Duration::from_micros(1500);

/// The most frames a second of a window without the focus (the original's `gfx_iMaxFPSInactive`).
const UNFOCUSED_FPS: u32 = 20;

/// The limit in force: `max_fps` of the options (`0`: none), held to [`UNFOCUSED_FPS`] while the window has no focus.
/// `keeps_rate` is a run others wait for or one that is measured (a co-op host, a dedicated server, `--smoke-frames`,
/// `SS2_FRAME_STATS=1`): the focus does not slow it.
pub(crate) fn in_force(max_fps: u32, focused: bool, keeps_rate: bool) -> u32 {
    match max_fps {
        _ if focused || keeps_rate => max_fps,
        0 => UNFOCUSED_FPS,
        limit => limit.min(UNFOCUSED_FPS),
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

    #[test]
    fn a_window_without_the_focus_is_held_to_20_frames_a_second() {
        assert_eq!(in_force(0, false, false), 20);
        assert_eq!(in_force(144, false, false), 20);
        assert_eq!(in_force(15, false, false), 15, "a lower limit stays");
        assert_eq!(in_force(0, true, false), 0);
        assert_eq!(in_force(144, true, false), 144);
        // A host, a server, a smoke or a measuring run.
        assert_eq!(in_force(0, false, true), 0);
        assert_eq!(in_force(60, false, true), 60);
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
