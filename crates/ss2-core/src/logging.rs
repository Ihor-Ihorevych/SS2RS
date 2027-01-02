//! Process-wide `tracing` setup shared by the binaries and by tests.

use std::sync::OnceLock;
use std::time::Duration;

use tracing_subscriber::EnvFilter;
#[cfg(not(target_os = "android"))]
use tracing_subscriber::fmt::writer::MakeWriterExt;

use crate::logfile::{FileLogConfig, RotatingFile};
use crate::logqueue::{LogQueue, LogWaiter};

/// Environment variable that overrides the default log filter, e.g. `SS2_LOG=ss2_vfs=debug`.
pub const LOG_ENV: &str = "SS2_LOG";

/// The log file's queue and, but on Android, the console's: what [`flush`] waits for.
static QUEUES: OnceLock<Vec<LogWaiter>> = OnceLock::new();

/// Wait until the lines logged so far are written, `longest` at most for each place they go to (T03-152): call it before the
/// program ends, whose other threads are not waited for, and before the log file is read. Without a log file there is
/// nothing to wait for.
pub fn flush(longest: Duration) {
    for queue in QUEUES.get().into_iter().flatten() {
        queue.flush(longest);
    }
}

/// Install the global subscriber. Returns `true` only for the call that installed it and
/// `false` if one already existed; it never panics, so it is safe to call from any thread.
pub fn init_logging(default_filter: &str) -> bool {
    let filter =
        EnvFilter::try_from_env(LOG_ENV).unwrap_or_else(|_| EnvFilter::new(default_filter));
    #[cfg(target_os = "android")]
    return android::install(filter, None);
    #[cfg(not(target_os = "android"))]
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .try_init()
        .is_ok()
}

/// Like [`init_logging`], but every record also goes to a size-rotated log file
/// ([`FileLogConfig`]): stdout and `<dir>/<stem>.log`, without colour codes. Returns whether this
/// call installed the subscriber (`false` if one already existed; the file is still opened and
/// a previous run's file rotated).
///
/// Both are written by threads of their own (T03-152, [`crate::logqueue`]): who logs never waits for a disk or a console.
/// See [`flush`] for the end of the run.
///
/// # Errors
/// [`Error::Io`](crate::Error::Io) when the log folder or file cannot be created or rotated, or there is no thread:
/// callers should fall back to [`init_logging`] and carry on.
pub fn init_logging_with_file(default_filter: &str, cfg: FileLogConfig) -> crate::Result<bool> {
    let dir = cfg.dir.clone();
    let queue = |name, out: Box<dyn std::io::Write + Send>| {
        LogQueue::new(name, out).map_err(|e| crate::Error::io(&dir, e))
    };
    let file = queue("log file", Box::new(RotatingFile::open(cfg)?))?;
    let filter =
        EnvFilter::try_from_env(LOG_ENV).unwrap_or_else(|_| EnvFilter::new(default_filter));
    #[cfg(target_os = "android")]
    let (waiters, installed) = (vec![file.waiter()], android::install(filter, Some(file)));
    #[cfg(not(target_os = "android"))]
    let (waiters, installed) = {
        let console = queue("log console", Box::new(std::io::stdout()))?;
        // The file first: a crash report reads it, and the console may be held.
        let waiters = vec![file.waiter(), console.waiter()];
        let installed = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(console.and(file))
            .try_init()
            .is_ok();
        (waiters, installed)
    };
    if installed {
        let _ = QUEUES.set(waiters);
    }
    Ok(installed)
}

/// Android has no terminal: records go to `logcat` under the tag `SS2RS` and, when there is a log file, to it as well.
#[cfg(target_os = "android")]
mod android {
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::prelude::*;

    use crate::logqueue::LogQueue;

    pub(super) fn install(filter: EnvFilter, file: Option<LogQueue>) -> bool {
        let logcat = tracing_android::layer("SS2RS").ok();
        let file = file.map(|file| {
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(file)
        });
        tracing_subscriber::registry()
            .with(filter)
            .with(logcat)
            .with(file)
            .try_init()
            .is_ok()
    }
}

/// One `info` record from a crate that has no `tracing` of its own (`ss2-vfs`): what was found at a mount, for the log of the run.
pub fn note(message: &str) {
    tracing::info!("{message}");
}

/// One `warn` record from a crate that has no `tracing` of its own (`ss2-vfs`): something skipped that the player may ask about.
pub fn warn(message: &str) {
    tracing::warn!("{message}");
}

/// Logging for tests: `warn` by default, output captured by the test harness.
pub fn init_for_tests() -> bool {
    let filter = EnvFilter::try_from_env(LOG_ENV).unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_test_writer()
        .try_init()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_init_returns_false() {
        let _first = init_logging("warn");
        assert!(!init_logging("warn"));
    }

    /// T03-152: what a crash report and the end of the run wait for.
    #[test]
    fn a_flush_waits_for_a_slow_disk_and_not_for_ever_for_one_that_hangs() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, mpsc};

        struct Slow(Arc<AtomicUsize>, mpsc::Receiver<()>);
        impl Write for Slow {
            fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_millis(30));
                if line == b"hang" {
                    let _ = self.1.recv();
                }
                // Bytes: lines that waited come in one write (T03-177).
                self.0.fetch_add(line.len(), Ordering::SeqCst);
                Ok(line.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let written = Arc::new(AtomicUsize::new(0));
        let (go, wait) = mpsc::channel();
        let queue = LogQueue::new("slow", Slow(Arc::clone(&written), wait)).unwrap();
        QUEUES.set(vec![queue.waiter()]).unwrap();
        for _ in 0..3 {
            (&queue).write_all(b"line").unwrap();
        }
        flush(Duration::from_secs(20));
        let lines = 3 * b"line".len();
        assert_eq!(written.load(Ordering::SeqCst), lines);
        (&queue).write_all(b"hang").unwrap();
        flush(Duration::from_millis(50));
        assert_eq!(written.load(Ordering::SeqCst), lines, "it gave up waiting");
        drop(go);
    }

    #[test]
    fn init_for_tests_is_safe_to_call_repeatedly() {
        let _first = init_for_tests();
        assert!(
            !init_for_tests(),
            "a subscriber must already exist after the first call"
        );
    }

    #[test]
    fn init_with_file_opens_the_log_file_even_if_a_subscriber_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let _ = init_logging("warn");
        let installed = init_logging_with_file("warn", FileLogConfig::new(tmp.path())).unwrap();
        assert!(!installed, "a subscriber was installed above");
        assert!(tmp.path().join("ss2.log").is_file());
    }

    #[test]
    fn init_with_file_reports_an_unusable_log_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let blocker = tmp.path().join("file");
        std::fs::write(&blocker, b"x").unwrap();
        let cfg = FileLogConfig::new(blocker.join("logs"));
        assert!(init_logging_with_file("warn", cfg).is_err());
    }

    #[test]
    fn concurrent_init_installs_exactly_once() {
        let handles: Vec<_> = (0..8)
            .map(|_| std::thread::spawn(|| init_logging("warn")))
            .collect();
        let installed = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|&b| b)
            .count();
        assert!(installed <= 1, "{installed} threads installed a subscriber");
    }
}
