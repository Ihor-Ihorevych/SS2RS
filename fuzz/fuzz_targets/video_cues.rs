//! Fuzzes: ss2_video::{parse_cues, companion_path}
//!
//! The property is `ss2_fuzzkit::video_cues` (crates/ss2-fuzzkit/src/targets.rs); the seeds are in `fuzz/seeds/video_cues/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::video_cues(data));
