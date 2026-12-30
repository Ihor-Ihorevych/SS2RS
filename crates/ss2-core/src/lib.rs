//! ss2-core — ids, errors, logging and time helpers shared by all crates (track T00)

pub mod cli;
pub mod console;
pub mod crash;
pub mod crew;
pub mod error;
pub mod hotreload;
pub mod input;
pub mod jobs;
pub mod logfile;
pub mod logging;
pub mod logqueue;
pub mod math;
pub mod replace;
pub mod settings;
pub mod text;
pub mod time;

pub use error::{Error, Result};

#[cfg(test)]
mod settings_persistence_tests;

#[cfg(test)]
mod settings_schema_tests;
