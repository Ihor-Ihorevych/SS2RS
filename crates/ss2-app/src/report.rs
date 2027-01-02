//! The report a phone player can send (T03-122).
//!
//! On a PC a game that stops says why in its text window and names the folder of the log. A phone shows nothing of that: the app
//! was gone, and its log lies in a folder no player can open. So the Android entry point (`ss2-android`) asks here, before the
//! game starts, whether the last run ended badly ([`last_trouble`]), and after a run that failed what to say ([`this_trouble`]).
//! It shows the message in the phone's own dialog, which needs none of our graphics, and on "Send report" hands the text to the app
//! the player picks. **Nothing is sent by itself.**
//!
//! What is a fault is told by two things: Android's record of how the app's last process ended (Android 11 and newer: a crash
//! inside a graphics driver leaves no other trace), and the crash reports of [`ss2_core::crash`]. Each is told once.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ss2_ui::l10n::StringTable;
use ss2_ui::own_text::say;
use ss2_ui::trouble_texts::word;

/// The time (ms since 1970) up to which faults have been told, in the log folder.
const TOLD_FILE: &str = "report-told";
/// How much of a log the report holds: its start names the phone's graphics chip and the game's files, its end what happened.
const LOG_HEAD: usize = 40 * 1024;
const LOG_TAIL: usize = 160 * 1024;
/// How much of the system's record of a crash it holds.
const TRACE_MOST: usize = 60 * 1024;
/// How long the text is that an app gets which can take no file (Android 8 and 9): a message of a messenger.
const BRIEF_HEAD: usize = 1200;
const BRIEF_TAIL: usize = 2400;

/// How the system says the app's process ended, when that was a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndKind {
    /// It crashed: in our code, in a library or in the graphics driver.
    Crash,
    /// It did not answer the player any more ("isn't responding").
    NotResponding,
    /// The system closed it while it was played, to get memory back.
    OutOfMemory,
}

impl EndKind {
    /// By the reason and the importance of Android's `ApplicationExitInfo`.
    ///
    /// Closing the game ends its own process, which the system records as a signal, so a signal says nothing. Taking the memory
    /// of an app in the background is everyday business; only of one in front is it a fault.
    pub fn of(reason: i32, importance: i32) -> Option<Self> {
        const LOW_MEMORY: i32 = 3;
        const CRASH: i32 = 4;
        const CRASH_NATIVE: i32 = 5;
        const ANR: i32 = 6;
        const INITIALIZATION_FAILURE: i32 = 7;
        const IMPORTANCE_FOREGROUND: i32 = 100;
        match reason {
            CRASH | CRASH_NATIVE | INITIALIZATION_FAILURE => Some(Self::Crash),
            ANR => Some(Self::NotResponding),
            LOW_MEMORY if importance <= IMPORTANCE_FOREGROUND => Some(Self::OutOfMemory),
            _ => None,
        }
    }
}

/// The end of the app's last process, when that was a fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastEnd {
    /// What kind of a fault.
    pub kind: EndKind,
    /// When, in milliseconds since 1970.
    pub at_ms: u64,
    /// The system's own words for it.
    pub detail: String,
    /// The system's record of the crash: text, or a binary one that has text in it. Often empty.
    pub trace: Vec<u8>,
}

impl LastEnd {
    /// Read the answer of the Java helper, `reason TAB importance TAB time TAB words`; `None` when it was no fault (or no answer).
    pub fn parse(answer: &str) -> Option<Self> {
        let mut fields = answer.splitn(4, '\t');
        let mut number = || fields.next()?.trim().parse::<i64>().ok();
        let (reason, importance, at) = (number()?, number()?, number()?);
        Some(Self {
            kind: EndKind::of(i32::try_from(reason).ok()?, i32::try_from(importance).ok()?)?,
            at_ms: u64::try_from(at).ok()?,
            detail: fields.next().unwrap_or_default().trim().to_owned(),
            trace: Vec::new(),
        })
    }
}

/// What to tell the player, and what they can send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    /// The words of the dialog, in the player's language.
    pub message: String,
    /// The report, in English.
    pub report: String,
    /// The report in the length of a message, for a phone that cannot hand over a file.
    pub brief: String,
}

/// The folder of the log and the crash reports of this phone's app, as [`crate::run`] will use it.
pub fn log_dir() -> Option<PathBuf> {
    let options = ss2_core::cli::LaunchOptions::default();
    let dirs = ss2_platform_api::UserDirs::detect().ok();
    crate::diagnostics::paths_for(&options, Path::new("."), dirs)
        .ok()
        .map(|paths| paths.log_dir)
}

