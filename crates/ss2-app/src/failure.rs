//! What a player is told when the program cannot start, stops with an error or crashes (T12-023).
//!
//! The Windows program is started by a double click, and the console window it opens closes the moment the program
//! ends, so a message printed at the end was never read. On Windows the text below is printed and the window waits for
//! Enter first (only when a player started the game and a terminal is there to answer; a dedicated server, which a script
//! may start again, a picture or a report, a service and a pipe do not wait). A Linux desktop opens no console at all, so there
//! the text comes in a window of its own when no terminal shows it (T03-115). Set
//! `SS2_NO_PAUSE=1` to turn the waiting off (a developer who starts the program in a terminal on purpose).

use std::io::{BufRead, IsTerminal};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use ss2_render::RenderError;

/// Set to anything but empty or `0` to not wait for Enter at the end.
const NO_PAUSE_ENV: &str = "SS2_NO_PAUSE";

/// The folder of the log file of this run, once it is known (`diagnostics::start`).
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Whether a player started this run and is there to read the text ([`a_player_is_there`]).
static PLAYER: AtomicBool = AtomicBool::new(false);

/// What the player was last told by [`tell_and_wait`], in the words for a phone.
static SAID: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// What [`tell_and_wait`] had to say, for the dialog a phone shows ([`crate::report`]): `None` when nothing went wrong.
pub(crate) fn said() -> Option<String> {
    SAID.lock().ok().and_then(|said| said.clone())
}

/// Say whether a player started this run: a window with the game, and not a `dedicated` server.
pub(crate) fn a_player_is_there(window: bool, dedicated: bool) {
    PLAYER.store(window && !dedicated, Ordering::Relaxed);
}

/// Remember the folder the log and the crash reports are written to, for the closing text.
pub(crate) fn remember_log_dir(dir: &Path) {
    let _ = LOG_DIR.set(dir.to_path_buf());
}

/// The text a player reads when the program ends in `headline`, with what went wrong (`detail`) and where the log is.
pub(crate) fn closing_text(headline: &str, detail: Option<&str>, log_dir: Option<&Path>) -> String {
    let mut text = format!("\n{headline}\n");
    if let Some(detail) = detail {
        text.push_str(&format!("\n{detail}\n"));
    }
    text.push_str("\nWhat you can do:\n");
    text.push_str("  - Start SS2RS again. If it stops again, report it at https://github.com/Ihor-Ihorevych/SS2RS/issues\n");
    match log_dir {
        Some(dir) => text.push_str(&format!(
            "  - Attach the newest files from this folder to the report: {}\n    (ss2-app.log, and the crash-... files in its crashes folder)\n",
            dir.display()
        )),
        None => text.push_str("  - Say in the report what you did just before it stopped.\n"),
    }
    if log_dir.is_some() {
        text.push_str("  - A report is public. Your user name and network addresses can stand in these files: take out what nobody should see.\n");
    }
    text.push_str("  - Do not attach any file of the game itself.\n");
    text
}

/// Whether the window waits for Enter before it closes.
pub(crate) fn should_wait(
    windows: bool,
    player: bool,
    stdin_is_terminal: bool,
    opted_out: bool,
) -> bool {
    windows && player && stdin_is_terminal && !opted_out
}

/// The value of [`NO_PAUSE_ENV`] means "do not wait".
pub(crate) fn pause_is_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

/// Whether the text needs a window of its own: a player started the game and no terminal shows what it prints.
pub(crate) fn needs_a_window(player: bool, stderr_is_terminal: bool, opted_out: bool) -> bool {
    player && !stderr_is_terminal && !opted_out
}

/// Print `closing_text`; on Windows in a terminal wait for Enter so that the window can be read, and on a Linux desktop without a
/// terminal show it in a window.
pub(crate) fn tell_and_wait(headline: &str, detail: Option<&str>) {
    if let Ok(mut said) = SAID.lock() {
        *said = Some(detail.map_or_else(
            || headline.to_owned(),
            |detail| format!("{headline} {detail}"),
        ));
    }
    let text = closing_text(headline, detail, LOG_DIR.get().map(PathBuf::as_path));
    eprint!("{text}");
    let opted_out = pause_is_off(std::env::var(NO_PAUSE_ENV).ok().as_deref());
    if needs_a_window(
        PLAYER.load(Ordering::Relaxed),
        std::io::stderr().is_terminal(),
        opted_out,
    ) {
        ss2_platform::dialog::show_error("Serious Sam 2 (SS2RS)", &text);
    }
    if should_wait(
        cfg!(windows),
        PLAYER.load(Ordering::Relaxed),
        std::io::stdin().is_terminal(),
        opted_out,
    ) {
        eprintln!("\nPress Enter to close this window.");
        let _ = std::io::stdin().lock().read_line(&mut String::new());
    }
}

