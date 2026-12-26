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
            // The helper ends by itself; somebody has to take its exit code, or it stays in the process list.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(error) => {
            tracing::warn!("no program to open a link with: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
