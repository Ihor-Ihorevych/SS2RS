//! Opening a web page in the player's own browser (T10-171): the system decides which program takes the address, so a Telegram
//! link opens in Telegram where that is installed.
//!
//! Only addresses the program itself knows are opened, never one that came from a file, a mod or another player: [`open_link`]
//! takes `https://` addresses of plain characters and hands them over as one argument, without a shell.

/// Whether `url` is an address [`open_link`] hands to the system: `https://` and only characters that no shell, on any system,
/// gives a meaning to.
pub fn is_plain_https(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-~+".contains(&b))
    })
}

/// Open `url` in the player's browser. `false` when the address is not a plain `https://` one or the system has nothing to open
/// it with; the caller then shows the address instead.
pub fn open_link(url: &str) -> bool {
    if !is_plain_https(url) {
        tracing::warn!("not opened, not a plain https address: {url}");
        return false;
    }
    let opened = open(url);
    if opened {
        tracing::info!("opened {url} outside the game");
    } else {
        tracing::warn!("the system could not open {url}");
    }
    opened
}

#[cfg(target_os = "android")]
fn open(url: &str) -> bool {
    crate::system_ui::system_ui().is_some_and(|ui| ui.open_link(url))
}

#[cfg(not(target_os = "android"))]
fn open(url: &str) -> bool {
    use std::process::{Command, Stdio};

    let (program, first): (std::path::PathBuf, &[&str]) = if cfg!(windows) {
        // By its full path: a file of the same name beside the game is not what is meant.
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let program = std::path::Path::new(&windows).join("System32\\rundll32.exe");
        (program, &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("/usr/bin/open".into(), &[])
    } else {
        ("xdg-open".into(), &[])
    };
    let child = Command::new(program)
        .args(first)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            // `xdg-open` and `open` start all the same where no browser is there, and say so with their exit code (T03-162): on a
            // Steam Deck in game mode, say. It may also be the browser itself that runs on, so the wait is short.
            let failed = !cfg!(windows) && failed_within(&mut child, FAILS_WITHIN);
            // The helper ends by itself; somebody has to take its exit code, or it stays in the process list.
            std::thread::spawn(move || child.wait());
            !failed
        }
        Err(error) => {
            tracing::warn!("no program to open a link with: {error}");
            false
        }
    }
}

/// How long the system's helper has to say that it found nothing to open a link with. The game stands still meanwhile.
#[cfg(not(target_os = "android"))]
const FAILS_WITHIN: std::time::Duration = std::time::Duration::from_millis(700);

/// Whether `child` ends within `time`, and with an error.
#[cfg(not(target_os = "android"))]
fn failed_within(child: &mut std::process::Child, time: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + time;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return !status.success(),
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_that_finds_no_browser_is_noticed_and_one_that_runs_on_is_not_waited_for() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let run = |windows: &str, other: &str| {
            let mut command = if cfg!(windows) {
                let mut command = Command::new("cmd");
                command.args(["/d", "/c", windows]);
                command
            } else {
                let mut command = Command::new("sh");
                command.args(["-c", other]);
                command
            };
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let long = Duration::from_secs(30);
        assert!(failed_within(&mut run("exit 3", "exit 3"), long));
        assert!(!failed_within(&mut run("exit 0", "exit 0"), long));
        let mut browser = run("ping -n 20 127.0.0.1", "exec sleep 20");
        let from = Instant::now();
        assert!(!failed_within(&mut browser, Duration::from_millis(50)));
        assert!(from.elapsed() < Duration::from_secs(10));
        browser.kill().unwrap();
        browser.wait().unwrap();
    }

    #[test]
    fn only_plain_https_addresses_are_opened() {
        for good in [
            "https://t.me/fd_rep",
            "https://github.com/Ihor-Ihorevych/SS2RS/releases/tag/v0.1.0",
        ] {
            assert!(is_plain_https(good), "{good}");
        }
        for bad in [
            "",
            "https://",
            "http://t.me/fd_rep",
            "file:///C:/Windows/System32/calc.exe",
            "calc.exe",
            "https://t.me/fd_rep & calc",
            "https://t.me/\"x",
            "https://t.me/%COMSPEC%",
            "https://t.me/a\nb",
        ] {
            assert!(!is_plain_https(bad), "{bad}");
        }
    }
}