/// The program ended in a panic on its main thread: the panic hook has written the crash report and printed where; this
/// is the part that is for the player.
pub fn report_crash() {
    tell_and_wait("SS2RS has stopped because of an error.", None);
}

/// What the renderer's failure to start means for the player, and what to do about it.
pub(crate) fn renderer_failure(error: &RenderError) -> String {
    renderer_failure_on(error, cfg!(target_os = "android"))
}

/// [`renderer_failure`], in the words for a `phone` or for a PC.
fn renderer_failure_on(error: &RenderError, phone: bool) -> String {
    let advice = match error {
        // A phone's driver comes with its system; there is no graphics card and no maker to go to (T03-122).
        RenderError::NoAdapter(_) | RenderError::Device(_) if phone => {
            "SS2RS needs a graphics chip that draws with Vulkan or OpenGL ES 3. Look for a system update of the phone, which \
             brings its graphics driver."
        }
        RenderError::OutOfMemory(_) if phone => {
            "The phone has too little free memory for this. Close other apps and start SS2RS again."
        }
        _ if phone => {
            "Start SS2RS again. If it stops again, look for a system update of the phone, which brings its graphics driver."
        }
        RenderError::NoAdapter(_) | RenderError::Device(_) => {
            "SS2RS needs a graphics card that can draw with Vulkan or DirectX 12. Install the newest driver for your \
             graphics card from its maker (NVIDIA, AMD or Intel), restart the computer and start SS2RS again."
        }
        RenderError::Surface(_) => {
            "The graphics card would not draw into the window. Install the newest driver for your graphics card from \
             its maker (NVIDIA, AMD or Intel) and start SS2RS again. If you use a remote desktop, start it on the \
             computer itself."
        }
        RenderError::DeviceLost(_) | RenderError::Image(_) | RenderError::World(_) => {
            "The graphics card stopped working. Update its driver and start SS2RS again."
        }
        RenderError::OutOfMemory(_) => {
            "The graphics card has too little memory for this. Close other programs, start SS2RS again and lower the \
             resolution in the video options; if it still fails, install the newest driver for your graphics card."
        }
    };
    format!("cannot start the renderer: {error}. {advice}")
}

/// What a player is told when the graphics card stops working in the middle of the game (a driver update or reset, a card out
/// of memory) and the picture cannot be brought back (T03-101). `saved`: `Some(true)` when the game in play was saved as the program
/// ended, `Some(false)` when it could not be (the player is dead, or the disk will not take it), `None` when no level was
/// being played. `error` is what the renderer said, for the report.
pub(crate) fn graphics_stopped(error: &str, saved: Option<bool>) -> String {
    graphics_stopped_on(error, saved, cfg!(target_os = "android"))
}

/// [`graphics_stopped`], in the words for a `phone` or for a PC.
fn graphics_stopped_on(error: &str, saved: Option<bool>, phone: bool) -> String {
    let saves = match saved {
        Some(true) => " Your game was saved just now: start SS2RS again and choose Continue.",
        Some(false) => {
            " The game could not be saved just now; the save before it is kept. Start SS2RS again and choose Continue."
        }
        None => " Start SS2RS again.",
    };
    if phone {
        return format!(
            "The phone's graphics chip stopped working while the game ran, and the picture could not be brought back.{saves} If it \
             happens again, lower the texture size and the render scale in the video options. ({error})"
        );
    }
    format!(
        "The graphics card stopped working while the game ran, and the picture could not be brought back. This happens after \
         a driver update or reset.{saves} If it happens again, install the newest driver for your graphics card from its maker \
         (NVIDIA, AMD or Intel). ({error})"
    )
}

