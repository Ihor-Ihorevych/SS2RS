//! The system clipboard (T10-035, RFC 0003 amendment 1): [`SystemClipboard`] reads the text a player copied, so that it can be pasted
//! into a text field (the folder path of the first-run wizard).
//!
//! On Windows it reads `CF_UNICODETEXT` through `windows-sys` (the crate's `unsafe` is in small `win32` modules: the one below, `locale.rs` and `local_time.rs`).
//! `winit` has no clipboard, and the clipboard crates either bring a licence the workspace does not allow (`arboard` needs
//! `clipboard-win`, BSL-1.0) or a much larger dependency tree. On Android the registered `SystemUi` reads it. On Linux and macOS (T10-174) the system's own
//! small programs print it: `pbpaste` on macOS, `wl-paste`, `xclip` or `xsel` on Linux, whichever is there. No dependency and no
//! `unsafe`; a Linux with none of them pastes nothing and says so in the log.

use ss2_platform_api::Clipboard;

/// The clipboard of the machine.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn text(&mut self) -> Option<String> {
        read_text()
    }
}

#[cfg(windows)]
fn read_text() -> Option<String> {
    let text = win32::read_unicode_text();
    if text.is_none() {
        tracing::debug!("the clipboard holds no text, or another program has it open");
    }
    text
}

/// Android's clipboard is reached through the activity, which `ss2-android` registers (T08-086).
#[cfg(target_os = "android")]
fn read_text() -> Option<String> {
    crate::system_ui::system_ui()?.clipboard_text()
}

#[cfg(not(any(windows, target_os = "android")))]
fn read_text() -> Option<String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    printers::first_text(printers::of_this_system(wayland))
}

/// The programs that print the clipboard's text (T10-174).
#[cfg(not(any(windows, target_os = "android")))]
mod printers {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    /// A program and its arguments.
    pub(super) type Printer = (&'static str, &'static [&'static str]);

    /// The most text that is taken, bytes: a path or an address is far shorter.
    const MOST: u64 = 64 * 1024;
    /// How long a program may take. The one that holds the text has to answer it, and that one can hang; the game waits meanwhile.
    const PATIENCE: Duration = Duration::from_secs(1);

    /// The programs to ask, the best first.
    pub(super) fn of_this_system(wayland: bool) -> &'static [Printer] {
        const X11: [Printer; 2] = [
            ("xclip", &["-selection", "clipboard", "-out"]),
            ("xsel", &["--clipboard", "--output"]),
        ];
        const WAYLAND: [Printer; 3] = [
            ("wl-paste", &["--no-newline", "--type", "text"]),
            X11[0],
            X11[1],
        ];
        if cfg!(target_os = "macos") {
            &[("/usr/bin/pbpaste", &[])]
        } else if wayland {
            &WAYLAND
        } else {
            &X11
        }
    }

    /// What the first of `programs` that has text prints.
    pub(super) fn first_text(programs: &[Printer]) -> Option<String> {
        let mut there = false;
        for &(program, args) in programs {
            match printed(program, args) {
                Ok(text) if !text.is_empty() => return Some(text),
                Ok(_) => there = true,
                Err(why) => tracing::debug!("{program}: {why}"),
            }
        }
        if there {
            tracing::debug!("the clipboard holds no text");
        } else {
            let names: Vec<_> = programs.iter().map(|p| p.0).collect();
            tracing::warn!("pasting needs one of these programs: {}", names.join(", "));
        }
        None
    }

    /// What `program` prints, as text; empty when it says there is none.
    fn printed(program: &str, args: &[&str]) -> Result<String, String> {
        let mut child = Command::new(program)
            .args(args)
            // `pbpaste` prints in the locale's encoding, and a game started from the Finder has none.
            .env("LC_CTYPE", "UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let out = child.stdout.take().ok_or("no output")?;
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = out.take(MOST).read_to_end(&mut bytes).map(|_| bytes);
            // Nobody listens any more when it took too long.
            let _ = send.send(read);
        });
        let read = receive.recv_timeout(PATIENCE);
        // It has printed all that is wanted, or hangs; one that has ended by itself does not mind.
        let _ = child.kill();
        let _ = child.wait();
        let bytes = read
            .map_err(|_| "no answer".to_owned())?
            .map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|_| "not text".to_owned())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const NOT_THERE: Printer = ("ss2rs-no-such-program", &[]);

