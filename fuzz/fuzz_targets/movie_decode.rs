//! Fuzzes: ss2_video::Movie
//!
//! The property is `ss2_fuzzkit::movie_decode` (crates/ss2-fuzzkit/src/targets.rs); the seeds are in `fuzz/seeds/movie_decode/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::movie_decode(data));
