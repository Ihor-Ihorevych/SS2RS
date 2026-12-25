//! A crew for a load (T02-048): the helper threads that read and decode a level's files with the thread that loads it.
//!
//! A load is a long run of steps that each add to what is there: the order of a scene's models, textures and entities
//! is the order the files were read in, and everything after it (the saves, the co-op game, the random numbers) counts
//! on that order. Most of the *time* goes into something else, though: unpacking and decoding files, which depends on
//! nothing but the file. [`in_order`] takes the two apart: `make` is that pure part and runs on any thread, `take` is
//! the rest and runs on the loading thread, item after item, in the order of the list. So what a load makes is the same
//! with any number of helpers, and with none.
//!
//! Who loads says how many helpers there are, for everything it calls ([`Crew::scope`], which the thread remembers, as
//! a logger or a thread pool is remembered elsewhere): the readers deep inside need no parameter for it, and code that
//! is called outside a load, a tool's or a test's, works alone as it always did. A helper has no helpers of its own, so
//! a list inside a list starts no second set of threads.
//!
//! The helpers live as long as the list they help with, and may borrow what the loading thread borrows. The loading
//! thread works too: it makes an item nobody has begun rather than wait. An item that **panics** on a helper is made
//! again by the loading thread in its turn, so that a file that brings a load down does it where and how it did before.
//! A load that is **given up** ([`Crew::give_up`]) begins no further item: every thread ends after the one it is in, and
//! the load ends there ([`Crew::run`] returns). It does so by unwinding, without a panic's message: a step that went on
//! with half of its list would have to be ready for the missing half, everywhere.
//!
//! [`both`] is for two long steps that have nothing to do with each other.
//!
//! [`once`] is for a file that many steps of a load read: it is read once for the load and forgotten with it.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

/// Items whose results the caller keeps whole: helpers may run ahead of the loading thread as far as the list goes, for
/// what waits is what the load holds in the end anyway.
pub const KEPT: usize = usize::MAX;

/// How many helpers a load has, whether anybody still wants it, and what its steps share. A clone is the same crew.
#[derive(Clone, Default)]
pub struct Crew {
    helpers: usize,
    given_up: Arc<AtomicBool>,
    shared: Arc<Mutex<BTreeMap<(&'static str, String), Shared>>>,
}

/// A thing [`once`] makes: empty until somebody has.
type Shared = Arc<OnceLock<Arc<dyn Any + Send + Sync>>>;

thread_local! {
    /// The crew of the load this thread is running.
    static CREW: RefCell<Option<Crew>> = const { RefCell::new(None) };
}

impl Crew {
    /// A crew of `helpers` threads beside the loading one (0: it works alone). No thread is started here.
    #[must_use]
    pub fn new(helpers: usize) -> Self {
        Self {
            helpers,
            ..Self::default()
        }
    }

    /// The same crew for one of its threads, which has no helpers of its own.
    fn alone(&self) -> Self {
        Self {
            helpers: 0,
            ..self.clone()
        }
    }

    /// Nobody wants the load any more: it ends at the next item of a list, or where a step asks
    /// ([`stop_if_given_up`]).
    pub fn give_up(&self) {
        self.given_up.store(true, Ordering::Relaxed);
    }

    /// Run `load` with this crew, to its end or until it is given up; what [`once`] kept for it goes then.
    ///
    /// # Errors
    /// [`GivenUp`] when it was, before its end.
    ///
    /// # Panics
    /// When `load` does.
    pub fn run<R>(&self, load: impl FnOnce() -> R) -> Result<R, GivenUp> {
        let result = catch_unwind(AssertUnwindSafe(|| self.scope(load)));
        let shared =
            std::mem::take(&mut *self.shared.lock().unwrap_or_else(PoisonError::into_inner));
        drop(shared);
        result.or_else(|panic| {
            if panic.is::<GivenUp>() {
                return Err(GivenUp);
            }
            resume_unwind(panic)
        })
    }

    /// Run `load` with this crew: what it calls on this thread finds it. For a load nobody gives up; [`Self::run`] is
    /// for the others.
    pub fn scope<R>(&self, load: impl FnOnce() -> R) -> R {
        struct Restore(Option<Crew>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CREW.with(|c| *c.borrow_mut() = self.0.take());
            }
        }
        let _restore = Restore(CREW.with(|c| c.borrow_mut().replace(self.clone())));
        load()
    }