/// A line for the log and the terminal when the picture is drawn by the processor and not by a graphics card (a machine
/// without a graphics driver), which makes the game far too slow to play. `None` for a real card.
pub(crate) fn software_adapter_note(is_software: bool, adapter: &str) -> Option<String> {
    is_software.then(|| {
        format!(
            "The picture is drawn by the processor ({adapter}), not by a graphics card, so the game will be very slow. \
             Install the newest driver for your graphics card from its maker (NVIDIA, AMD or Intel)."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closing_text_says_what_to_do_and_where_the_log_is() {
        let text = closing_text(
            "SS2RS could not start.",
            Some("no window"),
            Some(Path::new("C:/logs")),
        );
        assert!(text.contains("SS2RS could not start."), "{text}");
        assert!(text.contains("no window"), "{text}");
        assert!(
            text.contains("C:/logs") || text.contains("C:\\logs"),
            "{text}"
        );
        assert!(text.contains("issues"), "{text}");
        assert!(text.contains("A report is public"), "{text}");
        assert!(
            text.contains("Do not attach any file of the game"),
            "{text}"
        );
    }

    #[test]
    fn a_stopped_graphics_card_says_what_happened_and_what_became_of_the_game() {
        let saved = graphics_stopped("rendering failed: GPU device lost", Some(true));
        assert!(saved.contains("graphics card stopped"), "{saved}");
        assert!(saved.contains("saved just now"), "{saved}");
        assert!(saved.contains("Continue"), "{saved}");
        assert!(saved.contains("GPU device lost"), "{saved}");
        let not_saved = graphics_stopped("x", Some(false));
        assert!(not_saved.contains("could not be saved"), "{not_saved}");
        let none = graphics_stopped("x", None);
        assert!(!none.contains("saved"), "{none}");
    }

    #[test]
    fn without_a_log_folder_it_still_says_what_to_do() {
        let text = closing_text("SS2RS has stopped.", None, None);
        assert!(text.contains("report"), "{text}");
        assert!(!text.contains("folder:"), "{text}");
    }

    #[test]
    fn the_window_waits_only_on_windows_for_a_player_with_a_terminal_and_no_opt_out() {
        assert!(should_wait(true, true, true, false));
        assert!(
            !should_wait(false, true, true, false),
            "other systems keep their terminal"
        );
        assert!(
            !should_wait(true, false, true, false),
            "a server that a script starts again must end"
        );
        assert!(
            !should_wait(true, true, false, false),
            "a pipe or a service has nobody to press Enter"
        );
        assert!(!should_wait(true, true, true, true));
    }

    #[test]
    fn a_text_nobody_can_see_gets_a_window() {
        assert!(needs_a_window(true, false, false));
        assert!(!needs_a_window(true, true, false), "the terminal has it");
        assert!(!needs_a_window(false, false, false), "a server, a script");
        assert!(!needs_a_window(true, false, true), "turned off");
    }

    #[test]
    fn a_player_is_there_only_with_a_window_and_no_server() {
        let there = |window, dedicated| {
            a_player_is_there(window, dedicated);
            PLAYER.load(Ordering::Relaxed)
        };
        assert!(there(true, false));
        assert!(!there(true, true), "a dedicated server");
        assert!(!there(false, false), "a picture or a report");
    }

    #[test]
    fn the_opt_out_reads_empty_and_zero_as_off() {
        assert!(!pause_is_off(None));
        assert!(!pause_is_off(Some("")));
        assert!(!pause_is_off(Some("0")));
        assert!(pause_is_off(Some("1")));
    }

    #[test]
    fn a_missing_graphics_card_is_explained_in_plain_words() {
        let text = renderer_failure(&RenderError::NoAdapter("no adapter returned".into()));
        assert!(text.contains("driver"), "{text}");
        assert!(text.contains("NVIDIA, AMD or Intel"), "{text}");
        assert!(
            text.contains("no adapter returned"),
            "the cause stays for the report: {text}"
        );
    }

    #[test]
    fn every_renderer_failure_tells_the_player_what_to_do() {
        for error in [
            RenderError::NoAdapter("x".into()),
            RenderError::Device("x".into()),
            RenderError::Surface("x".into()),
            RenderError::DeviceLost("x".into()),
            RenderError::Image("x".into()),
            RenderError::World("x".into()),
            RenderError::OutOfMemory("x".into()),
        ] {
            assert!(renderer_failure(&error).contains("driver"), "{error}");
            // T03-122: nobody updates the driver of a phone by hand, and it has no card.
            let phone = renderer_failure_on(&error, true);
            assert!(phone.contains("phone"), "{phone}");
            assert!(!phone.contains("NVIDIA"), "{phone}");
        }
        let phone = graphics_stopped_on("lost", Some(true), true);
        assert!(phone.contains("Your game was saved"), "{phone}");
        assert!(!phone.contains("NVIDIA"), "{phone}");
    }

    #[test]
    fn only_a_processor_adapter_gets_the_slow_note() {
        assert_eq!(software_adapter_note(false, "NVIDIA GeForce"), None);
        let note = software_adapter_note(true, "Microsoft Basic Render Driver").unwrap();
        assert!(note.contains("Microsoft Basic Render Driver"), "{note}");
        assert!(note.contains("very slow"), "{note}");
    }
}
