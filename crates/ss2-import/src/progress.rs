//! Progress of a copy: counters the worker updates and the window reads, without locks on the hot path.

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

    /// A file is finished.
    pub fn file_done(&self) {
        self.files_done.fetch_add(1, Ordering::Relaxed);
    }

    /// A file was already complete: count it and its bytes at once.
    pub fn file_resumed(&self, bytes: u64) {
        self.files_resumed.fetch_add(1, Ordering::Relaxed);
        self.add_bytes(bytes);
        self.file_done();
    }

    /// The numbers now.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            files_done: self.files_done.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            bytes_done: self.bytes_done.load(Ordering::Relaxed),
            bytes_total: self.bytes_total.load(Ordering::Relaxed),
            files_resumed: self.files_resumed.load(Ordering::Relaxed),
            current: self.current.lock().map(|c| c.clone()).unwrap_or_default(),
        }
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

    #[test]
    fn cancel_is_sticky() {
        let c = Cancel::default();
        assert!(!c.requested());
        c.request();
        assert!(c.requested());
    }
}
