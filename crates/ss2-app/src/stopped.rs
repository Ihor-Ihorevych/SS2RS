//! The game is ended from outside its window (T03-174): its terminal is closed, Ctrl+C, `kill`.
//! It was gone at once, and with it where the player stood. It ends now as when its window is closed, which saves that.
//!
//! A program that was started to outlive its terminal (`nohup`) has these signals turned off already, and keeps them so.
//!
//! **Left as it is:** on Windows a closed console ends the program the moment it hears of it, whatever it would still do; only Ctrl+C waits.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The longest the game gets for ending by itself: who pressed Ctrl+C on a program that hangs wants it gone.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Set `asked` when the system asks the program to end.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) fn listen(asked: Arc<AtomicBool>) {
    let end = move || {
        asked.store(true, std::sync::atomic::Ordering::Relaxed);
        // This is a thread of its own: the process ends under it, unless something holds it up.
        std::thread::sleep(PATIENCE);
        std::process::exit(130);
    };
    if let Err(e) = ctrlc::try_set_handler(end) {
        tracing::debug!(error = %e, "a signal ends the game without a save");
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn listen(_asked: Arc<AtomicBool>) {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    /// The program the test below ends: a process has one handler, and the server's test has this one's.
    #[test]
    #[ignore = "started by a_signal_asks_the_game_to_end"]
    fn waits_to_be_stopped() {
        let asked = Arc::new(AtomicBool::new(false));
        listen(asked.clone());
        println!("\nready");
        let from = Instant::now();
        while !asked.load(Ordering::Relaxed) {
            assert!(from.elapsed() < Duration::from_secs(20), "never asked");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_signal_asks_the_game_to_end() {
        for signal in ["-TERM", "-HUP", "-INT"] {
            let mut game = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "--nocapture"])
                .arg("stopped::tests::waits_to_be_stopped")
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut lines = BufReader::new(game.stdout.take().unwrap()).lines();
            assert!(lines.any(|line| line.unwrap() == "ready"));
            let sent = Command::new("kill")
                .args([signal, &game.id().to_string()])
                .status();
            assert!(sent.unwrap().success());
            // What it still says is read, or it would end on a closed pipe.
            lines.for_each(drop);
            let ended = game.wait().unwrap();
            assert!(ended.success(), "{signal} ended it at once: {ended}");
        }
    }
}
