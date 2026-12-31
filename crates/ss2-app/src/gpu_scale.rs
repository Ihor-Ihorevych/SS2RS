//! What the render scale is chosen by (T04-151).
//!
//! [`DynamicResolution`](ss2_render_api::quality::DynamicResolution) is fed one number per frame. The wall-clock time of the
//! frame is a poor one: with the display's vertical sync on, a frame takes a whole number of refreshes however little the
//! GPU did, so a GPU with room to spare never shows it (the average cannot fall under the 60 Hz frame, and the scale
//! stays down for good), and a GPU that is a little too slow shows a frame twice as long. The time the GPU spent on the
//! frame (timestamp queries, `Renderer::gpu_frame_ms` from the first command to the last, and `Renderer::gpu_pass_times`)
//! is what the scale changes, so that is what it is fed whenever the device gives it; else the wall-clock time as before.
//! Not alone, because the GPU's frame is not the whole frame (see [`WINDOW_MS`]), and a wall-clock time well over the
//! frame says what the timestamps do not.

use ss2_render_api::frame_timing::PassTiming;
use ss2_render_api::quality::DynamicResolutionConfig;

/// What a frame takes beyond the GPU's own time for it, in milliseconds: the present, the window system's own drawing, what
/// the processor does between two frames. T04-151 measured an Intel UHD 770 in a 1920x1080 window: a frame took 5.0 to 6.7 ms
/// more than the sum of its passes, at render scales from 0.5 to 0.75, and the controller took 4.5 of it. T04-159 timed the
/// GPU's frame from its first command to its last (outline shadows, the copies and gaps between the passes included): it is
/// 0.1 to 0.3 ms more than the passes in a level's start and up to 0.9 ms with 24 enemies' shadows, and the frames follow
/// each other at the GPU's own time (a frame every 24.16 ms for 24.13 ms of GPU) when nothing waits for a window. So that
/// part is the GPU's and is measured now; what is left, 4.3, is the window's and the processor's, which only a window shows
/// (no window can be opened to look at it here). It does not shrink with the render scale, which is why the GPU's time alone
/// would let the picture stay too big.
pub(crate) const WINDOW_MS: f32 = 4.3;

/// The controller's own values: the default's (60 frames a second, steps of 0.05, eight frames to a decision), but back up
/// when the frame is under 85 % of its target instead of 80 %. A step up costs a share of the world's time that is at most
/// about a tenth of the whole frame (the smoothing and the upscale do not grow with it), so a frame at 85 % of the target
/// stays under the target after it and the scale does not swing between two steps.
pub(crate) fn config() -> DynamicResolutionConfig {
    DynamicResolutionConfig {
        up_threshold: 0.85,
        ..DynamicResolutionConfig::default()
    }
}

/// A wall-clock frame this many times the controller's target is not the display's refresh (two refreshes of a 60 Hz
/// display are 2.0), so it says what the passes do not: the GPU was late, and what it was late by is the input.
const SLOW_WALL: f32 = 1.15;

/// A wall-clock frame of so many milliseconds is no slow picture: the window was dragged by its title bar, or the PC slept (T04-185).
const STOOD_STILL: f32 = 1000.0;

/// The share of the target the GPU must have been busy for before a slow wall-clock frame is laid at its door (T04-152).
/// Under it the processor is what was slow (a horde on a weak laptop), and a smaller picture would only be a blurrier one.
/// Low on purpose: the window and the processor leave out up to 6.7 ms on the chip measured (a slow frame of its GPU never showed under a
/// whole target), and another chip may leave out more.
const BUSY_GPU: f32 = 0.6;

