//! The list of output devices the options screen offers, asked of the system without stopping the screen (T06-091).
//!
//! Asking the audio host for its devices can take from a few milliseconds to several hundred, and it was done on the UI thread every
//! time the options screen was opened or rebuilt. Now the first ask is made as before (there is nothing to show without it), and
//! after that the list is kept for [`MAX_AGE`]; an older one is refreshed on a thread of its own while the caller waits for it for
//! at most [`WAIT`] (a fast system answers in time, a slow one gets its answer the next time).

use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a list is shown as it is before the system is asked again.
pub(crate) const MAX_AGE: Duration = Duration::from_secs(3);
/// How long a caller waits for a refresh before it takes the old list.
pub(crate) const WAIT: Duration = Duration::from_millis(30);

type Lister = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

#[derive(Default)]
struct State {
    /// The last list and when it was taken; `None` before the first ask.
    names: Option<(Vec<String>, Instant)>,
    /// A thread is asking the system.
    refreshing: bool,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

/// The device list of an engine.
pub(crate) struct DeviceList {
    lister: Lister,
    state: Arc<Mutex<State>>,
    max_age: Duration,
    wait: Duration,
}

impl DeviceList {
    /// A list that asks `lister`.
    pub(crate) fn new(lister: Lister) -> Self {
        Self::with_times(lister, MAX_AGE, WAIT)
    }

    fn with_times(lister: Lister, max_age: Duration, wait: Duration) -> Self {
        Self {
            lister,
            state: Arc::new(Mutex::new(State::default())),
            max_age,
            wait,
        }
    }

    /// The devices that can be chosen: the system's answer of the last few seconds.
    pub(crate) fn get(&self) -> Vec<String> {
        let kept = {
            let mut state = lock(&self.state);
            let fresh = state
                .names
                .as_ref()
                .map(|(names, at)| (names.clone(), at.elapsed()));
            match fresh {
                Some((names, age)) if age < self.max_age => return names,
                Some((names, _)) if !state.refreshing => {
                    state.refreshing = true;
                    Some(names)
                }
                Some((names, _)) => return names,
                None => None,
            }
        };
        let Some(old) = kept else {
            // The first ask: nothing to show before it.
            let names = (self.lister)();
            lock(&self.state).names = Some((names.clone(), Instant::now()));
            return names;
        };
        let (tx, rx) = mpsc::channel();
        let (lister, state) = (Arc::clone(&self.lister), Arc::clone(&self.state));
        let started = std::thread::Builder::new()
            .name("ss2-audio-devices".to_owned())
            .spawn(move || {
                let names = lister();
                {
                    let mut state = lock(&state);
                    state.names = Some((names.clone(), Instant::now()));
                    state.refreshing = false;
                }
                let _ = tx.send(names);
            });
        match started {
            Ok(_) => rx.recv_timeout(self.wait).unwrap_or(old),
            Err(_) => {
                lock(&self.state).refreshing = false;
                old
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counting(delay: Duration) -> (Lister, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let for_lister = Arc::clone(&calls);
        let lister: Lister = Arc::new(move || {
            std::thread::sleep(delay);
            let n = for_lister.fetch_add(1, Ordering::SeqCst) + 1;
            vec![format!("list {n}")]
        });
        (lister, calls)
    }

    #[test]
    fn the_system_is_asked_once_for_the_screens_that_follow_each_other() {
        let (lister, calls) = counting(Duration::ZERO);
        let list = DeviceList::new(lister);
        for _ in 0..5 {
            assert_eq!(list.get(), ["list 1"]);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_old_list_is_asked_for_again_and_a_fast_answer_is_the_one_given() {
        let (lister, calls) = counting(Duration::ZERO);
        let list =
            DeviceList::with_times(lister, Duration::from_millis(10), Duration::from_secs(5));
        assert_eq!(list.get(), ["list 1"]);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(
            list.get(),
            ["list 2"],
            "a device plugged in meanwhile shows"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_slow_system_does_not_hold_the_caller_it_is_answered_the_next_time() {
        let (lister, calls) = counting(Duration::from_millis(300));
        let list =
            DeviceList::with_times(lister, Duration::from_millis(10), Duration::from_millis(5));
        assert_eq!(list.get(), ["list 1"]);
        std::thread::sleep(Duration::from_millis(30));
        let asked = Instant::now();
        assert_eq!(list.get(), ["list 1"], "the old list at once");
        assert!(
            asked.elapsed() < Duration::from_millis(200),
            "{:?}",
            asked.elapsed()
        );
        // Asking again meanwhile does not start another thread.
        assert_eq!(list.get(), ["list 1"]);
        let end = Instant::now() + Duration::from_secs(5);
        while list.get() != ["list 2"] {
            assert!(Instant::now() < end, "never refreshed");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "one refresh, not one per ask"
        );
    }
}
