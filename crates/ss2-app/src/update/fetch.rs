//! Getting pages and files over https with the programs every supported system has: `curl` (part of Windows since 2018, of macOS, and of
//! nearly every Linux) and `tar` to unpack. The project so needs no TLS library of its own, and the system's certificates and
//! proxies count. Android, which has no `curl` for apps, answers [`redirect`] through the registered `SystemUi`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The most an archive may weigh, in bytes; they have some 20 MB.
const LARGEST: u64 = 300_000_000;
/// The most `SHA256SUMS` may weigh.
const LARGEST_TEXT: u64 = 64 * 1024;

/// A program of the system: on Windows by its full path, so that a file of the same name in the game's folder is never started.
fn of_the_system(name: &str) -> PathBuf {
    if cfg!(windows) {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        Path::new(&windows)
            .join("System32")
            .join(format!("{name}.exe"))
    } else {
        name.into()
    }
}

/// `program`, silent: nothing to type into it, and no window of its own on Windows.
pub(super) fn quiet(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What `command` printed, or what it said about its failure.
fn answer(mut command: Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.output().map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(format!("{name}: {} ({})", said.trim(), out.status))
}

/// `curl` for one address: https only, also after a redirect, and no `.curlrc` of the player's that could change that.
fn curl(url: &str, most: u64) -> Command {
    let mut command = quiet(&of_the_system("curl"));
    command
        .args(["--disable", "--silent", "--show-error", "--fail"])
        .args(["--proto", "=https", "--proto-redir", "=https", "--tlsv1.2"])
        .args(["--connect-timeout", "15"])
        // A connection that has died: less than 1 KB a second for a minute.
        .args(["--speed-limit", "1000", "--speed-time", "60"])
        .args(["--max-filesize", &most.to_string()])
        .args(["--user-agent", concat!("SS2RS/", env!("CARGO_PKG_VERSION"))])
        .args(["--url", url]);
    command
}

/// The address `url` leads to, without going there; empty when it leads nowhere.
pub(super) fn redirect(url: &str) -> Result<String, String> {
    if cfg!(target_os = "android") {
        return ss2_platform::system_ui::system_ui()
            .and_then(|ui| ui.redirect_of(url))
            .ok_or_else(|| "the phone gave no answer".to_owned());
    }
    let mut command = curl(url, LARGEST_TEXT);
    command.args(["--head", "--max-time", "30"]);
    command.args(["--output", if cfg!(windows) { "NUL" } else { "/dev/null" }]);
    command.args(["--write-out", "%{redirect_url}"]);
    answer(command)
}

/// A small text file.
pub(super) fn text(url: &str) -> Result<String, String> {
    let mut command = curl(url, LARGEST_TEXT);
    command.args(["--location", "--max-time", "60"]);
    answer(command)
}

/// Write what is at `url` to the file `to`.
pub(super) fn file(url: &str, to: &Path) -> Result<(), String> {
    let mut command = curl(url, LARGEST);
    command.args(["--location", "--max-time", "3600", "--output"]);
    command.arg(to);
    answer(command).map(drop)
}

/// Unpack a `.zip` (Windows' own `tar` reads them) or a `.tar.gz` into `into`.
pub(super) fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    let mut command = quiet(&of_the_system("tar"));
    command.arg("-xf").arg(archive).arg("-C").arg(into);
    answer(command).map(drop)
}