/// The number to give the controller for one frame, in milliseconds, or `None` when this frame says nothing about the
/// scale (the GPU's times are available but nothing of the world was drawn). `target_ms` is the controller's.
///
/// * `gpu`: `None` when the device cannot time its passes; else what it has: the pass times of a recent frame, or `None`
///   inside while the first has not come back.
/// * `frame_ms`: the GPU's time for that frame from its first command to its last, when the device gives it: it counts
///   what the passes do not (the outline shadows, the gaps between passes) and is never taken for less than them.
/// * `wall_ms`: the frame's wall-clock time.
/// * `world_drawn`: whether the frame the times are of drew the world (the menus cost next to nothing, and the scale
///   found in a level must still be there when the next one starts).
pub(crate) fn controller_input(
    gpu: Option<Option<&[PassTiming]>>,
    frame_ms: Option<f64>,
    wall_ms: f32,
    world_drawn: bool,
    target_ms: f32,
) -> Option<f32> {
    let Some(times) = gpu else {
        return Some(wall_ms);
    };
    // Nothing has come back yet (a level's first pictures, which a hitch of the driver may stretch), or nothing of the world was drawn.
    let passes = times.filter(|p| !p.is_empty())?;
    if !world_drawn {
        return None;
    }
    // One pass without a trusted time makes the sum meaningless: the wall-clock time stands in for this frame.
    let mut sum = 0.0f64;
    for pass in passes {
        match pass.ms {
            Some(ms) if ms.is_finite() && ms >= 0.0 => sum += ms,
            _ => return Some(wall_ms),
        }
    }
    let gpu_ms = frame_ms
        .filter(|f| f.is_finite() && *f >= sum)
        .unwrap_or(sum);
    let timed = gpu_ms as f32 + WINDOW_MS;
    // A frame the display's refresh does not explain, with a GPU that was busy: the wall-clock time, but not more than two
    // frames of it (a hitch of the processor is not the render scale's to cure).
    if wall_ms > target_ms * SLOW_WALL && timed >= target_ms * BUSY_GPU {
        return Some(timed.max(wall_ms.min(2.0 * target_ms)));
    }
    Some(timed)
}

/// How many frames in a row must be on time before a device that cannot time its passes tries a larger picture: ten seconds.
const PATIENCE: u32 = 600;

/// The longest it waits for the next try, after tries that were too much for it: about five minutes.
const MOST_PATIENCE: u32 = 32 * PATIENCE;

/// How long after a try a late frame is the try's fault, in frames.
const TRIAL: u32 = 120;

/// What the controller is fed, with what has to be remembered between the frames (T03-129).
pub(crate) struct ScaleInput {
    /// The frame limit in force for the last frame (0: none).
    pub(crate) limit: u32,
    /// Frames on time in a row, on a device that cannot time its passes.
    on_time: u32,
    patience: u32,
    /// Frames since the last try began.
    since_try: u32,
}

impl Default for ScaleInput {
    fn default() -> Self {
        Self {
            limit: 0,
            on_time: 0,
            patience: PATIENCE,
            since_try: u32::MAX,
        }
    }
}

impl ScaleInput {
    /// [`controller_input`] for the frame that has just ended, in the controller's terms: a player who limits the game to
    /// fewer frames than the controller aims at has that much longer for each, and the wait for it is not the GPU's time.
    pub(crate) fn next(
        &mut self,
        gpu: Option<Option<&[PassTiming]>>,
        frame_ms: Option<f64>,
        wall_ms: f32,
        world_drawn: bool,
    ) -> Option<f32> {
        if wall_ms >= STOOD_STILL {
            return None;
        }
        let target = config().target_ms;
        let goal = if self.limit == 0 {
            target
        } else {
            target.max(1000.0 / self.limit as f32)
        };
        let ms = if gpu.is_some() {
            controller_input(gpu, frame_ms, wall_ms, world_drawn, goal)
        } else if world_drawn {
            Some(self.untimed(wall_ms, goal))
        } else {
            None
        };
        ms.map(|ms| ms * target / goal)
    }

