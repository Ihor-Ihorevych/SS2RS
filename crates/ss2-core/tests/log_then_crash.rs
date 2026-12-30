//! The log is written by threads of their own (T03-152): a crash report still has the last lines. In its own process: the
//! subscriber and the panic hook are global.

use ss2_core::crash::{CrashConfig, install_panic_hook};
use ss2_core::logfile::FileLogConfig;

#[test]
fn a_crash_report_has_the_line_logged_just_before_it() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = FileLogConfig::new(tmp.path());
    assert!(ss2_core::logging::init_logging_with_file("info", cfg).unwrap());
    let mut crash = CrashConfig::new(tmp.path().join("crashes"), "9.9.9-test");
    crash.log_file = Some(tmp.path().join("ss2.log"));
    install_panic_hook(crash);

    for line in 0..2000 {
        tracing::info!(line, "before");
    }
    tracing::info!("the very last line");
    assert!(std::panic::catch_unwind(|| panic!("deliberate test panic")).is_err());

    let report = std::fs::read_dir(tmp.path().join("crashes"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let text = std::fs::read_to_string(report.path()).unwrap();
    assert!(text.trim_end().ends_with("the very last line"), "{text}");
}