/// What went wrong the last time, unless the player has been told: by the system's record `end` and by the crash reports in
/// `log_dir`. Call it **before** [`crate::run`], which begins a new log. `phone` names the phone and its Android.
///
/// The first start of a version that can tell only begins to watch (T03-132): what is there already is from the versions before
/// it, weeks old perhaps, and the report would name this one.
pub fn last_trouble(log_dir: &Path, end: Option<LastEnd>, phone: &str) -> Option<Trouble> {
    let Some(told) = told_until(log_dir) else {
        let _ = set_told(log_dir);
        return None;
    };
    let end = end.filter(|e| e.at_ms > told);
    let crash = newest_crash(log_dir, told);
    if end.is_none() && crash.is_none() {
        return None;
    }
    // A fault that cannot be noted as told would be told at every start.
    set_told(log_dir)?;
    let words = crate::failure::words();
    let said = match end.as_ref().map(|e| e.kind) {
        Some(EndKind::Crash) => "SS2RS crashed the last time you played.",
        Some(EndKind::NotResponding) => "SS2RS stopped responding the last time you played.",
        Some(EndKind::OutOfMemory) => {
            "The phone ran out of memory the last time you played, and Android closed SS2RS. Lower the Texture detail in the \
             video options: that helps."
        }
        None => "Something went wrong in SS2RS the last time you played.",
    };
    Some(trouble(
        said,
        &say(&words, said),
        &words,
        log_dir,
        end.as_ref(),
        crash.as_deref(),
        phone,
    ))
}

/// What to say after a run that ended with an error or a panic: the run's own words, if it had some (`failure::said`).
pub fn this_trouble(log_dir: &Path, phone: &str) -> Trouble {
    let crash = newest_crash(log_dir, told_until(log_dir).unwrap_or(0));
    let words = crate::failure::words();
    let (headline, detail) = crate::failure::said()
        .unwrap_or_else(|| ("SS2RS has stopped because of an error.".to_owned(), None));
    let (mut said, mut shown) = (headline.clone(), say(&words, &headline).into_owned());
    if let Some(detail) = detail {
        said.push_str(&format!(" {detail}"));
        shown.push_str(&format!(" {}", say(&words, &detail)));
    }
    let trouble = trouble(
        &said,
        &shown,
        &words,
        log_dir,
        None,
        crash.as_deref(),
        phone,
    );
    // It is told now, not again at the next start.
    let _ = set_told(log_dir);
    trouble
}

/// What to say to a player who wants to write to us, and a report of this run and the one before it (T03-123): a picture that is
/// black or slow is no crash, and the log says what the phone has and how long a frame took.
pub fn on_request(log_dir: &Path, phone: &str) -> Trouble {
    let words = crate::failure::words();
    let mut asked = trouble(
        "(sent from the menu)",
        "",
        &words,
        log_dir,
        None,
        None,
        phone,
    );
    let before = read(&log_dir.join("ss2-app.1.log"));
    if !before.trim().is_empty() {
        let before = without_addresses(&ends_of(&before, LOG_HEAD, LOG_TAIL));
        asked
            .report
            .push_str(&format!("\n--- log before that ---\n{before}"));
    }
    let message = "The Telegram group of SS2RS is the place for questions, reports and talk.\n\nDoes something look wrong, or \
                     does the game run badly? Send a report: it says which phone you have and what the game did. IP addresses are \
                     left out, and you choose where it goes.";
    asked.message = say(&words, message).into_owned();
    asked
}

/// The words of the phone's dialog in the player's language, a line each: the button that closes it (`close`), the one that sends, the one
/// that opens the group, the heading over the list of apps, and what it says when the report was saved and when it could not be sent.
pub fn dialog_words(close: &str) -> String {
    dialog_words_in(&crate::failure::words(), close)
}

fn dialog_words_in(words: &StringTable, close: &str) -> String {
    [
        close,
        "Send report",
        "Open the group",
        "Send the SS2RS report",
        "Saved as",
        "The report could not be sent:",
    ]
    .map(|english| word(words, english))
    .join("\n")
}

