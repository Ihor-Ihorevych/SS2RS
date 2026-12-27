//! Fuzzes: ss2_ui::coop_addr::parse_address
//!
//! The property is `ss2_fuzzkit::address_text` (crates/ss2-fuzzkit/src/targets.rs); the seeds are in `fuzz/seeds/address_text/`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ss2_fuzzkit::address_text(data));
