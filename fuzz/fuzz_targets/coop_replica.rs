//! Fuzzes: ss2_game::coop::CoopReplica, NetEvent::decode
//!
//! The property is `ss2_fuzzkit::coop_replica` (crates/ss2-fuzzkit/src/coop.rs); the seeds are in `fuzz/seeds/coop_replica/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::coop_replica(data));