/// The report says what happened in English (`said`), the dialog in the player's language (`shown`, `words`).
fn trouble(
    said: &str,
    shown: &str,
    words: &StringTable,
    log_dir: &Path,
    end: Option<&LastEnd>,
    crash: Option<&Path>,
    phone: &str,
) -> Trouble {
    let mut report = format!(
        "SS2RS report\nVersion: {}\nPhone: {phone}\nWhat happened: {said}\n",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(end) = end {
        report.push_str(&format!(
            "Android's record: {:?} at {}: {}\n",
            end.kind,
            crate::app::slots_screen::date(
                UNIX_EPOCH + std::time::Duration::from_millis(end.at_ms),
                None
            ),
            end.detail
        ));
    }
    let mut part = |title: &str, text: &str| {
        if !text.trim().is_empty() {
            report.push_str(&format!("\n--- {title} ---\n{}\n", text.trim_end()));
        }
    };
    if let Some(crash) = crash {
        part("crash report", &ends_of(&read(crash), LOG_HEAD, LOG_TAIL));
    }
    if let Some(end) = end {
        part(
            "Android's record of the crash",
            &readable(&end.trace, TRACE_MOST),
        );
    }
    // T03-154: the newest lines, which are the ones that matter, may still wait to be written.
    ss2_core::logging::flush(std::time::Duration::from_millis(500));
    let log = read(&log_dir.join("ss2-app.log"));
    part("log", &ends_of(&log, LOG_HEAD, LOG_TAIL));
    let report = without_addresses(&report);
    let send_it = format!(
        "Do you want to send a report, so that it can be fixed? It says which phone you have and what the game did. IP addresses \
         are left out. You choose where it goes, for example our Telegram group: {}",
        crate::app::app_links::TELEGRAM_GROUP.trim_start_matches("https://")
    );
    Trouble {
        message: format!("{shown}\n\n{}", say(words, &send_it)),
        brief: ends_of(&report, BRIEF_HEAD, BRIEF_TAIL),
        report,
    }
}

/// A file as text; empty when it cannot be read.
fn read(path: &Path) -> String {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Up to when faults have been told; `None` before the first start that could tell them.
fn told_until(log_dir: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(log_dir.join(TOLD_FILE)).ok()?;
    Some(text.trim().parse().unwrap_or(0))
}

/// Everything up to now has been told. `None` when that could not be written down.
fn set_told(log_dir: &Path) -> Option<()> {
    // The first start comes before the first log.
    std::fs::create_dir_all(log_dir).ok()?;
    std::fs::write(
        log_dir.join(TOLD_FILE),
        millis(SystemTime::now()).to_string(),
    )
    .ok()
}

/// The newest crash report written after `told`.
fn newest_crash(log_dir: &Path, told: u64) -> Option<PathBuf> {
    std::fs::read_dir(log_dir.join("crashes"))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("crash-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(written, _)| millis(*written) > told)
        .max()
        .map(|(_, path)| path)
}

/// `text`, or its first `head` and last `tail` bytes, cut at the ends of lines, when it is longer than both.
fn ends_of(text: &str, head: usize, tail: usize) -> String {
    if text.len() <= head + tail {
        return text.to_owned();
    }
    let first = &text[..text.floor_char_boundary(head)];
    let first = first.rfind('\n').map_or(first, |end| &first[..end]);
    let last = &text[text.ceil_char_boundary(text.len() - tail)..];
    let last = last.find('\n').map_or(last, |end| &last[end + 1..]);
    let left_out = (text.len() - first.len() - last.len()).div_ceil(1024);
    format!("{first}\n[... {left_out} KB left out ...]\n{last}")
}

/// The text in a record that may be binary: every run of at least four printable characters, a line each, `most` bytes at most.
fn readable(bytes: &[u8], most: usize) -> String {
    let printable = |b: &u8| (0x20..0x7f).contains(b) || *b == b'\t';
    let mut text = String::new();
    for run in bytes.split(|b| !printable(b)) {
        if run.len() < 4 {
            continue;
        }
        if text.len() + run.len() > most {
            break;
        }
        text.extend(run.iter().map(|&b| char::from(b)));
        text.push('\n');
    }
    text
}

/// `text` with the network addresses blanked: those of the players of a co-op game, and the player's own.
fn without_addresses(text: &str) -> String {
    let in_word =
        |c: char| c.is_alphanumeric() || matches!(c, '.' | ':' | '_' | '-' | '/' | '[' | ']');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let word = &rest[..rest.find(|c| !in_word(c)).unwrap_or(rest.len())];
        let core = word.trim_end_matches(['.', ':']);
        if is_address(core) {
            out.push_str("<address>");
            out.push_str(&word[core.len()..]);
        } else {
            out.push_str(word);
        }
        rest = &rest[word.len()..];
        let between = rest.find(in_word).unwrap_or(rest.len());
        out.push_str(&rest[..between]);
        rest = &rest[between..];
    }
    out
}

/// Whether `word` is an address of a machine other than this one.
fn is_address(word: &str) -> bool {
    if word.starts_with("tcp://") || word.starts_with("udp://") {
        return true;
    }
    let ip = word
        .parse::<SocketAddr>()
        .map(|a| a.ip())
        .or_else(|_| word.trim_matches(['[', ']']).parse::<IpAddr>());
    ip.is_ok_and(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
