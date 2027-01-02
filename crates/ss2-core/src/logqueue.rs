//! Log lines written by a thread of their own (T03-152).
//!
//! A write to the console or to the log file may take as long as the system likes: a virus scanner looks at the file, the
//! disk is busy, somebody marks text in the console's window (Windows then holds every write to it until he lets go). The
//! thread that draws the game must not wait for that. It puts the finished line into a [`LogQueue`] and goes on; the queue's
//! thread writes it, at once when nothing is in the way.
//!
//! The queue is bounded: lines that find it full are left out and counted, and the count is written once there is room, so a
//! console that never takes a line again costs a fixed amount of memory. [`LogQueue::flush`] waits, but not for ever, until
//! what was put in is written: at the end of the run and before a crash report reads the end of the log.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How many lines wait at most: far more than a level load says at the finest filter, and a few megabytes.
const LINES: usize = 16 * 1024;

/// How many bytes of waiting lines are written in one go (T03-177): each write may be looked at by a virus scanner.
const AT_ONCE: usize = 64 * 1024;

/// Write `lines` to `out`, as many in one go as fit in [`AT_ONCE`]. Lines that are refused together are tried on their own.
fn write_lines(out: &mut impl Write, lines: &[Vec<u8>]) {
    let mut rest = lines;
    while let Some(first) = rest.first() {
        let mut bytes = first.len();
        let more = rest[1..].iter().take_while(|line| {
            bytes += line.len();
            bytes <= AT_ONCE
        });
        let (now, later) = rest.split_at(1 + more.count());
        // A console that is gone or a full disk: there is nowhere left to say it.
        if out.write_all(&now.concat()).is_err() && now.len() > 1 {
            for line in now {
                let _ = out.write_all(line);
            }
        }
        rest = later;
    }
}

#[derive(Debug, Default)]
struct State {
    lines: VecDeque<Vec<u8>>,
    /// The thread took lines and has not written them all yet.
    writing: bool,
    /// Lines that found the queue full since the last one that did not.
    left_out: u64,
    /// Nobody puts anything in any more.
    closed: bool,
}

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    /// Something to write, or the end.
    work: Condvar,
    /// Everything is written.
    idle: Condvar,
    most: usize,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        // A line of the log is no reason to panic over another thread's panic: the state is whole after every step.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, line: &[u8]) {
        let mut state = self.state();
        if state.lines.len() >= self.most {
            state.left_out += 1;
            return;
        }
        state.lines.push_back(line.to_vec());
        drop(state);
        self.work.notify_one();
    }

    fn write_all_to(&self, mut out: impl Write) {
        loop {
            let (mut lines, left_out) = {
                let mut state = self.state();
                state.writing = false;
                if state.lines.is_empty() {
                    self.idle.notify_all();
                }
                while state.lines.is_empty() && !state.closed {
                    state = self
                        .work
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                if state.lines.is_empty() {
                    return;
                }
                state.writing = true;
                (
                    std::mem::take(&mut state.lines),
                    std::mem::take(&mut state.left_out),
                )
            };
            write_lines(&mut out, lines.make_contiguous());
            if left_out > 0 {
                let _ = writeln!(
                    out,
                    "({left_out} log lines left out: they came faster than they could be written)"
                );
            }
            let _ = out.flush();
        }
    }
}

/// The way in of a queue of log lines; its thread ends when this is dropped and everything is written.
#[derive(Debug)]
pub struct LogQueue(Arc<Shared>);

/// To wait for a queue whose way in belongs to somebody else ([`LogQueue::waiter`]).
#[derive(Clone, Debug)]
pub struct LogWaiter(Arc<Shared>);

impl LogQueue {
    /// Write what is put in to `out`, on a new thread called `name`.
    ///
    /// # Errors
    /// The system's, when it gives no thread.
    pub fn new(name: &str, out: impl Write + Send + 'static) -> io::Result<Self> {
        Self::with_room(name, out, LINES)
    }

    fn with_room(name: &str, out: impl Write + Send + 'static, most: usize) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            work: Condvar::new(),
            idle: Condvar::new(),
            most,
        });
        let its = Arc::clone(&shared);
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || its.write_all_to(out))?;
        Ok(Self(shared))
    }

    /// See [`LogWaiter::flush`].
    pub fn flush(&self, longest: Duration) -> bool {
        self.waiter().flush(longest)
    }

    /// What waits for this queue after the queue was given away.
    #[must_use]
    pub fn waiter(&self) -> LogWaiter {
        LogWaiter(Arc::clone(&self.0))
    }
}

impl LogWaiter {
    /// Wait until every line put in so far is written, `longest` at most. Returns whether it is.
    pub fn flush(&self, longest: Duration) -> bool {
        let (state, _) = self
            .0
            .idle
            .wait_timeout_while(self.0.state(), longest, |s| {
                s.writing || !s.lines.is_empty()
            })
            .unwrap_or_else(PoisonError::into_inner);
        !state.writing && state.lines.is_empty()
    }
}

impl Drop for LogQueue {
    fn drop(&mut self) {
        self.0.state().closed = true;
        self.0.work.notify_one();
    }
}

