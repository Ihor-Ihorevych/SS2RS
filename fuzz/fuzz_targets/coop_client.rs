//! Fuzzes: ss2_transport::ClientEndpoint
//!
//! The property is `ss2_fuzzkit::coop_client` (crates/ss2-fuzzkit/src/coop.rs); the seeds are in `fuzz/seeds/coop_client/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::coop_client(data));
