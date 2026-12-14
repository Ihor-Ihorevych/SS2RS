//! How long each stage of a frame takes (T03-042, `docs/PROFILING.md`).
//!
//! With `SS2_FRAME_STATS=1` the mean, 99th percentile and worst of every stage go to the log for each five seconds of
//! play, so that the cost of a frame can be read without a profiler or a viewer. Only frames of a running level are
//! counted: menus, the pause screen and loading are not.

use std::time::{Duration, Instant};

/// How much frame time one report covers.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// A part of a frame. All times are what the main thread spends, waits included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// The game's tick and what reads its results straight after it (`App::advance`).
    Logic,
    /// Stepping the particles, building their vertices and sending them to the GPU.
    Particles,
    /// Posing the puppets (`puppet_render::pose`).
    Pose,
    /// The rest of `App::redraw`: rebuilds, the other poses, the HUD and the uploads.
    Upload,
    /// Waiting for the window's next picture, encoding, submit and present.
    Render,
    /// The whole of the app's frame.
    Frame,
}

impl Stage {
    const ALL: [Self; 6] = [
        Self::Logic,
        Self::Particles,
        Self::Pose,
        Self::Upload,
        Self::Render,
        Self::Frame,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Logic => "logic",
            Self::Particles => "particles",
            Self::Pose => "pose",
            Self::Upload => "upload",
            Self::Render => "render",
            Self::Frame => "frame",
        }
    }
}

/// The stage times of the frames since the last report.
#[derive(Debug, Default)]
pub(crate) struct FrameStats {
    /// The frame in progress, by [`Stage`].
    current: [Duration; Stage::ALL.len()],
    /// One entry per finished frame, by [`Stage`].
    samples: [Vec<Duration>; Stage::ALL.len()],
}

impl FrameStats {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The statistics, when `SS2_FRAME_STATS=1` asks for them.
    pub(crate) fn from_env() -> Option<Self> {
        Self::from_value(std::env::var("SS2_FRAME_STATS").ok().as_deref())
    }

    fn from_value(value: Option<&str>) -> Option<Self> {
        (value == Some("1")).then(Self::new)
    }

    /// Add `time` to `stage` of the frame in progress.
    pub(crate) fn record(&mut self, stage: Stage, time: Duration) {
        self.current[stage as usize] += time;
    }

    /// The frame's redraw took `whole`: what its particles, posing and rendering did not is the upload stage.
    pub(crate) fn record_redraw(&mut self, whole: Duration) {
        let timed: Duration = [Stage::Particles, Stage::Pose, Stage::Render]
            .iter()
            .map(|&stage| self.current[stage as usize])
            .sum();
        self.record(Stage::Upload, whole.saturating_sub(timed));
    }

    /// Keep the frame in progress; a stage it did not record counts as zero.
    pub(crate) fn end_frame(&mut self) {
        for (samples, time) in self.samples.iter_mut().zip(&mut self.current) {
            samples.push(std::mem::take(time));
        }
    }

    /// Forget the frame in progress: it was not one of play.
    pub(crate) fn discard_frame(&mut self) {
        self.current = Default::default();
    }

    /// Mean, 99th percentile (nearest rank) and worst of every stage over the kept frames; zeros without one.
    pub(crate) fn summary(&self) -> Vec<(Stage, Duration, Duration, Duration)> {
        Stage::ALL
            .iter()
            .map(|&stage| {
                let mut times = self.samples[stage as usize].clone();
                times.sort_unstable();
                let Some(&worst) = times.last() else {
                    return (stage, Duration::ZERO, Duration::ZERO, Duration::ZERO);
                };
                let count = u32::try_from(times.len()).unwrap_or(u32::MAX);
                let mean = times.iter().sum::<Duration>() / count;
                let p99 = times[(times.len() * 99).div_ceil(100) - 1];
                (stage, mean, p99, worst)
            })
            .collect()
    }

    /// The report line once the kept frames add up to [`REPORT_EVERY`], which starts the next five seconds.
    pub(crate) fn report_if_due(&mut self) -> Option<String> {
        let frames = &self.samples[Stage::Frame as usize];
        let time: Duration = frames.iter().sum();
        if time < REPORT_EVERY {
            return None;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let stages: Vec<String> = self
            .summary()
            .into_iter()
            .map(|(stage, mean, p99, worst)| {
                let name = stage.name();
                format!("{name} {:.2}/{:.2}/{:.2}", ms(mean), ms(p99), ms(worst))
            })
            .collect();
        let report = format!(
            "{} frames in {:.1} s of frame time; ms mean/p99/worst: {}",
            frames.len(),
            time.as_secs_f64(),
            stages.join(", ")
        );
        self.samples.iter_mut().for_each(Vec::clear);
        Some(report)
    }
}

/// Add the time since `from` to `stage`, when statistics are being taken.
pub(crate) fn lap(stats: &mut Option<FrameStats>, stage: Stage, from: Instant) {
    if let Some(stats) = stats {
        stats.record(stage, from.elapsed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn of(stats: &FrameStats, stage: Stage) -> (Duration, Duration, Duration) {
        let row = stats.summary().into_iter().find(|r| r.0 == stage);
        let (_, mean, p99, worst) = row.expect("every stage has a row");
        (mean, p99, worst)
    }

    #[test]
    fn summary_reports_mean_p99_and_worst_per_stage() {
        let mut stats = FrameStats::new();
        for n in 1..=100 {
            stats.record(Stage::Pose, ms(n));
            stats.end_frame();
        }
        assert_eq!(
            of(&stats, Stage::Pose),
            (Duration::from_micros(50_500), ms(99), ms(100))
        );
        assert_eq!(of(&stats, Stage::Particles), (ms(0), ms(0), ms(0)));
    }

    #[test]
    fn records_of_one_stage_in_one_frame_add_up_and_a_dropped_frame_leaves_nothing() {
        let mut stats = FrameStats::new();
        stats.record(Stage::Logic, ms(40));
        stats.discard_frame();
        stats.record(Stage::Logic, ms(2));
        stats.record(Stage::Logic, ms(3));
        stats.end_frame();
        assert_eq!(of(&stats, Stage::Logic), (ms(5), ms(5), ms(5)));
    }

    #[test]
    fn upload_is_what_is_left_of_the_redraw() {
        let mut stats = FrameStats::new();
        stats.record(Stage::Particles, ms(2));
        stats.record(Stage::Pose, ms(1));
        stats.record(Stage::Render, ms(4));
        stats.record(Stage::Logic, ms(3));
        stats.record_redraw(ms(10));
        stats.end_frame();
        assert_eq!(of(&stats, Stage::Upload).0, ms(3));
    }

    #[test]
    fn only_a_one_turns_it_on() {
        assert!(FrameStats::from_value(Some("1")).is_some());
        for off in [None, Some(""), Some("0"), Some("yes")] {
            assert!(FrameStats::from_value(off).is_none(), "{off:?}");
        }
    }

    #[test]
    fn the_report_is_due_every_five_seconds_and_clears_the_window() {
        let mut stats = FrameStats::new();
        stats.record(Stage::Frame, ms(4999));
        stats.end_frame();
        assert_eq!(stats.report_if_due(), None);
        stats.record(Stage::Frame, ms(1));
        stats.end_frame();
        let report = stats.report_if_due().expect("five seconds of frames");
        assert!(report.starts_with("2 frames in 5.0 s"), "{report}");
        assert!(report.contains("frame 2500.00/4999.00/4999.00"), "{report}");
        assert_eq!(of(&stats, Stage::Frame), (ms(0), ms(0), ms(0)));
    }
}
