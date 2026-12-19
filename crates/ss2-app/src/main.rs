//! `ss2-app` — the desktop executable of the SS2RS client. The program itself is the `ss2_app` library (`lib.rs`).

use std::process::ExitCode;

fn main() -> ExitCode {
    ss2_app::run(std::env::args().skip(1))
}
