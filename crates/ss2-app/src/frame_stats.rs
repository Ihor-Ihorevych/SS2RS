//! How long each stage of a frame takes (T03-042, `docs/PROFILING.md`).
//!
//! With `SS2_FRAME_STATS=1` the mean, 99th percentile and worst of every stage go to the log for each five seconds of
//! play, so that the cost of a frame can be read without a profiler or a viewer. Only frames of a running level are
//! counted: menus, the pause screen and loading are not.
//!
//! Without the variable the stages are timed too, for two things: a frame of play longer than 34 ms (50 on a phone) is logged with
//! its longest stages, at most one line per two seconds (T07-092), so that a hitch somebody felt is in their log; and
//! every ten seconds of play one line gives the frame rate and the average, 95th percentile and worst frame time
//! (T03-091), on every platform, so a phone's log says how it ran.

use std::time::{Duration, Instant};

use crate::frame_reads::FrameReads;
use ss2_render::made::Made;

/// How much frame time one report covers.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// How much frame time one line of the always-on summary covers.
const SUMMARY_EVERY: Duration = Duration::from_secs(10);

/// A frame of play longer than this is a hitch: two frames of a 60 Hz screen lost. A phone is that slow in every
/// frame, so there it takes more.
const SLOW_FRAME: Duration =
    Duration::from_millis(if cfg!(target_os = "android") { 50 } else { 34 });

/// The least time between two lines about hitches.
const SLOW_FRAME_EVERY: Duration = Duration::from_secs(2);

/// A step of a hitch shorter than this is not worth its name in the log.
const NAMED_STEP: Duration = Duration::from_millis(5);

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
    /// Encoding, submit and present.
    Render,
    /// Waiting for the window's next picture: the display or the GPU is behind.
    Wait,
    /// The whole of the app's frame.
    Frame,
}