    /// The crew of the load this thread runs; one without helpers outside a load.
    fn current() -> Self {
        CREW.with(|c| c.borrow().clone()).unwrap_or_default()
    }
}

/// Whether the load this thread is running has helpers: a list that is only read to have its files ready for the steps
/// that follow is worth reading then, and work done twice when not.
#[must_use]
pub fn has_helpers() -> bool {
    CREW.with(|c| c.borrow().as_ref().is_some_and(|crew| crew.helpers > 0))
}

/// The load ended because nobody wants it any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GivenUp;

/// End the load this thread is running if it was given up; for the way between two long steps. Outside a load it does
/// nothing.
pub fn stop_if_given_up() {
    let given_up = CREW.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|crew| crew.given_up.load(Ordering::Relaxed))
    });
    if given_up {
        resume_unwind(Box::new(GivenUp));
    }
}

/// The thing `what` of `key` (a file's path, say) for the load this thread runs, made by the first who asks; whoever
/// asks meanwhile waits for it. It is kept until the load is over, so this is for what the level holds anyway, or for
/// what is small. Outside a load `make` runs every time.
///
/// `make` must depend on nothing but `key` and what no thread changes meanwhile, and must not ask for the same thing.
pub fn once<T: Send + Sync + 'static>(
    what: &'static str,
    key: &str,
    make: impl FnOnce() -> T,
) -> Arc<T> {
    let Some(crew) = CREW.with(|c| c.borrow().clone()) else {
        return Arc::new(make());
    };
    let place = {
        let mut shared = crew.shared.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(shared.entry((what, key.to_owned())).or_default())
    };
    let mut make = Some(make);
    let kept = place.get_or_init(|| match make.take() {
        Some(make) => Arc::new(make()),
        None => Arc::new(()),
    });
    match Arc::clone(kept).downcast::<T>() {
        Ok(thing) => thing,
        // Two kinds of thing under one name: a mistake in the program, which costs time and no more.
        Err(_) => match make {
            Some(make) => Arc::new(make()),
            None => unreachable!("what was just made is of the type it was made of"),
        },
    }
}

/// `(aside(), here())`, for two things that have nothing to do with each other: `here` runs on this thread, with what is
/// left of the crew, while a helper does `aside`. Without helpers `aside` comes first.
///
/// # Panics
/// When either does.
pub fn both<A: Send, B>(aside: impl FnOnce() -> A + Send, here: impl FnOnce() -> B) -> (A, B) {
    let crew = Crew::current();
    let Some(rest) = crew.helpers.checked_sub(1) else {
        let first = aside();
        return (first, here());
    };
    let alone = crew.alone();
    let waiting = Mutex::new(Some(aside));
    let run = || {
        let aside = waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        aside.map(|aside| alone.scope(aside))
    };
    std::thread::scope(|scope| {
        let started = std::thread::Builder::new()
            .name("load helper".to_owned())
            .spawn_scoped(scope, run);
        let rest = Crew {
            helpers: rest,
            ..crew
        };
        let second = rest.scope(here);
        let first = match started.map(|helper| helper.join()) {
            Ok(Ok(made)) => made,
            Ok(Err(panic)) => resume_unwind(panic),
            // The system had no thread for it.
            Err(_) => run(),
        };
        (first.expect("run once"), second)
    })
}

