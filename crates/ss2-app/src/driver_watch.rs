//! A phone whose graphics driver brings the game down gets OpenGL (T03-167).
//!
//! A driver that crashes takes the process with it: nothing can be caught, and the next start would do the same. So a small
//! file says whether the game is in front of the player; it is taken back when the player leaves it, when it ends and when it
//! stops with an error of its own. A start that finds it set knows that the game died in use. After [`DEATHS`] of those with no
//! [`HEALTHY_SECONDS`] of play between them, the renderer is made with OpenGL until the next version of the game.
//!
//! Where the system keeps a record of how an app ended (Android 11 and newer) only a crash counts, not a phone that ran short
//! of memory ([`note_end`]). When the game dies with OpenGL as often, the usual choice has its turn again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::report::{EndKind, LastEnd};

/// Deaths in use, one after another, that make the next start one with OpenGL.
const DEATHS: u32 = 2;

/// Seconds of play after which the driver is taken as sound.
const HEALTHY_SECONDS: f32 = 60.0;

/// The file's name.
const FILE: &str = "graphics-start";

const UNKNOWN: u8 = 0;
const CRASHED: u8 = 1;
const OTHER_END: u8 = 2;

/// What the system said of the last run's end.
static LAST_END: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Take the system's word for how the last run ended: the answer [`LastEnd::parse`] reads, empty when it keeps no record. Call it
/// before [`crate::run`].
pub fn note_end(answer: &str) {
    LAST_END.store(end_of(answer), Ordering::Relaxed);
}

fn end_of(answer: &str) -> u8 {
    if answer.trim().is_empty() {
        UNKNOWN
    } else if LastEnd::parse(answer).is_some_and(|e| e.kind == EndKind::Crash) {
        CRASHED
    } else {
        OTHER_END
    }
}

/// The watch of one run. Off (the default) it does nothing.
#[derive(Debug, Default)]
pub(crate) struct DriverWatch {
    /// `None` when off, and once the run has proved sound.
    file: Option<PathBuf>,
    deaths: u32,
    in_use: bool,
    played: f32,
}

impl DriverWatch {
    /// The watch kept in `folder`, for this start.
    pub(crate) fn begin(folder: &Path) -> Self {
        Self::begin_after(folder, LAST_END.load(Ordering::Relaxed))
    }

    fn begin_after(folder: &Path, end: u8) -> Self {
        let file = folder.join(FILE);
        let (mut deaths, died) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| read(&text))
            .unwrap_or_default();
        if died && end != OTHER_END {
            deaths += 1;
        }
        // As often with OpenGL: it was not the driver, or that one is no better.
        if deaths >= 2 * DEATHS {
            deaths = 0;
        }
        let watch = Self {
            file: Some(file),
            deaths,
            in_use: false,
            played: 0.0,
        };
        watch.write();
        watch
    }

    /// Whether this start is to use OpenGL.
    pub(crate) fn wants_opengl(&self) -> bool {
        self.deaths >= DEATHS
    }

    /// The game is in front of the player from now on, or is not.
    pub(crate) fn set_in_use(&mut self, on: bool) {
        if self.in_use != on {
            self.in_use = on;
            self.write();
        }
    }

    /// `seconds` of a level were played.
    pub(crate) fn played(&mut self, seconds: f32) {
        if self.file.is_none() {
            return;
        }
        self.played += seconds;
        if self.played >= HEALTHY_SECONDS {
            // OpenGL that works is kept for the next starts.
            self.deaths = if self.wants_opengl() { DEATHS } else { 0 };
            self.in_use = false;
            self.write();
            self.file = None;
        }
    }

    /// The renderer could not be made: an error that is told, and no reason to stay with OpenGL.
    pub(crate) fn gave_up(&mut self) {
        self.deaths = 0;
        self.in_use = false;
        self.write();
    }

    fn write(&self) {
        let Some(file) = &self.file else {
            return;
        };
        let done = if self.deaths == 0 && !self.in_use {
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            let text = format!(
                "{} {} {}\n",
                env!("CARGO_PKG_VERSION"),
                self.deaths,
                u8::from(self.in_use)
            );
            file.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(file, text))
        };
        if let Err(e) = done {
            tracing::debug!("the note about the graphics driver could not be kept: {e}");
        }
    }
}

