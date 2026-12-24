//! `ss2-app` — the desktop executable of the SS2RS client. The program itself is the `ss2_app` library (`lib.rs`).

use std::process::ExitCode;

fn main() -> ExitCode {
    // A panic has been written to the crash report by the hook; the player is told after it, where the window can still be read.
    match std::panic::catch_unwind(|| ss2_app::run(std::env::args().skip(1))) {
        Ok(code) => code,
        Err(_) => {
            ss2_app::report_crash();
            ExitCode::from(101)
        }
    }
}
