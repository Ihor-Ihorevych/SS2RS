//! Fuzzes: ss2_vfs::{parse_preload, preload_path}
//!
//! The property is `ss2_fuzzkit::preload_list` (crates/ss2-fuzzkit/src/targets.rs); the seeds are in `fuzz/seeds/preload_list/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::preload_list(data));
