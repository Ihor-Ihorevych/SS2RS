//! A phone that runs short of memory (T03-138). Android closes the app that uses most when it has to, and tells every
//! app before: `winit` passes that on as `MemoryWarning`, the platform delivers it as [`LifecycleEvent::LowMemory`], and
//! the app gives back what it can do without. Everything given back comes by itself when it is needed again (it is read
//! from the install again, behind the loading screen or the menu that needs it), and nothing a save or a co-op game
//! depends on is touched.
//!
//! What was looked at and **is not given back**, and why (measured in a level with `SS2_VRAM=memory`, see
//! `docs/PERF_BUDGETS.md` section 5.13):
//! - the files' index of the install (`ss2-vfs`): it is the only thing lookups use, and it holds no file data;
//! - the decoded sounds: the game holds their ids, and a sound that is read again plays late;
//! - the models of enemies, items, doors and weapons: reading them again in play is the 20 to 100 ms hitch that
//!   [`crate::level_preload`] exists to avoid;
//! - the menus' pictures: the pause menu's own screens draw with them, and reading them again takes a second;
//! - the read-ahead threads and what they made, the level's textures on the CPU, the movie's frames: they are gone
//!   already when the loading screen or the movie ends;
//! - the free pages of the allocator: Rust's standard library has no call for it, and one needs `unsafe` or a new
//!   dependency.

use std::time::{Duration, Instant};

/// The least time between two answers to the warning: the system may repeat it, and each answer costs reading again.
pub(crate) const AT_MOST_EVERY: Duration = Duration::from_secs(10);

/// Whether an answer is due.
#[derive(Default)]
pub(crate) struct LowMemory {
    last: Option<Instant>,
    /// What the last answer gave back, for a test and for the log.
    pub(crate) given: Option<Given>,
}

impl LowMemory {
    /// `true` when the warning at `now` is to be answered, and then counts as answered.
    pub(crate) fn due(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < AT_MOST_EVERY)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// What one answer gave back, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Given {
    /// The pictures the loading screen keeps between levels (on the graphics card, which a phone shares with the rest).
    pub(crate) loading_pictures: u64,
}

impl Given {
    /// Everything together.
    pub(crate) fn total(&self) -> u64 {
        self.loading_pictures
    }
}

impl super::App {
    /// The system says memory is short: give back what can be done without, once in [`AT_MOST_EVERY`].
    pub(super) fn low_memory(&mut self) {
        if !self.low_memory.due(Instant::now()) {
            tracing::debug!("low memory: told again within {AT_MOST_EVERY:?}, not answered");
            return;
        }
        let mut given = Given::default();
        if let Some(renderer) = self.renderer.as_mut() {
            given.loading_pictures = self.loading_screen.give_back(renderer);
        }
        tracing::info!(
            bytes = given.total(),
            loading_pictures = given.loading_pictures,
            "low memory: gave back {:.2} MiB",
            given.total() as f64 / (1024.0 * 1024.0)
        );
        self.low_memory.given = Some(given);
    }
}

#[cfg(test)]
#[path = "low_memory_tests.rs"]
mod tests;