        #[test]
        fn the_first_program_that_has_text_counts() {
            let path = "/home/sam/Игры/Serious Sam 2";
            let text = first_text(&[
                NOT_THERE,
                ("sh", &["-c", "exit 1"]),
                ("sh", &["-c", "printf '/home/sam/Игры/Serious Sam 2'"]),
                ("sh", &["-c", "printf later"]),
            ]);
            assert_eq!(text.as_deref(), Some(path));
        }

        #[test]
        fn no_program_no_text_and_what_is_no_text_paste_nothing() {
            assert_eq!(first_text(&[NOT_THERE]), None);
            assert_eq!(first_text(&[("sh", &["-c", "true"])]), None);
            assert_eq!(first_text(&[("sh", &["-c", "printf '\\377\\376'"])]), None);
        }

        #[test]
        fn a_program_that_hangs_or_never_stops_does_not_hold_the_game() {
            let begun = std::time::Instant::now();
            assert_eq!(first_text(&[("sleep", &["30"])]), None);
            assert!(begun.elapsed() < Duration::from_secs(10));
            let endless = first_text(&[("sh", &["-c", "yes"])]).expect("the beginning of it");
            assert_eq!(endless.len() as u64, MOST);
        }

        #[test]
        fn wayland_asks_its_own_program_first() {
            let names = |wayland| -> Vec<_> {
                let programs = of_this_system(wayland);
                programs.iter().map(|p| p.0).collect()
            };
            if cfg!(target_os = "macos") {
                assert_eq!(names(false), ["/usr/bin/pbpaste"]);
            } else {
                assert_eq!(names(false), ["xclip", "xsel"]);
                assert_eq!(names(true), ["wl-paste", "xclip", "xsel"]);
            }
        }
    }
}

/// This file's `unsafe` (`docs/CODING_STANDARDS.md`): open the clipboard, copy its UTF-16 text out, close it again.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use std::ptr;

    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    /// Closes the clipboard when dropped, so that no early return leaves it open (which would block every other program's copy and
    /// paste).
    struct Open;

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: only built after `OpenClipboard` succeeded on this thread, so this thread owns the open clipboard.
            unsafe {
                CloseClipboard();
            }
        }
    }

    /// The clipboard's text, or `None` when it holds none or another program has it open.
    pub(super) fn read_unicode_text() -> Option<String> {
        // SAFETY: a null window associates the open clipboard with this task; nothing else is passed.
        if unsafe { OpenClipboard(ptr::null_mut()) } == 0 {
            return None;
        }
        let _open = Open;
        // SAFETY: the clipboard is open (above). The handle stays owned by the clipboard: it is only read, never freed.
        let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT)) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` is the clipboard's global memory object for CF_UNICODETEXT, valid while the clipboard is open; locking it
        // gives a pointer to its bytes until the unlock below.
        let data = unsafe { GlobalLock(handle) }.cast::<u16>();
        if data.is_null() {
            return None;
        }
        // SAFETY: the same live handle; its size is that of the locked block, in bytes.
        let units = unsafe { GlobalSize(handle) } / 2;
        // SAFETY: `data` points to the locked block of at least `units` UTF-16 code units, which nothing writes while the clipboard
        // is open, and u16 needs only 2-byte alignment, which global memory always has. The slice is dropped before the unlock.
        let text = {
            let all = unsafe { std::slice::from_raw_parts(data, units) };
            let len = all.iter().position(|&u| u == 0).unwrap_or(all.len());
            String::from_utf16_lossy(&all[..len])
        };
        // SAFETY: balances the `GlobalLock` above on the same handle; `data` is not used afterwards.
        unsafe {
            GlobalUnlock(handle);
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only reads (a test must not change the clipboard of the person running it): whatever is there comes back as text without
    /// the terminating NUL, or not at all.
    #[test]
    fn reading_the_clipboard_never_fails_and_stops_at_the_terminator() {
        if let Some(text) = SystemClipboard.text() {
            assert!(!text.contains('\0'));
        }
    }
}
