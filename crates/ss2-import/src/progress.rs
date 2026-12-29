//! Progress of a copy: counters the worker updates and the window reads, without locks on the hot path.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The player's cancel button. Shared between the window and the worker.
#[derive(Debug, Default)]
pub struct Cancel(AtomicBool);

impl Cancel {
    /// Ask the worker to stop at the next chunk.
    pub fn request(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the player asked.
    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A copy in numbers, as the screen shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Files finished (copied now or already there).
    pub files_done: u64,
    /// Files in the plan.
    pub files_total: u64,
    /// Bytes finished or in progress.
    pub bytes_done: u64,
    /// Bytes in the plan.
    pub bytes_total: u64,
    /// Bytes copied by this job alone: not what an earlier try had left, and never taken back.
    pub bytes_copied: u64,
    /// Files that were already complete from an earlier try and were not copied again.
    pub files_resumed: u64,
    /// The file being copied now.
    pub current: String,
}

impl Snapshot {
    /// How much is done, 0 to 1 (0 when nothing is planned).
    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            return if self.files_total == 0 {
                0.0
            } else {
                self.files_done as f32 / self.files_total as f32
            };
        }
        (self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32
    }
}

/// The counters of one copy.
#[derive(Debug, Default)]
pub struct Progress {
    files_done: AtomicU64,
    files_total: AtomicU64,
    bytes_done: AtomicU64,
    bytes_total: AtomicU64,
    bytes_copied: AtomicU64,
    files_resumed: AtomicU64,
    current: Mutex<String>,
}

impl Progress {
    /// A fresh set of counters.
    pub fn new() -> Self {
        Self::default()
    }

    /// The plan's size.
    pub fn set_total(&self, files: u64, bytes: u64) {
        self.files_total.store(files, Ordering::Relaxed);
        self.bytes_total.store(bytes, Ordering::Relaxed);
    }

    /// Name the file being copied.
    pub fn set_current(&self, name: &str) {
        if let Ok(mut current) = self.current.lock() {
            current.clear();
            current.push_str(name);
        }
    }

    /// Bytes were copied.
    pub fn add_bytes(&self, n: u64) {
        self.bytes_copied.fetch_add(n, Ordering::Relaxed);
        self.add_kept(n);
    }

    /// Bytes are there from an earlier try.
    pub fn add_kept(&self, n: u64) {
        self.bytes_done.fetch_add(n, Ordering::Relaxed);
    }

    /// A try at a file failed or was cancelled: take back what it had counted.
    pub fn sub_bytes(&self, n: u64) {
        let _ = self
            .bytes_done
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(n))
            });
    }

    /// A mod that was planned is given up (T03-061): its `files` and `bytes` leave the totals and what was counted done for it
    /// (`done_files`, `done_bytes`) is taken back. What was copied stays counted as copied: the speed is what the storage did.
    pub fn forget(&self, files: u64, bytes: u64, done_files: u64, done_bytes: u64) {
        let less = |counter: &AtomicU64, n: u64| {
            let _ = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(n))
            });
        };
        less(&self.files_total, files);
        less(&self.bytes_total, bytes);
        less(&self.files_done, done_files);
        less(&self.bytes_done, done_bytes);
    }

    /// A file is finished.
    pub fn file_done(&self) {
        self.files_done.fetch_add(1, Ordering::Relaxed);
    }

    /// A file was already complete: count it and its bytes at once.
    pub fn file_resumed(&self, bytes: u64) {
        self.files_resumed.fetch_add(1, Ordering::Relaxed);
        self.add_kept(bytes);
        self.file_done();
    }

    /// The numbers now.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            files_done: self.files_done.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            bytes_done: self.bytes_done.load(Ordering::Relaxed),
            bytes_total: self.bytes_total.load(Ordering::Relaxed),
            bytes_copied: self.bytes_copied.load(Ordering::Relaxed),
            files_resumed: self.files_resumed.load(Ordering::Relaxed),
            current: self.current.lock().map(|c| c.clone()).unwrap_or_default(),
        }
    }
}