    /// Only the wall clock is known. A frame that lasts as long as it should was held there by the display or the limit, and
    /// does not say whether there is room for more: it changes nothing. Now and then a larger picture is tried, less often
    /// each time that was too much; else one slow moment would leave the picture small for good.
    fn untimed(&mut self, wall_ms: f32, goal: f32) -> f32 {
        let config = config();
        self.since_try = self.since_try.saturating_add(1);
        if wall_ms > goal * SLOW_WALL {
            if self.since_try <= TRIAL {
                self.patience = (self.patience * 2).min(MOST_PATIENCE);
                self.since_try = u32::MAX;
            }
            self.on_time = 0;
            return wall_ms;
        }
        if wall_ms < goal * config.up_threshold {
            return wall_ms;
        }
        self.on_time += 1;
        // As many frames as the controller needs for one step, whichever of its windows the first falls in.
        let step = (config.up_after + 1) * config.window as u32;
        if self.on_time <= self.patience {
            return goal * (config.up_threshold + config.down_threshold) / 2.0;
        }
        if self.on_time == self.patience + 1 {
            self.since_try = 0;
        }
        if self.on_time >= self.patience + step {
            self.on_time = 0;
        }
        goal * config.up_threshold / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::quality::DynamicResolution;

    /// The scale after `frames` frames that each take what `wall` says of the scale they are drawn at.
    fn run(
        input: &mut ScaleInput,
        control: &mut DynamicResolution,
        frames: u32,
        gpu: Option<f64>,
        wall: impl Fn(u32, f32) -> f32,
    ) -> f32 {
        let times = gpu.map(|ms| [pass("world", Some(ms))]);
        for i in 0..frames {
            let took = wall(i, control.scale());
            let gpu = times.as_ref().map(|t| Some(t.as_slice()));
            if let Some(ms) = input.next(gpu, None, took, true) {
                control.frame(ms);
            }
        }
        control.scale()
    }

    fn control() -> DynamicResolution {
        DynamicResolution::new(config(), 0.75).unwrap()
    }

    /// T03-129: a phone held to 60 frames a second, whose chip has no clock: every frame is about 16.7 ms long.
    #[test]
    fn frames_on_time_do_not_make_the_picture_small() {
        let (mut input, mut control) = (ScaleInput::default(), control());
        input.limit = 60;
        let jitter = |i: u32, _: f32| if i.is_multiple_of(2) { 17.4 } else { 16.1 };
        assert_eq!(run(&mut input, &mut control, 3000, None, jitter), 0.75);
        // A slow moment makes it smaller, and it comes back.
        let small = run(&mut input, &mut control, 40, None, |_, _| 33.3);
        assert!(small < 0.6, "{small}");
        assert_eq!(run(&mut input, &mut control, 6000, None, jitter), 0.75);
        // T04-185: a window held by its title bar for five seconds is none.
        assert_eq!(run(&mut input, &mut control, 1, None, |_, _| 5000.0), 0.75);
        assert_eq!(run(&mut input, &mut control, 40, None, jitter), 0.75);
    }

    #[test]
    fn a_picture_that_is_too_much_is_tried_less_and_less_often() {
        let (mut input, mut control) = (ScaleInput::default(), control());
        input.limit = 60;
        // The chip manages 0.6 and no more.
        let wall = |_: u32, scale: f32| if scale > 0.61 { 33.3 } else { 16.7 };
        run(&mut input, &mut control, 1000, None, wall);
        let mut late = 0;
        for _ in 0..36_000 {
            let took = wall(0, control.scale());
            late += u32::from(took > 20.0);
            if let Some(ms) = input.next(None, None, took, true) {
                control.frame(ms);
            }
        }
        assert!(control.scale() < 0.66, "{}", control.scale());
        assert!(late < 100, "{late} late frames in ten minutes");
    }

    /// The wait for a limit of 30 is not the chip's time, and the picture may use the longer frame.
    #[test]
    fn a_limit_under_60_leaves_the_picture_as_large_as_it_allows() {
        for (gpu, limit, expected) in [
            (12.0, 30, 0.75),
            (24.0, 30, 0.75),
            (12.0, 60, 0.75),
            (24.0, 60, 0.5),
        ] {
            let (mut input, mut control) = (ScaleInput::default(), control());
            input.limit = limit;
            let period = 1000.0 / limit as f32;
            let wall = |_: u32, _: f32| period.max(gpu as f32 + WINDOW_MS);
            let got = run(&mut input, &mut control, 2000, Some(gpu), wall);
            assert_eq!(got, expected, "a GPU of {gpu} ms and a limit of {limit}");
        }
        // The same without the chip's clock.
        let (mut input, mut control) = (ScaleInput::default(), control());
        input.limit = 30;
        assert_eq!(run(&mut input, &mut control, 2000, None, |_, _| 33.4), 0.75);
    }

    const TARGET: f32 = 1000.0 / 60.0;

    fn pass(name: &str, ms: Option<f64>) -> PassTiming {
        PassTiming {
            name: name.to_owned(),
            ms,
        }
    }

    fn input(times: &[PassTiming], wall: f32, drawn: bool) -> Option<f32> {
        controller_input(Some(Some(times)), None, wall, drawn, TARGET)
    }

    #[test]
    fn the_passes_of_a_frame_are_added_up_with_what_they_leave_out() {
        let times = [pass("world", Some(12.0)), pass("fxaa", Some(1.5))];
        let got = input(&times, 16.7, true).unwrap();
        assert!((got - (13.5 + WINDOW_MS)).abs() < 1e-4, "{got}");
    }

    /// T04-159: the GPU's own time for the frame (outline shadows, gaps) is what counts when it is more than the passes; a
    /// time that is less than the passes (the ticks of two passes are not those of one frame) or not a number is not trusted.
    #[test]
    fn the_gpus_frame_counts_when_it_is_more_than_its_passes() {
        let times = [pass("world", Some(12.0)), pass("fxaa", Some(1.5))];
        let framed =
            |frame| controller_input(Some(Some(&times)), frame, 16.7, true, TARGET).unwrap();
        assert!((framed(Some(14.4)) - (14.4 + WINDOW_MS)).abs() < 1e-4);
        assert!((framed(Some(13.0)) - (13.5 + WINDOW_MS)).abs() < 1e-4);
        assert!((framed(Some(f64::NAN)) - (13.5 + WINDOW_MS)).abs() < 1e-4);
        assert!((framed(None) - (13.5 + WINDOW_MS)).abs() < 1e-4);
    }

    #[test]
    fn a_wall_clock_frame_the_refresh_does_not_explain_counts_but_a_hitch_is_capped() {
        let times = [pass("world", Some(6.0))];
        let timed = 6.0 + WINDOW_MS;
        // A 60 Hz display: a frame of one refresh (and its jitter) says nothing more than the passes.
        assert_eq!(input(&times, 16.7, true), Some(timed));
        assert_eq!(input(&times, 18.5, true), Some(timed));
        // Two refreshes: the GPU was late, and the controller sees all of it.
        assert_eq!(input(&times, 33.3, true), Some(33.3));
        // The same with a GPU that had next to nothing to do: the processor was late.
        let idle = [pass("world", Some(4.0))];
        assert_eq!(input(&idle, 33.3, true), Some(4.0 + WINDOW_MS));
        // A hitch of the processor is two frames at most.
        assert_eq!(input(&times, 120.0, true), Some(2.0 * TARGET));
    }

    #[test]
    fn without_times_the_wall_clock_is_what_the_controller_sees() {
        assert_eq!(controller_input(None, None, 21.0, true, TARGET), Some(21.0));
        assert_eq!(
            controller_input(None, None, 21.0, false, TARGET),
            Some(21.0)
        );
    }

    #[test]
    fn a_timed_device_that_has_no_times_yet_leaves_the_scale_alone() {
        assert_eq!(
            controller_input(Some(None), None, 120.0, true, TARGET),
            None
        );
        assert_eq!(
            controller_input(Some(Some(&[])), None, 120.0, true, TARGET),
            None
        );
    }

    #[test]
    fn a_frame_without_the_world_says_nothing_when_the_gpu_is_timed() {
        let times = [pass("ui", Some(0.1))];
        assert_eq!(input(&times, 16.0, false), None);
    }

    #[test]
    fn a_pass_that_cannot_be_trusted_hands_the_frame_back_to_the_wall_clock() {
        let times = [pass("world", Some(12.0)), pass("fxaa", None)];
        assert_eq!(input(&times, 40.0, true), Some(40.0));
        let times = [pass("world", Some(f64::NAN))];
        assert_eq!(input(&times, 40.0, true), Some(40.0));
    }

    /// Plays a level whose passes cost `level * 22.5 * scale^2` ms (a weak chip: the pixels decide) for `frames` frames on a
    /// display of `refresh_ms`, with the vertical sync on (a frame takes whole refreshes) or off; returns the scales used.
    fn play(
        dr: &mut DynamicResolution,
        level: f32,
        frames: usize,
        refresh_ms: f32,
        vsync: bool,
    ) -> Vec<f32> {
        let mut seen = Vec::new();
        for _ in 0..frames {
            let scale = dr.scale();
            let gpu = level * 22.5 * scale * scale + 1.5;
            // What the whole frame takes: the passes and what they leave out, in whole refreshes with the sync.
            let real = gpu + WINDOW_MS;
            let wall = if vsync {
                (real / refresh_ms).ceil() * refresh_ms
            } else {
                real.max(refresh_ms)
            };
            let times = [pass("world", Some(f64::from(gpu)))];
            let given = input(&times, wall, true).unwrap();
            seen.push(dr.frame(given));
        }
        seen
    }

    fn range(scales: &[f32]) -> (f32, f32) {
        scales
            .iter()
            .fold((1.0f32, 0.0f32), |(l, h), s| (l.min(*s), h.max(*s)))
    }

    /// A GPU that is too slow at the full size settles at a scale where its frame fits and holds it, with the vertical sync
    /// on or off, and a lighter stretch of level lets it back up to the ceiling: the wall-clock time alone could not (a frame
    /// of a 60 Hz display with the sync on is never shorter than one refresh).
    #[test]
    fn the_scale_settles_on_what_the_gpu_can_do_and_does_not_pump() {
        for vsync in [true, false] {
            let mut dr = DynamicResolution::new(config(), 0.85).unwrap();
            let first = play(&mut dr, 1.0, 400, TARGET, vsync);
            let (lo, hi) = range(&first[first.len() - 100..]);
            assert!(hi < 0.75, "vsync {vsync}: it came down from 0.85: {hi}");
            assert!(
                hi - lo <= 0.051,
                "vsync {vsync}: it holds a scale: {lo}..{hi}"
            );
            let frame_ms = hi * hi * 22.5 + 1.5 + WINDOW_MS;
            assert!(
                frame_ms <= TARGET * 1.05,
                "vsync {vsync}: {frame_ms} ms at {hi}"
            );
            let light = play(&mut dr, 0.3, 600, TARGET, vsync);
            assert!(
                (light.last().unwrap() - 0.85).abs() < 1e-3,
                "vsync {vsync}: back up: {:?}",
                light.last()
            );
        }
    }

    /// T04-152: a processor that needs 30 ms a frame (a horde on a weak laptop) with a GPU that is done in 5: the picture
    /// stays as big as it may be, since a smaller one would not make a frame shorter.
    #[test]
    fn a_slow_processor_does_not_make_the_picture_smaller() {
        let mut dr = DynamicResolution::new(config(), 0.85).unwrap();
        let times = [pass("world", Some(5.0))];
        for _ in 0..600 {
            let given = input(&times, 30.0, true).unwrap();
            assert!((dr.frame(given) - 0.85).abs() < 1e-3);
        }
    }

    /// The first second of a level: from the ceiling down in a handful of windows, never below where it ends up by more
    /// than a step.
    #[test]
    fn it_gets_to_the_scale_within_a_second_without_overshooting() {
        let mut dr = DynamicResolution::new(config(), 0.85).unwrap();
        let seen = play(&mut dr, 1.0, 600, TARGET, false);
        let end = seen[seen.len() - 1];
        let first_there = seen.iter().position(|s| (s - end).abs() < 1e-3).unwrap();
        assert!(first_there <= 60, "{first_there} frames to reach {end}");
        let lowest = seen.iter().copied().fold(1.0f32, f32::min);
        assert!(lowest >= end - 0.051, "{lowest} against {end}");
    }
}
