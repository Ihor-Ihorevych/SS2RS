//! `ss2-import` — bring the player's own Serious Sam 2 install into the app's storage (roadmap T03-007).
//!
//! A phone has no folder to point the engine at: the install lives on a card or in another app's storage and can only be
//! read through the system's folder picker. So the app **copies** what the engine needs into its own `game-data` folder,
//! once, with a progress screen. This crate is the part that does not depend on the platform:
//!
//! - [`tree`]: the two sides of a copy as traits ([`SourceTree`], [`DestTree`]); [`fs`] implements them on plain folders,
//!   `ss2-android` implements the source on Android's document tree, [`fake`] on memory for tests;
//! - [`plan`]: find the install in the chosen folder (the folder that lists `All_PC_01.gro`, up to two levels down) and
//!   list the `.gro` archives, the loose language files and the data-only mods (T03-061), which are what the engine reads; the
//!   rest is named and left behind;
//! - [`zip_source`]: a ZIP file in the folder as such a tree, when the folder holds no install itself (T03-156);
//! - [`copy`]: the resume decision (a finished file of the same size is skipped), the chunked copy with progress, cancel,
//!   a second try per file, a free-space check, and whole-file-or-nothing writes (`name.part`, renamed when complete);
//! - [`job`]: all of it on a worker thread, polled once a frame;
//! - [`leftovers`]: after a finished and checked re-import, the files of the older copy that the new source does not have (T03-150), and
//!   [`patch`]: which patch a folder has, read from the names of its archives;
//! - [`backend`]: the platform's folder picker as a trait, and the PC test path (`SS2_IMPORT_FROM`);
//! - [`saf`]: how Android's Java helper's text answers are read (tested here, on a PC).
//!
//! The check that the copy is the expected game is the PC's own (`ss2_vfs::check_install`), run by the app on the result.
//! See `docs/ANDROID.md`.

pub mod backend;
pub mod copy;
pub mod error;
pub mod fake;
pub mod fs;
pub mod job;
pub mod leftovers;
pub mod patch;
pub mod plan;
pub mod progress;
pub mod saf;
pub mod tree;
pub mod zip_source;

#[cfg(test)]
mod mods_tests;

pub use backend::{Backend, PickState, Setup};
pub use error::ImportError;
pub use job::{ImportJob, JobState};
pub use progress::{Snapshot, format_bytes};
pub use tree::{DestTree, SourceEntry, SourceTree};