/// How far back a [`Pace`] looks, in seconds: long enough that one slow moment of a card does not show.
const PACE_WINDOW: f64 = 20.0;

/// The time between two looks a [`Pace`] keeps, in seconds.
const PACE_STEP: f64 = 0.5;

/// A [`Pace`] says nothing before it has seen this many seconds.
const PACE_SOONEST: f64 = 4.0;

/// How fast a copy goes and how long it still takes (T03-064), from looking at its numbers once a frame.
#[derive(Clone, Debug, Default)]
pub struct Pace {
    /// When, in seconds, and what [`Snapshot::bytes_copied`] was.
    looks: VecDeque<(f64, u64)>,
}

impl Pace {
    /// The numbers `snap` as they are at the time `now`, in seconds on any clock that goes on.
    pub fn look(&mut self, now: f64, snap: &Snapshot) {
        if let Some((last, _)) = self.looks.back()
            && now - last < PACE_STEP
        {
            return;
        }
        self.looks.push_back((now, snap.bytes_copied));
        while let Some((first, _)) = self.looks.front()
            && now - first > PACE_WINDOW
        {
            self.looks.pop_front();
        }
    }

    /// The bytes copied in a second, `None` while that cannot be said or nothing moves.
    pub fn per_second(&self) -> Option<u64> {
        let (first, last) = (self.looks.front()?, self.looks.back()?);
        let seconds = last.0 - first.0;
        let rate = last.1.saturating_sub(first.1) as f64 / seconds;
        (seconds >= PACE_SOONEST && rate >= 1.0).then_some(rate as u64)
    }

    /// `45 MB a second, about 2 minutes left`, empty while nothing can be said. Without the whole size only the first half.
    pub fn line(&self, snap: &Snapshot) -> String {
        let Some(rate) = self.per_second() else {
            return String::new();
        };
        let speed = format!("{} a second", format_bytes(rate));
        match snap.bytes_total.checked_sub(snap.bytes_done) {
            Some(left) if left > 0 => format!("{speed}, {}", time_left(left / rate)),
            _ => speed,
        }
    }
}

/// `about 2 minutes left`: no more exact than a card's speed is steady.
fn time_left(seconds: u64) -> String {
    match seconds {
        0..45 => "less than a minute left".into(),
        45..90 => "about a minute left".into(),
        90..3570 => format!("about {} minutes left", (seconds + 30) / 60),
        _ => "about an hour or more left".into(),
    }
}