impl Stage {
    const ALL: [Self; 7] = [
        Self::Logic,
        Self::Particles,
        Self::Pose,
        Self::Upload,
        Self::Render,
        Self::Wait,
        Self::Frame,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Logic => "logic",
            Self::Particles => "particles",
            Self::Pose => "pose",
            Self::Upload => "upload",
            Self::Render => "render",
            Self::Wait => "wait",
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
    /// Only hitches are logged: no frames are kept for the five-second report.
    hitches_only: bool,
    /// The whole-frame times since the last line of the always-on summary.
    window: Vec<Duration>,
    /// The longest named step of the frame in progress ([`step`]).
    longest_step: (Duration, &'static str),
    /// The time of each named step over the kept frames.
    steps: std::collections::BTreeMap<&'static str, Duration>,
    /// What the frame in progress read from the archives (T03-098).
    reads: FrameReads,
    /// What it made on the graphics card (T03-109).
    made: Made,
    /// When the last hitch was logged.
    slow_logged: Option<Instant>,
    /// Hitches since then that the rate limit kept out of the log.
    slow_unlogged: u32,
    /// Every named step and stage of the frame in progress, for the measurement of the busiest moments (T03-104).
    #[cfg(test)]
    pub(crate) laps: Vec<(&'static str, Duration)>,
    /// What the last frame of play read, for the same.
    #[cfg(test)]
    pub(crate) last_reads: FrameReads,
    /// And what it made.
    #[cfg(test)]
    pub(crate) last_made: Made,
}

impl FrameStats {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The statistics: the whole report with `SS2_FRAME_STATS=1`, the hitches alone without.
    pub(crate) fn from_env() -> Self {
        Self::from_value(std::env::var("SS2_FRAME_STATS").ok().as_deref())
    }

    fn from_value(value: Option<&str>) -> Self {
        Self {
            hitches_only: value != Some("1"),
            ..Self::new()
        }
    }

    /// Whether the five-second report is on (`SS2_FRAME_STATS=1`): the app then times the passes on the GPU too (T04-019b).
    pub(crate) fn reports(&self) -> bool {
        !self.hitches_only
    }

    /// The log line about the frame in progress, when it was a hitch and the last line is old enough. Ask before
    /// [`Self::end_frame`].
    pub(crate) fn slow_frame(&mut self, now: Instant) -> Option<String> {
        let frame = self.current[Stage::Frame as usize];
        if frame <= SLOW_FRAME {
            return None;
        }
        if self
            .slow_logged
            .is_some_and(|at| now.saturating_duration_since(at) < SLOW_FRAME_EVERY)
        {
            self.slow_unlogged = self.slow_unlogged.saturating_add(1);
            return None;
        }
        self.slow_logged = Some(now);
        let unlogged = std::mem::take(&mut self.slow_unlogged);
        let mut stages: Vec<(Stage, Duration)> = Stage::ALL
            .iter()
            .filter(|&&stage| stage != Stage::Frame)
            .map(|&stage| (stage, self.current[stage as usize]))
            .collect();
        stages.sort_by_key(|&(_, time)| std::cmp::Reverse(time));
        let top: Vec<String> = stages
            .iter()
            .take(3)
            .map(|(stage, time)| format!("{} {}", stage.name(), time.as_millis()))
            .collect();
        let mut line = format!(
            "slow frame: {} ms ({} ms)",
            frame.as_millis(),
            top.join(", ")
        );
        let (time, name) = self.longest_step;
        if time >= NAMED_STEP {
            line += &format!("; {name} alone {} ms", time.as_millis());
        }
        // T03-098: a read in play is the likeliest cause of a hitch that nothing else explains.
        let reads = &self.reads;
        if reads.count > 0 {
            line += &format!(
                "; {} reads from the archives in this frame, {} ms in all, the longest {} ms ({})",
                reads.count,
                reads.total.as_millis(),
                reads.longest.0.as_millis(),
                reads.longest.1
            );
        }
        // T03-109: and what has to be made for the graphics card is the next.
        if self.made.count() > 0 {
            line += &format!("; made on the graphics card: {}", self.made);
        }
        if unlogged > 0 {
            line += &format!("; {unlogged} more since the last line");
        }
        Some(line)
    }

    /// What the frame in progress read from the archives.
    pub(crate) fn record_reads(&mut self, reads: FrameReads) {
        #[cfg(test)]
        {
            self.last_reads = reads.clone();
        }
        self.reads = reads;
    }

    /// What the frame in progress made on the graphics card.
    pub(crate) fn record_made(&mut self, made: Made) {
        #[cfg(test)]
        {
            self.last_made = made;
        }
        self.made = made;
    }

    /// A named step of the frame in progress took `time`.
    fn note_step(&mut self, name: &'static str, time: Duration) {
        #[cfg(test)]
        self.laps.push((name, time));
        if time > self.longest_step.0 {
            self.longest_step = (time, name);
        }
        if !self.hitches_only {
            *self.steps.entry(name).or_default() += time;
        }
    }

    /// Add `time` to `stage` of the frame in progress.
    pub(crate) fn record(&mut self, stage: Stage, time: Duration) {
        #[cfg(test)]
        self.laps.push((stage.name(), time));
        self.current[stage as usize] += time;
    }

    /// `time` of the frame's rendering was waiting for the window's next picture.
    pub(crate) fn record_wait(&mut self, time: Duration) {
        let render = &mut self.current[Stage::Render as usize];
        let time = time.min(*render);
        *render -= time;
        self.record(Stage::Wait, time);
    }

    /// The frame's redraw took `whole`: what its particles, posing and rendering did not is the upload stage.
    pub(crate) fn record_redraw(&mut self, whole: Duration) {
        let timed: Duration = [Stage::Particles, Stage::Pose, Stage::Render, Stage::Wait]
            .iter()
            .map(|&stage| self.current[stage as usize])
            .sum();
        self.record(Stage::Upload, whole.saturating_sub(timed));
    }

    /// Keep the frame in progress; a stage it did not record counts as zero.
    pub(crate) fn end_frame(&mut self) {
        self.window.push(self.current[Stage::Frame as usize]);
        if self.hitches_only {
            self.discard_frame();
            return;
        }
        for (samples, time) in self.samples.iter_mut().zip(&mut self.current) {
            samples.push(std::mem::take(time));
        }
        self.longest_step = Default::default();
        self.reads = FrameReads::default();
        self.made = Made::default();
    }

    /// Forget the frame in progress: it was not one of play.
    pub(crate) fn discard_frame(&mut self) {
        #[cfg(test)]
        self.laps.clear();
        self.current = Default::default();
        self.longest_step = Default::default();
        self.reads = FrameReads::default();
        self.made = Made::default();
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

    /// The always-on summary line once the frames since the last one add up to [`SUMMARY_EVERY`]: how many, the frame rate, and the
    /// average, 95th percentile (nearest rank) and worst frame time in milliseconds. Starts the next window.
    pub(crate) fn summary_line_if_due(&mut self) -> Option<String> {
        let time: Duration = self.window.iter().sum();
        if time < SUMMARY_EVERY {
            return None;
        }
        let mut times = std::mem::take(&mut self.window);
        times.sort_unstable();
        let count = times.len();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let p95 = times[(count * 95).div_ceil(100) - 1];
        let worst = times[count - 1];
        Some(format!(
            "frame time: {count} frames in {:.1} s of play, {:.1} fps; ms avg {:.2}, p95 {:.2}, max {:.2}",
            time.as_secs_f64(),
            count as f64 / time.as_secs_f64(),
            ms(time) / count as f64,
            ms(p95),
            ms(worst)
        ))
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
        let mut steps: Vec<_> = std::mem::take(&mut self.steps).into_iter().collect();
        steps.sort_by_key(|&(_, time)| std::cmp::Reverse(time));
        let steps: Vec<String> = steps
            .iter()
            .map(|(name, all)| (name, ms(*all) / frames.len() as f64))
            .take_while(|(_, mean)| *mean >= 0.005)
            .map(|(name, mean)| format!("{name} {mean:.2}"))
            .collect();
        let report = format!("{report}; steps, ms mean: {}", steps.join(", "));
        self.samples.iter_mut().for_each(Vec::clear);
        Some(report)
    }
}

/// The step `name` of the frame ends now and the next one begins: a hitch names its longest one (T07-092).
pub(crate) fn step(stats: &mut Option<FrameStats>, name: &'static str, since: &mut Instant) {
    let now = Instant::now();
    if let Some(stats) = stats {
        stats.note_step(name, now.saturating_duration_since(*since));
    }
    *since = now;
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
    fn only_a_one_keeps_frames_for_the_report() {
        assert!(!FrameStats::from_value(Some("1")).hitches_only);
        for off in [None, Some(""), Some("0"), Some("yes")] {
            let mut stats = FrameStats::from_value(off);
            stats.record(Stage::Frame, ms(6000));
            stats.end_frame();
            assert_eq!(stats.report_if_due(), None, "{off:?}");
        }
    }

    #[test]
    fn a_hitch_names_its_longest_stages_and_is_logged_once_per_two_seconds() {
        let mut stats = FrameStats::from_value(None);
        let start = Instant::now();
        let frame = |stats: &mut FrameStats, whole: u64, at: u64| {
            stats.record(Stage::Logic, ms(7));
            stats.record(Stage::Render, ms(60));
            stats.record(Stage::Pose, ms(12));
            stats.record(Stage::Frame, ms(whole));
            let line = stats.slow_frame(start + ms(at));
            stats.end_frame();
            line
        };
        assert_eq!(frame(&mut stats, 34, 0), None);
        assert_eq!(
            frame(&mut stats, 83, 0).as_deref(),
            Some("slow frame: 83 ms (render 60, pose 12, logic 7 ms)")
        );
        assert_eq!(frame(&mut stats, 90, 1999), None);
        assert_eq!(
            frame(&mut stats, 70, 2000).as_deref(),
            Some("slow frame: 70 ms (render 60, pose 12, logic 7 ms); 1 more since the last line")
        );
    }

    #[test]
    fn waiting_for_the_window_is_not_counted_as_drawing() {
        let mut stats = FrameStats::from_value(Some("1"));
        stats.record(Stage::Render, ms(9));
        stats.record_wait(ms(6));
        stats.record_redraw(ms(20));

        stats.end_frame();
        assert_eq!(of(&stats, Stage::Render).0, ms(3));
        assert_eq!(of(&stats, Stage::Wait).0, ms(6));
        assert_eq!(of(&stats, Stage::Upload).0, ms(11));
    }

    #[test]
    fn a_hitch_names_its_longest_step_of_its_own_frame_only() {
        let mut stats = FrameStats::from_value(None);
        let start = Instant::now();
        stats.note_step("items", ms(30));
        stats.note_step("weapon in view", ms(9));
        stats.record(Stage::Upload, ms(60));
        stats.record(Stage::Frame, ms(60));
        let line = stats.slow_frame(start).expect("a hitch");
        assert!(line.ends_with("; items alone 30 ms"), "{line}");
        stats.end_frame();
        stats.record(Stage::Frame, ms(60));
        let line = stats.slow_frame(start + ms(3000)).expect("a hitch");
        assert!(!line.contains("alone"), "{line}");
    }

    #[test]
    fn a_hitch_says_what_its_frame_read_and_the_next_frame_starts_clean() {
        let mut stats = FrameStats::from_value(None);
        let start = Instant::now();
        stats.record(Stage::Frame, ms(60));
        stats.record_reads(FrameReads {
            count: 3,
            total: ms(48),
            longest: (ms(40), "models/gun.mdl".to_owned()),
            files: Vec::new(),
        });
        let line = stats.slow_frame(start).expect("a hitch");
        assert!(
            line.ends_with(
                "; 3 reads from the archives in this frame, 48 ms in all, the longest 40 ms (models/gun.mdl)"
            ),
            "{line}"
        );
        stats.end_frame();
        stats.record(Stage::Frame, ms(60));
        let line = stats.slow_frame(start + ms(3000)).expect("a hitch");
        assert!(!line.contains("reads"), "{line}");
    }

    #[test]
    fn the_summary_line_is_due_every_ten_seconds_even_without_the_full_report() {
        let mut stats = FrameStats::from_value(None);
        for _ in 0..99 {
            stats.record(Stage::Frame, ms(100));
            stats.end_frame();
        }
        assert_eq!(stats.summary_line_if_due(), None, "9.9 s so far");
        stats.record(Stage::Frame, ms(100));
        stats.end_frame();
        let line = stats.summary_line_if_due().expect("ten seconds of frames");
        assert_eq!(
            line,
            "frame time: 100 frames in 10.0 s of play, 10.0 fps; ms avg 100.00, p95 100.00, max 100.00"
        );
        assert_eq!(stats.summary_line_if_due(), None, "the window starts again");
    }

    #[test]
    fn the_summary_names_the_slowest_five_percent_and_the_worst_frame() {
        let mut stats = FrameStats::from_value(None);
        for n in 1..=100u64 {
            // 99 frames of 1 ms to 99 ms and one of 6 s, so that the window is long enough.
            stats.record(Stage::Frame, if n == 100 { ms(6000) } else { ms(n) });
            stats.end_frame();
        }
        let line = stats.summary_line_if_due().expect("a long enough window");
        assert!(line.contains("p95 95.00, max 6000.00"), "{line}");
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
