//! Reads from the archives that the main thread makes in a frame of play, written down so that the next one names
//! itself (T03-098). A file read, and the model, picture or sound made of it, in the frame in which it is first shown
//! or heard held that frame for 20 to 100 ms (T03-046, the weapons in Sam's hands). The game reads what a level holds
//! behind the loading screen; whatever is still read in a frame of play is a gap in that, and shows up here:
//!
//! * a read that took [`LOGGED_MS`] or more is logged on the spot, with its file, at most [`LOGGED_MAX`] times a run;
//! * a hitch (`slow frame:`, [`crate::frame_stats`]) says how many reads its frame made and the longest.
//!
//! Only the thread that [`arm`]ed counts: the sound bank's own thread, the save writer and the loading worker read in
//! the background and are not what this is about.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ss2_core::Result;
use ss2_vfs::{DirEntry, ReadSeek, Stat, Vfs, VfsPath};

/// A read this long (milliseconds) is worth a line of its own.
const LOGGED_MS: u128 = 2;

/// The most lines of that kind in one run: a level that reads a hundred files in play says so with a few.
const LOGGED_MAX: u32 = 40;

/// What the main thread read in the frame in progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameReads {
    /// How many files were opened or read.
    pub(crate) count: u32,
    /// How long they took to open or read.
    pub(crate) total: Duration,
    /// The longest of them, and its file.
    pub(crate) longest: (Duration, String),
    /// All of them, for the tests that say which.
    #[cfg(test)]
    pub(crate) files: Vec<String>,
}

thread_local! {
    /// Whether this thread is in a frame of play.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static READS: RefCell<FrameReads> = RefCell::new(FrameReads::default());
}

/// Lines written so far.
static LOGGED: AtomicU32 = AtomicU32::new(0);

/// A frame begins on this thread; `play` is whether it is one of a level in play (not a menu, not the loading
/// screen, not the frame that enters a level). The reads of the frame before are forgotten.
pub(crate) fn arm(play: bool) {
    ARMED.with(|armed| armed.set(play));
    READS.with(|reads| reads.take());
}

/// The frame ends on this thread: what it read.
pub(crate) fn take() -> FrameReads {
    ARMED.with(|armed| armed.set(false));
    READS.with(RefCell::take)
}

/// The functions of the game that asked for a file, the nearest first, with `SS2_READ_WHO` set (which slows the frames
/// that read, and needs a build with line tables).
#[cfg(test)]
fn who() -> String {
    if std::env::var_os("SS2_READ_WHO").is_none() {
        return String::new();
    }
    let all = std::backtrace::Backtrace::force_capture().to_string();
    let names = all
        .lines()
        .filter(|l| l.contains("ss2_") && !l.contains(" at "));
    let names = names.map(|l| l.trim().split_once(": ").map_or(l, |(_, name)| name));
    let names = names.filter(|n| !["frame_reads", "vfs::"].iter().any(|own| n.contains(own)));
    names
        .take(7)
        .map(|n| format!("<{}", n.replace(' ', "")))
        .collect()
}

/// A file was opened or read on this thread, and it took `took`.
fn note(path: &VfsPath, took: Duration) {
    if !ARMED.with(Cell::get) {
        return;
    }
    READS.with(|reads| {
        let mut reads = reads.borrow_mut();
        reads.count += 1;
        reads.total += took;
        #[cfg(test)]
        reads.files.push(format!("{}{}", path.as_str(), who()));
        if took >= reads.longest.0 {
            reads.longest = (took, path.as_str().to_owned());
        }
    });
    if took.as_millis() >= LOGGED_MS && LOGGED.fetch_add(1, Ordering::Relaxed) < LOGGED_MAX {
        tracing::info!(
            file = path.as_str(),
            ms = took.as_millis(),
            "read on the frame in play"
        );
    }
}

/// A file system whose reads are counted while the thread that makes them is in a frame of play.
pub(crate) struct Watched(pub(crate) Arc<dyn Vfs + Send + Sync>);

impl Vfs for Watched {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        self.0.stat(path)
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        let start = Instant::now();
        let file = self.0.open(path);
        note(path, start.elapsed());
        file
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        self.0.list(dir)
    }

    fn read(&self, path: &VfsPath) -> Result<Vec<u8>> {
        let start = Instant::now();
        let bytes = self.0.read(path);
        note(path, start.elapsed());
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_vfs::MemoryVfs;

    fn watched() -> Watched {
        let mut vfs = MemoryVfs::new();
        vfs.insert("a/one.txt", b"1".to_vec()).unwrap();
        vfs.insert("a/two.txt", b"22".to_vec()).unwrap();
        Watched(Arc::new(vfs))
    }

    fn path(text: &str) -> VfsPath {
        VfsPath::new(text).unwrap()
    }

    #[test]
    fn what_a_frame_of_play_reads_is_counted_and_the_longest_is_named() {
        let vfs = watched();
        arm(true);
        assert_eq!(vfs.read(&path("a/one.txt")).unwrap(), b"1");
        vfs.open(&path("a/two.txt")).unwrap();
        assert!(vfs.read(&path("a/missing.txt")).is_err());
        let reads = take();
        // A read that fails is a read too: it looked in the archives.
        assert_eq!(reads.count, 3);
        assert!(!reads.longest.1.is_empty());
        assert!(reads.total >= reads.longest.0);
    }

    #[test]
    fn a_frame_that_is_not_one_of_play_counts_nothing() {
        let vfs = watched();
        arm(false);
        vfs.read(&path("a/one.txt")).unwrap();
        assert_eq!(take(), FrameReads::default());
        // Nor does what is read before any frame began.
        vfs.read(&path("a/one.txt")).unwrap();
        assert_eq!(take(), FrameReads::default());
    }

    #[test]
    fn a_frame_begins_with_nothing_and_another_thread_is_not_counted() {
        let vfs = Arc::new(watched());
        arm(true);
        vfs.read(&path("a/one.txt")).unwrap();
        let other = vfs.clone();
        std::thread::spawn(move || {
            other.read(&path("a/two.txt")).unwrap();
        })
        .join()
        .unwrap();
        assert_eq!(take().count, 1);
        arm(true);
        assert_eq!(take().count, 0);
    }

    #[test]
    fn listing_and_looking_up_are_not_reads() {
        let vfs = watched();
        arm(true);
        vfs.stat(&path("a/one.txt")).unwrap();
        vfs.list(&path("a")).unwrap();
        assert_eq!(take().count, 0);
    }
}
