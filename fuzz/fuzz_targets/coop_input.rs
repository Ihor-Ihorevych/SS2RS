//! Fuzzes: ss2_game::coop::CoopHost
//!
//! The property is `ss2_fuzzkit::coop_input` (crates/ss2-fuzzkit/src/coop.rs); the seeds are in `fuzz/seeds/coop_input/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::coop_input(data));
