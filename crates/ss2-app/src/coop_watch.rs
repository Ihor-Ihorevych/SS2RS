//! Watching a recorded co-op game (T08-025e): the jump key plays it faster, and a screen over the game stops it.
//!
//! Faster is more steps of the whole game in one frame, not longer ones, so that a recording does the same at any speed. The time
//! of a recording is its own: what is played of it, and not what the watcher's clock says.

use std::time::{Duration, Instant};

use ss2_game::coop::TICK_HZ;

use crate::coop_tape::Player;

/// How many times as fast each press of the key plays; then as it was again.
const SPEEDS: [u8; 4] = [1, 2, 4, 8];
/// How long the steps of one frame may take together: a slower machine plays a recording less fast, but still draws it.
const FRAME_BUDGET: Duration = Duration::from_millis(25);
/// How long the line that names the keys stays, in seconds of the recording.
const KEYS_SHOWN: u32 = 8;

/// How a recording is watched.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    speed: usize,
    held: bool,
}

impl Watch {
    /// The jump key, as it is this step: a new press goes to the next speed.
    pub(crate) fn key(&mut self, held: bool) {
        if held && !self.held {
            self.speed = (self.speed + 1) % SPEEDS.len();
        }
        self.held = held;
    }

    /// How many times as fast it plays.
    pub(crate) fn speed(&self) -> u8 {
        SPEEDS[self.speed]
    }

    /// Whether a frame that ran `steps` steps since `began` runs another one.
    pub(crate) fn goes_on(&self, steps: u8, began: Instant) -> bool {
        steps < self.speed() && began.elapsed() < FRAME_BUDGET
    }

    /// What the screen says of `tape`: where it is while it plays faster, and at its start also the keys.
    pub(crate) fn line(&self, tape: &Player) -> Option<String> {
        let (at, whole) = tape.seconds();
        let first = at < KEYS_SHOWN;
        let (at, whole) = (time_text(at), time_text(whole));
        match self.speed() {
            1 if first => Some(format!(
                "Recording: {at} of {whole}\nJump: play faster. Menu: pause"
            )),
            1 => None,
            n => Some(format!("Recording, {n} times as fast: {at} of {whole}")),
        }
    }
}

/// `ticks` of a recording in whole seconds.
pub(crate) fn seconds(ticks: usize) -> u32 {
    u32::try_from(ticks / TICK_HZ as usize).unwrap_or(u32::MAX)
}

/// `7:05`, or `1:07:05` from an hour on.
fn time_text(seconds: u32) -> String {
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}")
    }
}

/// Where the line stands, as a part of the height: under a boss's bar, over the prompt to come back.
const LINE_AT: f32 = 0.25;

/// Draws [`Watch::line`], said in the player's language already: small, on a strip.
pub(crate) fn draw(list: &mut ss2_ui::DrawList, text: &str) {
    use ss2_ui::{CANVAS_H, CANVAS_W, Color, Quad, Rect, TextAlign, TextRun, Vec2};
    const SIZE: f32 = 30.0;
    const STEP: f32 = 38.0;
    let width = |line| crate::text_fit::width(line, SIZE);
    let wide = text.lines().map(width).fold(0.0, f32::max) + 40.0;
    let y = CANVAS_H * LINE_AT;
    list.quads.push(Quad {
        rect: Rect {
            x: (CANVAS_W - wide) / 2.0,
            y: y - 8.0,
            w: wide,
            h: STEP * text.lines().count() as f32 + 12.0,
        },
        color: Color([0.0, 0.0, 0.0, 0.55]),
    });
    for (i, line) in text.lines().enumerate() {
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: y + STEP * i as f32,
            },
            text: line.to_owned().into(),
            size: SIZE,
            color: Color([1.0, 0.95, 0.6, 1.0]),
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_press_plays_faster_and_the_last_as_it_was() {
        let mut w = Watch::default();
        let mut speeds = vec![w.speed()];
        for _ in 0..4 {
            w.key(true);
            w.key(true);
            w.key(false);
            speeds.push(w.speed());
        }
        assert_eq!(speeds, [1, 2, 4, 8, 1]);
    }

    #[test]
    fn a_frame_runs_as_many_steps_as_the_speed_and_no_longer_than_it_may() {
        let mut w = Watch::default();
        let now = Instant::now();
        assert!(!w.goes_on(1, now));
        w.key(true);
        assert!(w.goes_on(1, now) && !w.goes_on(2, now));
        if let Some(long_ago) = now.checked_sub(Duration::from_secs(1)) {
            assert!(!w.goes_on(1, long_ago));
        }
    }

    #[test]
    fn times_read_well() {
        assert_eq!(time_text(5), "0:05");
        assert_eq!(time_text(425), "7:05");
        assert_eq!(time_text(4_025), "1:07:05");
    }
}
