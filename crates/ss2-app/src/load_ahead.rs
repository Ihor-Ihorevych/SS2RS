//! Reading ahead, for the loading screen (T02-047): the entry (`app_entry.rs`) reads, unpacks and parses the models a
//! fight needs one step after another on the main thread, and the GPU upload is a small part of that. The reading and
//! parsing of a step needs no renderer, so a few worker threads do it for the steps that are still to come, and the main
//! thread finds it done: it uploads, and keeps its books, in the order of the steps as before.
//!
//! What a worker makes is a **pure function of the install's files** (a model with its textures, the models of an item,
//! the look of a projectile), put aside under the step it is for ([`Prepared`]). The step finds it through
//! [`taken`] where it would otherwise have made it itself ([`standalone`] and the like): a step that is not found there
//! (a worker had not got to it, or it panicked, or it was not planned) makes its own, exactly as it did before. So
//! nothing the game does depends on which thread was first, or on whether a worker was there at all; the order of
//! the entities, the random numbers and the files read are the same.
//!
//! The workers run the steps in the order they were asked for, and no further than [`WINDOW`] steps ahead of the one
//! the main thread is at, which bounds what waits in memory. A worker that panics leaves its step to the main thread.
//! The main thread never waits for a worker for longer than what is left of its frame ([`LoadAhead::take`]), and gives
//! the step up for itself after [`STALL`]. Dropping the [`LoadAhead`] (the entry was given up, or ended) tells the
//! workers to stop; each ends after the step it is in.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ss2_render_api::scene_data::TextureData;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, StandaloneModel, load_standalone_model};

use crate::viewmodel::WeaponFiles;

/// How many steps ahead of the main thread the workers may be: what waits in memory is the work of at most this many
/// steps.
const WINDOW: usize = 24;
/// The most workers: the machine's cores less two, and no more than this.
const MOST_WORKERS: usize = 6;
/// The environment variable that sets the number of workers (`0`: none, the entry does everything itself).
pub(crate) const WORKERS_ENV: &str = "SS2_LOAD_WORKERS";
/// How long the main thread waits for a step that a worker has begun, at the longest, before it does the step itself.
pub(crate) const STALL: Duration = Duration::from_secs(4);

/// A plan: what a step needs that can be made on a thread of its own, given the install. It puts its results into the
/// [`Prepared`] it is handed.
pub(crate) type Plan = Box<dyn FnOnce(&dyn Vfs, &mut Prepared) + Send>;

/// What the plan of one step made: values by what they are ([`Prepared::put`]) and by name.
#[derive(Default)]
pub(crate) struct Prepared {
    items: Vec<(&'static str, String, Box<dyn Any + Send>)>,
    hits: usize,
}

impl Prepared {
    /// Set `value` aside as the thing `tag` of `key`.
    pub(crate) fn put<T: Send + 'static>(&mut self, tag: &'static str, key: &str, value: T) {
        self.items.push((tag, key.to_owned(), Box::new(value)));
    }

    /// How many things are set aside.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    fn take<T: 'static>(&mut self, tag: &str, key: &str) -> Option<T> {
        let at = self
            .items
            .iter()
            .position(|(t, k, v)| *t == tag && k == key && v.is::<T>())?;
        let (_, _, value) = self.items.swap_remove(at);
        self.hits += 1;
        value.downcast::<T>().ok().map(|boxed| *boxed)
    }

    /// The pictures in what is set aside, for [`crate::late_steps`] to send to the graphics card before the step does.
    pub(crate) fn pictures(&self) -> Vec<&TextureData> {
        let mut out = Vec::new();
        for (_, _, value) in &self.items {
            if let Some(model) = value.downcast_ref::<StandaloneModel>() {
                out.extend(&model.textures);
            } else if let Some(files) = value.downcast_ref::<Option<WeaponFiles>>() {
                out.extend(files.iter().flat_map(WeaponFiles::textures));
            }
        }
        out
    }

    /// Run `step` with what is set aside here to be found by [`taken`] on this thread. What it did not take, and how
    /// many it took, is the answer.
    pub(crate) fn scope<R>(self, step: impl FnOnce() -> R) -> (R, Used) {
        struct Restore(Option<Prepared>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CURRENT.with(|c| *c.borrow_mut() = self.0.take());
            }
        }
        let before = CURRENT.with(|c| c.borrow_mut().replace(self));
        let guard = Restore(before);
        let answer = step();
        let mine = CURRENT.with(|c| c.borrow_mut().take());
        drop(guard);
        let used = mine.map_or_else(Used::default, |p| Used {
            hits: p.hits,
            left: p.items.len(),
        });
        (answer, used)
    }
}

/// What a step took of what was made for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Used {
    /// Things it found made.
    pub(crate) hits: usize,
    /// Things made that it did not ask for (a plan that guessed more than the step needed).
    pub(crate) left: usize,
}

thread_local! {
    /// What was made for the step this thread is running, if it is one that was read ahead.
    static CURRENT: RefCell<Option<Prepared>> = const { RefCell::new(None) };
}