/// One `write` is one line: `tracing_subscriber`'s formatter hands over a finished record at a time.
impl Write for &LogQueue {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.0.put(line);
        Ok(line.len())
    }

    /// Does not wait: that is [`LogQueue::flush`], with a limit.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogQueue {
    type Writer = &'a Self;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};

    const LONG: Duration = Duration::from_secs(20);

    /// A console that takes nothing until it is let go, and then tells what it took.
    struct Held {
        go: Receiver<()>,
        entered: Sender<()>,
        took: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Held {
        fn write(&mut self, line: &[u8]) -> io::Result<usize> {
            let _ = self.entered.send(());
            let _ = self.go.recv();
            self.took.lock().unwrap().extend_from_slice(line);
            Ok(line.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Console {
        go: Option<Sender<()>>,
        entered: Receiver<()>,
        took: Arc<Mutex<Vec<u8>>>,
    }

    impl Console {
        fn text(&self) -> String {
            String::from_utf8(self.took.lock().unwrap().clone()).unwrap()
        }
    }

    fn held(room: usize) -> (LogQueue, Console) {
        let (go, wait) = channel();
        let (entered, enters) = channel();
        let took = Arc::default();
        let out = Held {
            go: wait,
            entered,
            took: Arc::clone(&took),
        };
        let queue = LogQueue::with_room("held", out, room).unwrap();
        let console = Console {
            go: Some(go),
            entered: enters,
            took,
        };
        (queue, console)
    }

    fn say(queue: &LogQueue, line: &str) {
        let mut way_in = queue;
        way_in.write_all(line.as_bytes()).unwrap();
    }

    /// The bug: a console whose text is being marked takes nothing, and the game stood still until it did.
    #[test]
    fn who_logs_does_not_wait_for_a_console_that_takes_nothing() {
        let (queue, mut console) = held(100);
        say(&queue, "one\n");
        console.entered.recv_timeout(LONG).unwrap();
        // The console holds "one"; each of these would stand here for ever if it were written by this thread.
        say(&queue, "two\n");
        say(&queue, "three\n");
        assert_eq!(console.text(), "");
        assert!(
            !queue.flush(Duration::from_millis(1)),
            "it says it is not done"
        );
        console.go = None;
        assert!(queue.flush(LONG));
        assert_eq!(console.text(), "one\ntwo\nthree\n");
    }

    /// T03-177: a write can take ten milliseconds where a virus scanner looks at each, and a crash report waits for half a second.
    #[test]
    fn what_waited_is_written_in_one_go() {
        let (queue, mut console) = held(1000);
        say(&queue, "first\n");
        console.entered.recv_timeout(LONG).unwrap();
        let lines: Vec<String> = (0..1000).map(|n| format!("line {n}\n")).collect();
        for line in &lines {
            say(&queue, line);
        }
        console.go = None;
        assert!(queue.flush(LONG));
        assert_eq!(console.text(), format!("first\n{}", lines.concat()));
        assert_eq!(console.entered.try_iter().count(), 1, "writes");
    }

    #[test]
    fn what_does_not_fit_is_counted_and_told() {
        let (queue, mut console) = held(2);
        say(&queue, "one\n");
        console.entered.recv_timeout(LONG).unwrap();
        for line in ["two\n", "three\n", "four\n", "five\n"] {
            say(&queue, line);
        }
        console.go = None;
        assert!(queue.flush(LONG));
        let text = console.text();
        assert!(
            text.starts_with("one\ntwo\nthree\n(2 log lines left out"),
            "{text}"
        );
        say(&queue, "six\n");
        assert!(queue.flush(LONG));
        assert!(console.text().ends_with(")\nsix\n"), "{}", console.text());
    }

    /// The thread writes what is left when the queue goes, and ends.
    #[test]
    fn a_dropped_queue_writes_what_it_has() {
        let (queue, mut console) = held(100);
        let waiter = queue.waiter();
        say(&queue, "one\n");
        say(&queue, "two\n");
        drop(queue);
        console.go = None;
        assert!(waiter.flush(LONG));
        assert_eq!(console.text(), "one\ntwo\n");
        // The writer is dropped with the thread: nobody is left to say that a line came in.
        assert!(std::iter::from_fn(|| console.entered.recv_timeout(LONG).ok()).count() >= 1);
    }

    /// A line that a file refuses does not stop those after it.
    #[test]
    fn an_error_is_not_the_end() {
        struct Fails(u32, Arc<Mutex<Vec<u8>>>);
        impl Write for Fails {
            fn write(&mut self, line: &[u8]) -> io::Result<usize> {
                self.0 += 1;
                if self.0 == 1 {
                    return Err(io::Error::other("full"));
                }
                self.1.lock().unwrap().extend_from_slice(line);
                Ok(line.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::other("full"))
            }
        }
        let took = Arc::default();
        let queue = LogQueue::new("fails", Fails(0, Arc::clone(&took))).unwrap();
        say(&queue, "one\n");
        assert!(queue.flush(LONG));
        say(&queue, "two\n");
        assert!(queue.flush(LONG));
        assert_eq!(*took.lock().unwrap(), b"two\n");
    }

    #[test]
    fn works_as_a_tracing_writer() {
        let tmp = tempfile::tempdir().unwrap();
        let file =
            crate::logfile::RotatingFile::open(crate::logfile::FileLogConfig::new(tmp.path()));
        let queue = LogQueue::new("file", file.unwrap()).unwrap();
        let waiter = queue.waiter();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(queue)
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("disk almost full");
            tracing::warn!("disk full");
        });
        assert!(waiter.flush(LONG));
        let text = std::fs::read_to_string(tmp.path().join("ss2.log")).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(
            text.lines().next().unwrap().ends_with("disk almost full"),
            "{text}"
        );
    }
}
