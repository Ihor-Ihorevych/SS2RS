//! A message in a window of its own, for a program that cannot open its own window any more (T03-115).
//!
//! On Windows and macOS a start by a double click brings a text window along; on a Linux desktop it does not, and what the
//! program printed at its end was seen by nobody. The desktops have small programs that show a message: `zenity` (GNOME, Ubuntu),
//! `kdialog` (KDE, SteamOS), `xmessage` and `notify-send`. The first one that is there and shows it is used, without a shell, so
//! nothing in the message is ever run.

use std::time::Duration;

/// A program that shows a message, and its arguments.
type Shower = (&'static str, Vec<String>);

/// A program that was open for so long was seen, however it ended: `zenity` says 1 both when its window is closed by its cross and
/// when it cannot open one.
const SEEN: Duration = Duration::from_millis(700);

/// Show `text` under `title` and wait until the player closes it. `false` when nothing on this machine shows it; always so on
/// the systems other than Linux, whose text window does.
pub fn show_error(title: &str, text: &str) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if !set("DISPLAY") && !set("WAYLAND_DISPLAY") {
        return false;
    }
    first_that_shows(&showers(title, text), run)
}

/// The programs to try, the best first.
fn showers(title: &str, text: &str) -> [Shower; 4] {
    // (A text that starts with a dash would be read as an option by the last two.)
    let text = text.trim().trim_start_matches('-');
    let own = |s: &str| s.to_owned();
    [
        (
            "zenity",
            vec![
                own("--error"),
                // A folder's name may have a "<" or "&" in it.
                own("--no-markup"),
                own("--width=640"),
                format!("--title={title}"),
                format!("--text={text}"),
            ],
        ),
        (
            "kdialog",
            vec![own("--title"), own(title), own("--error"), own(text)],
        ),
        ("xmessage", vec![own("-center"), own(text)]),
        (
            "notify-send",
            vec![own("--urgency=critical"), own(title), own(text)],
        ),
    ]
}

/// Ask `showers` in turn, with `run`, until one has shown its message.
fn first_that_shows(
    showers: &[Shower],
    mut run: impl FnMut(&str, &[String]) -> Option<(bool, Duration)>,
) -> bool {
    showers.iter().any(|(program, args)| {
        run(program, args).is_some_and(|(success, open)| success || open >= SEEN)
    })
}

/// Run `program` to its end: whether it said that all went well, and how long it took. `None` when it is not there.
fn run(program: &str, args: &[String]) -> Option<(bool, Duration)> {
    use std::process::{Command, Stdio};

    let start = std::time::Instant::now();
    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    Some((status.success(), start.elapsed()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The programs asked when each of `answers` answers in its turn, and whether the message was shown.
    fn asked(answers: &[(&str, bool, u64)]) -> (Vec<String>, bool) {
        let mut asked = Vec::new();
        let shown = first_that_shows(&showers("SS2RS", "It stopped."), |program, _| {
            asked.push(program.to_owned());
            answers
                .iter()
                .find(|a| a.0 == program)
                .map(|&(_, success, ms)| (success, Duration::from_millis(ms)))
        });
        (asked, shown)
    }

    #[test]
    fn the_first_program_that_shows_it_is_the_only_one() {
        assert_eq!(
            asked(&[("zenity", true, 4000), ("kdialog", true, 4000)]),
            (vec!["zenity".into()], true)
        );
        // Not installed: the next one.
        let (tried, shown) = asked(&[("kdialog", true, 4000)]);
        assert_eq!((tried.len(), shown), (2, true));
        // Closed by the cross of the window, which `zenity` reports like a failure: it was read.
        assert_eq!(asked(&[("zenity", false, 4000)]).0.len(), 1);
        // It could not open a window: the next one.
        let (tried, shown) = asked(&[("zenity", false, 20), ("notify-send", true, 20)]);
        assert_eq!((tried.len(), shown), (4, true));
        assert!(!asked(&[]).1);
    }

    #[test]
    fn the_message_is_one_argument_and_never_an_option() {
        for (program, args) in showers("SS2RS", "\n--help me\nin <Games & more>\n") {
            let with_text: Vec<_> = args.iter().filter(|a| a.contains("help me")).collect();
            assert_eq!(with_text.len(), 1, "{program}");
            assert!(with_text[0].ends_with("in <Games & more>"), "{program}");
            assert!(
                !with_text[0].starts_with('-') || with_text[0].starts_with("--text="),
                "{program}: {with_text:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_is_not_there_is_none_and_others_say_how_they_ended() {
        assert!(run("ss2rs-no-such-program", &[]).is_none());
        assert!(run("sh", &["-c".into(), "exit 0".into()]).unwrap().0);
        assert!(!run("sh", &["-c".into(), "exit 1".into()]).unwrap().0);
    }
}