/// What was made for the step that runs now: the thing `tag` of `key`, once. `None` when nothing was (the caller makes
/// it, as it always did).
pub(crate) fn taken<T: 'static>(tag: &'static str, key: &str) -> Option<T> {
    CURRENT.with(|c| c.borrow_mut().as_mut()?.take(tag, key))
}

/// `make()`, unless the plan of the running step made it already.
pub(crate) fn memo<T: Send + 'static>(tag: &'static str, key: &str, make: impl FnOnce() -> T) -> T {
    taken(tag, key).unwrap_or_else(make)
}

/// The name a file is kept under by plans and steps alike: the path as the archives know it (lower case, forward
/// slashes).
pub(crate) fn key_of(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

/// The model at `path` loaded on its own (`load_standalone_model`, default options), as a plan made it when one did.
///
/// # Errors
/// As `load_standalone_model`.
pub(crate) fn standalone(vfs: &dyn Vfs, path: &VfsPath) -> ss2_core::Result<StandaloneModel> {
    match taken::<StandaloneModel>("model", &key_of(path.as_str())) {
        Some(model) => Ok(model),
        None => load_standalone_model(vfs, path, &LoadOptions::default()),
    }
}

/// What a plan does to have [`standalone`] find the model at `path`: load it. A model that cannot be loaded is not
/// set aside, so that the step meets the same failure itself and says it in the log.
pub(crate) fn plan_standalone(vfs: &dyn Vfs, path: &str, out: &mut Prepared) {
    let key = key_of(path);
    if out.items.iter().any(|(t, k, _)| *t == "model" && *k == key) {
        return;
    }
    let Ok(path) = VfsPath::new(path) else {
        return;
    };
    if let Ok(model) = load_standalone_model(vfs, &path, &LoadOptions::default()) {
        out.put("model", &key, model);
    }
}

/// How many workers to start on this machine: its cores less two, from one (two cores or more) to [`MOST_WORKERS`]; a
/// phone, which has less memory to give and heat to keep, no more than two. `SS2_LOAD_WORKERS` overrides it.
pub(crate) fn worker_count() -> usize {
    if let Some(n) = std::env::var(WORKERS_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
    {
        return n.min(MOST_WORKERS);
    }
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let most = if cfg!(target_os = "android") {
        2
    } else {
        MOST_WORKERS
    };
    if cores < 2 {
        0
    } else {
        cores.saturating_sub(2).clamp(1, most)
    }
}

enum Slot {
    /// Not begun: the plan, to be run by the first worker that comes by.
    Waiting(Plan),
    Running,
    Done(Prepared),
    /// The plan panicked.
    Failed,
}

struct Inner {
    slots: BTreeMap<String, (usize, Slot)>,
    /// The keys not begun, in the order they were asked for.
    queue: VecDeque<String>,
    next: usize,
    /// The order of the latest step the main thread has taken.
    front: usize,
    closed: bool,
}

struct Shared {
    vfs: Arc<dyn Vfs>,
    inner: Mutex<Inner>,
    /// A worker has something to do, or the window moved, or the end.
    work: Condvar,
    /// A step has been finished.
    finished: Condvar,
    live: AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Worker threads reading ahead for the steps of an entry. Dropping it ends them.
pub(crate) struct LoadAhead {
    shared: Arc<Shared>,
}

/// What [`LoadAhead::take`] found.
pub(crate) enum Take {
    /// Nothing is planned for the step, or its plan had not begun (the main thread took it over), or it failed: the
    /// step makes everything itself.
    Nothing,
    /// A worker is still at it.
    Pending,
    /// What the plan made.
    Ready(Prepared),
}

impl LoadAhead {
    /// Start `workers` threads reading from `vfs`; `None` for none (or when no thread could be started).
    pub(crate) fn start(vfs: Arc<dyn Vfs>, workers: usize) -> Option<Self> {
        if workers == 0 {
            return None;
        }
        let shared = Arc::new(Shared {
            vfs,
            inner: Mutex::new(Inner {
                slots: BTreeMap::new(),
                queue: VecDeque::new(),
                next: 0,
                front: 0,
                closed: false,
            }),
            work: Condvar::new(),
            finished: Condvar::new(),
            live: AtomicUsize::new(0),
        });
        let mut started = 0;
        for n in 0..workers {
            let mine = Arc::clone(&shared);
            // Counted before it runs, so that the count is never low.
            shared.live.fetch_add(1, Ordering::SeqCst);
            let spawned = std::thread::Builder::new()
                .name(format!("load ahead {n}"))
                .spawn(move || work(&mine));
            if spawned.is_ok() {
                started += 1;
            } else {
                shared.live.fetch_sub(1, Ordering::SeqCst);
                break;
            }
        }
        if started == 0 {
            return None;
        }
        Some(Self { shared })
    }

    /// Ask for the step `key` to be read ahead, after the ones asked for before. One that is asked for twice is read
    /// once.
    pub(crate) fn submit(&self, key: String, plan: Plan) {
        let mut inner = self.shared.lock();
        if inner.closed || inner.slots.contains_key(&key) {
            return;
        }
        let order = inner.next;
        inner.next += 1;
        inner.queue.push_back(key.clone());
        inner.slots.insert(key, (order, Slot::Waiting(plan)));
        drop(inner);
        self.shared.work.notify_one();
    }

    /// The step `key`, for the main thread, which waits at most `wait` for a worker that is at it.
    pub(crate) fn take(&self, key: &str, wait: Duration) -> Take {
        let until = Instant::now() + wait;
        let mut inner = self.shared.lock();
        loop {
            let Some((order, slot)) = inner.slots.get_mut(key) else {
                return Take::Nothing;
            };
            let order = *order;
            match slot {
                Slot::Waiting(_) => {
                    // Nobody has begun it: the main thread does it, as it would have, and the others go on.
                    inner.slots.remove(key);
                    inner.queue.retain(|k| k != key);
                    Self::moved(&mut inner, order, &self.shared);
                    return Take::Nothing;
                }
                Slot::Failed => {
                    inner.slots.remove(key);
                    Self::moved(&mut inner, order, &self.shared);
                    return Take::Nothing;
                }
                Slot::Done(_) => {
                    let Some((_, Slot::Done(prepared))) = inner.slots.remove(key) else {
                        return Take::Nothing;
                    };
                    Self::moved(&mut inner, order, &self.shared);
                    return Take::Ready(prepared);
                }
                Slot::Running => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Take::Pending;
                    }
                    inner = self
                        .shared
                        .finished
                        .wait_timeout(inner, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }

    /// Give up the step `key`: the main thread does it, and what a worker makes of it meanwhile is thrown away.
    pub(crate) fn abandon(&self, key: &str) {
        let mut inner = self.shared.lock();
        if let Some((order, _)) = inner.slots.remove(key) {
            inner.queue.retain(|k| k != key);
            Self::moved(&mut inner, order, &self.shared);
        }
    }

    fn moved(inner: &mut Inner, order: usize, shared: &Shared) {
        if order > inner.front {
            inner.front = order;
            shared.work.notify_all();
        }
    }

    /// How many steps are asked for and not yet taken.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.shared.lock().slots.len()
    }

    /// Whether the step `key` is read (or failed).
    pub(crate) fn done(&self, key: &str) -> bool {
        let inner = self.shared.lock();
        inner
            .slots
            .get(key)
            .is_some_and(|(_, slot)| matches!(slot, Slot::Done(_) | Slot::Failed))
    }

    /// How many workers are still running.
    #[cfg(test)]
    pub(crate) fn live(&self) -> usize {
        self.shared.live.load(Ordering::SeqCst)
    }

    /// A handle to see the workers end after the drop.
    #[cfg(test)]
    pub(crate) fn counter(&self) -> Arc<dyn Fn() -> usize + Send + Sync> {
        let shared = Arc::clone(&self.shared);
        Arc::new(move || shared.live.load(Ordering::SeqCst))
    }
}

impl Drop for LoadAhead {
    fn drop(&mut self) {
        let mut inner = self.shared.lock();
        inner.closed = true;
        // The plans that were not begun are not wanted any more.
        inner.queue.clear();
        inner.slots.clear();
        drop(inner);
        self.shared.work.notify_all();
        self.shared.finished.notify_all();
    }
}

/// Ends a worker's count however it ends.
struct Alive<'a>(&'a AtomicUsize);

impl Drop for Alive<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A worker: take the next plan in the window, run it, put the result under its key.
fn work(shared: &Shared) {
    let _alive = Alive(&shared.live);
    loop {
        let (key, plan) = {
            let mut inner = shared.lock();
            loop {
                if inner.closed {
                    return;
                }
                let next = inner.queue.front().and_then(|k| {
                    inner
                        .slots
                        .get(k)
                        .map(|(order, _)| (k.clone(), *order <= inner.front + WINDOW))
                });
                match next {
                    Some((key, true)) => {
                        inner.queue.pop_front();
                        if let Some((_, slot)) = inner.slots.get_mut(&key)
                            && matches!(slot, Slot::Waiting(_))
                            && let Slot::Waiting(plan) = std::mem::replace(slot, Slot::Running)
                        {
                            break (key, plan);
                        }
                    }
                    // A key that is gone (taken by the main thread): the next.
                    None if !inner.queue.is_empty() => {
                        inner.queue.pop_front();
                    }
                    _ => {
                        inner = shared
                            .work
                            .wait(inner)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                }
            }
        };
        let vfs = Arc::clone(&shared.vfs);
        let made = catch_unwind(AssertUnwindSafe(move || {
            let mut prepared = Prepared::default();
            plan(vfs.as_ref(), &mut prepared);
            prepared
        }));
        let mut inner = shared.lock();
        if let Some((_, slot @ Slot::Running)) = inner.slots.get_mut(&key) {
            *slot = match made {
                Ok(prepared) => Slot::Done(prepared),
                Err(_) => {
                    tracing::warn!(step = %key, "reading ahead failed; the step reads for itself");
                    Slot::Failed
                }
            };
        }
        drop(inner);
        shared.finished.notify_all();
    }
}

#[cfg(test)]
#[path = "load_ahead_tests.rs"]
mod tests;