impl Drop for DriverWatch {
    /// An end of the run that is none of the driver's, a panic of ours included.
    fn drop(&mut self) {
        self.set_in_use(false);
    }
}

/// The deaths and whether the game was in use, when this version wrote `text`.
fn read(text: &str) -> Option<(u32, bool)> {
    let mut words = text.split_whitespace();
    if words.next()? != env!("CARGO_PKG_VERSION") {
        return None;
    }
    Some((words.next()?.parse().ok()?, words.next()? == "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run that dies in use: nothing is dropped.
    fn dies(folder: &Path, end: u8) -> bool {
        let mut watch = DriverWatch::begin_after(folder, end);
        let opengl = watch.wants_opengl();
        watch.set_in_use(true);
        std::mem::forget(watch);
        opengl
    }

    #[test]
    fn two_deaths_in_use_give_opengl_and_two_more_take_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let tries: Vec<bool> = (0..7).map(|_| dies(dir.path(), UNKNOWN)).collect();
        assert_eq!(tries, [false, false, true, true, false, false, true]);
    }

    #[test]
    fn leaving_ending_and_an_error_are_no_deaths() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..4 {
            // To the background, and ended there.
            let mut watch = DriverWatch::begin_after(dir.path(), UNKNOWN);
            watch.set_in_use(true);
            watch.set_in_use(false);
            std::mem::forget(watch);
            // Closed in use.
            let mut watch = DriverWatch::begin_after(dir.path(), UNKNOWN);
            watch.set_in_use(true);
            drop(watch);
        }
        assert!(!DriverWatch::begin_after(dir.path(), UNKNOWN).wants_opengl());
        assert!(!dir.path().join(FILE).exists(), "nothing is left of it");

        dies(dir.path(), UNKNOWN);
        assert!(!dies(dir.path(), UNKNOWN));
        let mut watch = DriverWatch::begin_after(dir.path(), UNKNOWN);
        assert!(watch.wants_opengl());
        watch.gave_up();
        drop(watch);
        assert!(!DriverWatch::begin_after(dir.path(), UNKNOWN).wants_opengl());
    }

    #[test]
    fn only_a_crash_counts_where_the_system_keeps_a_record() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..5 {
            assert!(!dies(dir.path(), OTHER_END));
        }
        dies(dir.path(), CRASHED);
        assert!(dies(dir.path(), CRASHED));
        assert_eq!(end_of(""), UNKNOWN);
        // `ApplicationExitInfo`: 5 is a crash in native code, 3 is low memory, 10 is the player's own doing; 100 is in front.
        assert_eq!(end_of("5\t100\t1\tcrash (status 11)"), CRASHED);
        assert_eq!(end_of("3\t100\t1\t (status 9)"), OTHER_END);
        assert_eq!(end_of("10\t100\t1\t (status 0)"), OTHER_END);
    }

    #[test]
    fn a_minute_of_play_clears_the_driver_and_keeps_an_opengl_that_works() {
        let dir = tempfile::tempdir().unwrap();
        let plays = |folder: &Path| {
            let mut watch = DriverWatch::begin_after(folder, UNKNOWN);
            watch.set_in_use(true);
            for _ in 0..61 {
                watch.played(1.0);
            }
            // Whatever ends it later is not counted.
            watch.set_in_use(false);
            watch.set_in_use(true);
            std::mem::forget(watch);
        };
        dies(dir.path(), UNKNOWN);
        plays(dir.path());
        assert!(!dir.path().join(FILE).exists());
        dies(dir.path(), UNKNOWN);
        dies(dir.path(), UNKNOWN);
        plays(dir.path());
        plays(dir.path());
        assert!(DriverWatch::begin_after(dir.path(), UNKNOWN).wants_opengl());
        // Another version looks for itself.
        std::fs::write(dir.path().join(FILE), "0.0.1 2 1\n").unwrap();
        assert!(!DriverWatch::begin_after(dir.path(), UNKNOWN).wants_opengl());
        // And a file that says nothing is none.
        std::fs::write(dir.path().join(FILE), "\u{0}").unwrap();
        assert!(!DriverWatch::begin_after(dir.path(), UNKNOWN).wants_opengl());
    }

    #[test]
    fn a_watch_that_is_off_writes_nothing() {
        let mut watch = DriverWatch::default();
        watch.set_in_use(true);
        watch.played(100.0);
        watch.gave_up();
        assert!(!watch.wants_opengl());
    }
}
