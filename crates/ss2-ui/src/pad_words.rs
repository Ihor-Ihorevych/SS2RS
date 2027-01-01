//! What the buttons of the pad in the player's hands are called, and their pictures (T10-207).
//!
//! The original knows an Xbox pad only, and so do its pictures, our lines and `bindings.toml`: a button goes by the name it has there. A
//! PlayStation pad has others printed at the same places, and one of them is a cross that looks like the X of another button.
//! While such a pad is in use, what is shown goes through here; what is stored does not.
//!
//! Which pad it is, is kept per thread, as [`crate::finger`] keeps its number: the host says it on the thread that draws.

use std::borrow::Cow;
use std::cell::Cell;

use crate::hud::PadPicture;

thread_local! {
    static PLAYSTATION: Cell<bool> = const { Cell::new(false) };
}

/// Say whether the pad in use has a PlayStation's buttons.
pub fn set_playstation(on: bool) {
    PLAYSTATION.with(|p| p.set(on));
}

/// Whether the pad in use has a PlayStation's buttons.
pub fn playstation() -> bool {
    PLAYSTATION.with(Cell::get)
}

/// Run `f` for a pad with or without a PlayStation's buttons, and put back what was.
pub fn with_playstation<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let before = playstation();
    set_playstation(on);
    let result = f();
    set_playstation(before);
    result
}

/// The names that stand for one button each: as they are stored and written, and as a PlayStation has them.
const NAMES: [(&str, &str); 12] = [
    ("Pad A", "Cross"),
    ("Pad B", "Circle"),
    ("Pad X", "Square"),
    ("Pad Y", "Triangle"),
    ("Left Bumper", "L1"),
    ("Right Bumper", "R1"),
    ("Left Trigger", "L2"),
    ("Right Trigger", "R2"),
    ("Left Stick Click", "L3"),
    ("Right Stick Click", "R3"),
    ("Pad Back", "Share"),
    ("Start", "Options"),
];

/// The same buttons as single words of a line.
const WORDS: [(&str, &str); 7] = [
    ("A", "Cross"),
    ("B", "Circle"),
    ("X", "Square"),
    ("Y", "Triangle"),
    ("LB", "L1"),
    ("RB", "R1"),
    ("Start", "Options"),
];

/// The lines that name buttons as single words, in English; no other word of them, in any language, looks like one.
const LINES: [&str; 11] = [
    "Type the text. Start keeps it, B leaves it as it was.",
    "Press the pad button to use. Start keeps the old one.",
    "Press the key or mouse button to use. B keeps the old ones.",
    "A, then type; Start keeps the text.",
    "A, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it. X clears it.",
    "A, then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it. X clears it.",
    "A keeps them, B goes back to the old ones.",
    "Your name in a co-op game. A, then type; Start keeps it.",
    "Loading the demo...  (B: back)",
    "A: choose    Left/Right: change    B: back",
    "A: play    Left/Right: a page    B: back",
];

/// What the player reads for the button `name`, the name of a binding ("Pad A") or "Start".
pub fn shown(name: &str) -> Cow<'_, str> {
    let theirs = NAMES.iter().find(|(stored, _)| *stored == name);
    match theirs.filter(|_| playstation()) {
        Some((_, theirs)) => Cow::Borrowed(theirs),
        None => crate::key_words::word(name),
    }
}

/// `line`, which names buttons as single words ("B: back"), for the pad in use.
pub fn line(line: &str) -> Cow<'_, str> {
    if !playstation() {
        return Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len() + 16);
    let mut rest = line;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        out.push_str(
            WORDS
                .iter()
                .find(|(theirs, _)| *theirs == word)
                .map_or(word, |(_, ours)| ours),
        );
        let gap = after
            .find(|c: char| c.is_alphanumeric())
            .unwrap_or(after.len());
        out.push_str(&after[..gap]);
        rest = &after[gap..];
    }
    Cow::Owned(out)
}

/// `said`, which is the text `english` in the player's language, for the pad in use. Only a line known to name buttons changes.
pub(crate) fn of_line<'a>(english: &str, said: Cow<'a, str>) -> Cow<'a, str> {
    if !playstation() || !LINES.contains(&english) {
        return said;
    }
    Cow::Owned(line(&said).into_owned())
}

/// The picture of `button` on the pad in use.
pub fn picture(button: PadPicture) -> PadPicture {
    if !playstation() {
        return button;
    }
    match button {
        PadPicture::A => PadPicture::Cross,
        PadPicture::B => PadPicture::Circle,
        PadPicture::X => PadPicture::Square,
        PadPicture::Y => PadPicture::Triangle,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::l10n::{StringTable, own_table};

    #[test]
    fn names_change_for_a_playstation_only() {
        assert_eq!(shown("Pad X"), "Pad X");
        assert_eq!(line("A pause  LB / RB speed"), "A pause  LB / RB speed");
        assert_eq!(picture(PadPicture::A), PadPicture::A);
        with_playstation(true, || {
            assert_eq!(shown("Pad X"), "Square");
            assert_eq!(shown("D-Pad Up"), "D-Pad Up");
            assert_eq!(line("A pause  LB / RB speed"), "Cross pause  L1 / R1 speed");
            assert_eq!(line("(Y: free)"), "(Triangle: free)");
            assert_eq!(picture(PadPicture::A), PadPicture::Cross);
            assert_eq!(picture(PadPicture::Up), PadPicture::Up);
        });
        assert!(!playstation());
    }

    /// Every line, in each language we write, names a PlayStation's buttons and none of an Xbox pad's.
    #[test]
    fn the_lines_name_its_buttons_in_every_language() {
        let tables = [StringTable::new(), own_table("deu"), own_table("rus")];
        with_playstation(true, || {
            for table in &tables {
                for english in LINES {
                    let own = crate::own_text::say(table, english);
                    let said = crate::say_menu(table, "Panel", english);
                    let said = of_line(english, if own == english { said } else { own });
                    let words = || said.split(|c: char| !c.is_alphanumeric());
                    assert!(
                        words().all(|w| !WORDS.iter().any(|(xbox, _)| *xbox == w)),
                        "{said}"
                    );
                    assert!(
                        words().any(|w| WORDS.iter().any(|(_, theirs)| *theirs == w)),
                        "{said}"
                    );
                }
            }
        });
    }

    #[test]
    fn a_line_that_names_no_button_stays() {
        with_playstation(true, || {
            let text = "A tap keeps them";
            assert_eq!(of_line(text, Cow::Borrowed(text)), text);
        });
    }
}
