//! `ss2-app` — the desktop executable of the SS2RS client. The program itself is the `ss2_app` library (`lib.rs`).

use std::process::ExitCode;

fn main() -> ExitCode {
    // A panic has been written to the crash report by the hook; the player is told after it, where the window can still be read.
    // T10-169: `args()` panics on a name that is not Unicode (a lone half of a pair in a file name); `args_os` never does.
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    let code = match std::panic::catch_unwind(|| ss2_app::run(args)) {
        Ok(code) => code,
        Err(_) => {
            ss2_app::report_crash();
            ExitCode::from(101)
        }
    };
    // T03-152: the log's own threads end with this one.
    ss2_app::finish_the_log();
    code
}