/// `1.5 GB`, `640 MB`, `12 KB`, `0 B`: decimal units with at most one decimal, as storage settings show them.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [(&str, u64); 3] = [("GB", 1_000_000_000), ("MB", 1_000_000), ("KB", 1_000)];
    for (name, size) in UNITS {
        if bytes >= size {
            let tenths = (bytes as u128 * 10 / size as u128) as u64;
            return if tenths >= 1000 || tenths.is_multiple_of(10) {
                format!("{} {name}", tenths / 10)
            } else {
                format!("{}.{} {name}", tenths / 10, tenths % 10)
            };
        }
    }
    format!("{bytes} B")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_read_like_a_storage_screen() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1_000), "1 KB");
        assert_eq!(format_bytes(12_345), "12.3 KB");
        assert_eq!(format_bytes(640_000_000), "640 MB");
        assert_eq!(format_bytes(1_500_000_000), "1.5 GB");
        assert_eq!(format_bytes(3_000_000_000), "3 GB");
        assert_eq!(format_bytes(120_000_000_000), "120 GB");
    }

    #[test]
    fn the_fraction_follows_bytes_and_falls_back_to_files() {
        let p = Progress::new();
        assert_eq!(p.snapshot().fraction(), 0.0);
        p.set_total(4, 1000);
        p.add_bytes(250);
        assert!((p.snapshot().fraction() - 0.25).abs() < 1e-6);
        p.add_bytes(5000);
        assert_eq!(p.snapshot().fraction(), 1.0);
        let sizes_unknown = Progress::new();
        sizes_unknown.set_total(4, 0);
        sizes_unknown.file_done();
        assert!((sizes_unknown.snapshot().fraction() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn taking_bytes_back_never_goes_below_zero() {
        let p = Progress::new();
        p.add_bytes(10);
        p.sub_bytes(50);
        assert_eq!(p.snapshot().bytes_done, 0);
    }

    #[test]
    fn a_resumed_file_counts_as_done_and_as_resumed() {
        let p = Progress::new();
        p.set_total(2, 300);
        p.file_resumed(100);
        let s = p.snapshot();
        assert_eq!((s.files_done, s.files_resumed, s.bytes_done), (1, 1, 100));
    }

    /// What was there before is no speed, and what a failed try takes back does not make it negative.
    #[test]
    fn only_what_is_copied_now_counts_for_the_pace() {
        let p = Progress::new();
        p.set_total(3, 1000);
        p.file_resumed(400);
        p.add_kept(100);
        p.add_bytes(50);
        p.sub_bytes(150);
        let s = p.snapshot();
        assert_eq!((s.bytes_done, s.bytes_copied), (400, 50));
    }

    fn at(done: u64, copied: u64) -> Snapshot {
        Snapshot {
            files_total: 5,
            bytes_done: done,
            bytes_total: 3_000_000_000,
            bytes_copied: copied,
            ..Snapshot::default()
        }
    }

    #[test]
    fn the_pace_is_said_after_some_seconds_and_follows_the_copy() {
        const MB: u64 = 1_000_000;
        let mut pace = Pace::default();
        let mut line = String::new();
        // 1 GB was there; 20 MB a second, looked at 60 times a second.
        for frame in 0..=600 {
            let now = 100.0 + f64::from(frame) / 60.0;
            let copied = u64::from(frame as u32) * 20 * MB / 60;
            let snap = at(1000 * MB + copied, copied);
            pace.look(now, &snap);
            line = pace.line(&snap);
            assert_eq!(line.is_empty(), now < 104.0, "{now}: {line}");
        }
        assert_eq!(line, "20 MB a second, about 2 minutes left");
        assert!(pace.looks.len() < 50, "{} looks", pace.looks.len());
        // It gets twice as fast: after the window only that counts.
        for second in 1..=25 {
            let copied = 200 * MB + second * 40 * MB;
            let snap = at(1000 * MB + copied, copied);
            pace.look(110.0 + second as f64, &snap);
            line = pace.line(&snap);
        }
        assert_eq!(line, "40 MB a second, less than a minute left");
    }

    #[test]
    fn nothing_is_said_while_nothing_moves_or_after_a_break() {
        let mut pace = Pace::default();
        for second in 0..30 {
            pace.look(f64::from(second), &at(500, 500));
        }
        assert_eq!(pace.line(&at(500, 500)), "");
        // The app was asleep for an hour: the old looks are gone, the pace is found again.
        pace.look(4000.0, &at(10_000_500, 10_000_500));
        assert_eq!(pace.line(&at(10_000_500, 10_000_500)), "");
        // A source that does not say its sizes.
        pace.look(4010.0, &at(20_000_500, 20_000_500));
        let unknown = Snapshot {
            bytes_total: 0,
            ..at(20_000_500, 20_000_500)
        };
        assert_eq!(pace.line(&unknown), "1 MB a second");
    }

    #[test]
    fn the_time_left_reads_like_a_guess() {
        for (seconds, text) in [
            (0, "less than a minute left"),
            (44, "less than a minute left"),
            (60, "about a minute left"),
            (90, "about 2 minutes left"),
            (600, "about 10 minutes left"),
            (3569, "about 59 minutes left"),
            (3600, "about an hour or more left"),
        ] {
            assert_eq!(time_left(seconds), text, "{seconds}");
        }
    }

    #[test]
    fn cancel_is_sticky() {
        let c = Cancel::default();
        assert!(!c.requested());
        c.request();
        assert!(c.requested());
    }
}