/// `for item in items { take(item, make(item)) }`, the `make`s shared out among the crew of the load this thread runs.
///
/// `make` must depend on nothing but its item and what no thread changes meanwhile. `take` is called on this thread, in
/// the order of `items`. No more than `window` results (at least one) wait to be taken at any time, which bounds the
/// memory of a list whose results are used up as they are taken; [`KEPT`] is for the others.
///
/// A load that was given up ends in the list: the rest of the items are not taken.
///
/// # Panics
/// When `take` does, or `make` on this thread.
pub fn in_order<K: Sync, T: Send>(
    items: &[K],
    window: usize,
    make: impl Fn(&K) -> T + Sync,
    mut take: impl FnMut(&K, T),
) {
    let crew = Crew::current();
    let helpers = crew.helpers.min(items.len().saturating_sub(1));
    if helpers == 0 {
        for item in items {
            stop_if_given_up();
            take(item, make(item));
        }
        return;
    }
    let board = Board {
        inner: Mutex::new(Inner {
            slots: items.iter().map(|_| Slot::Waiting).collect(),
            next: 0,
            front: 0,
            closed: false,
        }),
        window: window.max(1),
        given_up: &crew.given_up,
        work: Condvar::new(),
        finished: Condvar::new(),
    };
    let alone = crew.alone();
    std::thread::scope(|scope| {
        // However this ends, a panic included, the helpers are let go before the scope waits for them.
        let _close = Close(&board);
        for n in 0..helpers {
            let (board, make, alone) = (&board, &make, &alone);
            let started = std::thread::Builder::new()
                .name(format!("load helper {n}"))
                .spawn_scoped(scope, move || {
                    alone.scope(|| {
                        while let Some(at) = board.wait_for_work() {
                            board.run(at, || make(&items[at]));
                        }
                    });
                });
            if started.is_err() {
                break;
            }
        }
        for (at, item) in items.iter().enumerate() {
            let made = loop {
                stop_if_given_up();
                match board.next_for_loader(at) {
                    Next::Take(made) => break made,
                    Next::MakeAgain => break alone.scope(|| make(item)),
                    Next::Help(other) => {
                        alone.scope(|| board.run(other, || make(&items[other])));
                    }
                }
            };
            take(item, made);
        }
    });
}

enum Slot<T> {
    /// Nobody has begun it.
    Waiting,
    Running,
    Done(T),
    /// It panicked on whoever began it.
    Failed,
    Taken,
}

/// What the loading thread does next.
enum Next<T> {
    /// The item it wants is made.
    Take(T),
    /// The item it wants panicked: it makes it itself.
    MakeAgain,
    /// The item it wants is not begun, or somebody is at it: it makes this one.
    Help(usize),
}

struct Inner<T> {
    slots: Vec<Slot<T>>,
    /// The first item nobody has begun: they are begun in order.
    next: usize,
    /// The item the loading thread wants.
    front: usize,
    closed: bool,
}

struct Board<'a, T> {
    inner: Mutex<Inner<T>>,
    window: usize,
    given_up: &'a AtomicBool,
    /// The window moved, or the end.
    work: Condvar,
    /// An item has been made.
    finished: Condvar,
}

impl<T> Board<'_, T> {
    fn lock(&self) -> MutexGuard<'_, Inner<T>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begin the next item, if the window lets anybody.
    fn begin(&self, inner: &mut Inner<T>) -> Option<usize> {
        let at = inner.next;
        if at >= inner.slots.len() || at - inner.front >= self.window {
            return None;
        }
        inner.next += 1;
        inner.slots[at] = Slot::Running;
        Some(at)
    }

    /// The next item for a helper; `None` when there will be none.
    fn wait_for_work(&self) -> Option<usize> {
        let mut inner = self.lock();
        loop {
            if inner.closed || self.given_up.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(at) = self.begin(&mut inner) {
                return Some(at);
            }
            if inner.next >= inner.slots.len() {
                return None;
            }
            inner = self
                .work
                .wait(inner)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// What to do about the item `at`, which the loading thread wants. It waits only while others are at everything the
    /// window lets them begin.
    fn next_for_loader(&self, at: usize) -> Next<T> {
        let mut inner = self.lock();
        if inner.front != at {
            inner.front = at;
            self.work.notify_all();
        }
        loop {
            match std::mem::replace(&mut inner.slots[at], Slot::Taken) {
                Slot::Done(made) => return Next::Take(made),
                Slot::Failed => return Next::MakeAgain,
                other => inner.slots[at] = other,
            }
            if let Some(other) = self.begin(&mut inner) {
                return Next::Help(other);
            }
            inner = self
                .finished
                .wait(inner)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn run(&self, at: usize, make: impl FnOnce() -> T) {
        let made = catch_unwind(AssertUnwindSafe(make)).map_or(Slot::Failed, Slot::Done);
        self.lock().slots[at] = made;
        self.finished.notify_all();
    }
}

struct Close<'a, 'b, T>(&'a Board<'b, T>);

impl<T> Drop for Close<'_, '_, T> {
    fn drop(&mut self) {
        self.0.lock().closed = true;
        self.0.work.notify_all();
    }
}

#[cfg(test)]
#[path = "crew_tests.rs"]
mod tests;
