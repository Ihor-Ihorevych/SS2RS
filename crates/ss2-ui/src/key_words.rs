//! What is printed on the keys of the player's keyboard (T10-213).
//!
//! A binding is a place on the keyboard, named as a US keyboard has it: that is what `bindings.toml` and the original's profiles
//! hold. On a German keyboard the key at the place of Z has a Y on it, and a French one has others, so the controls page and the
//! prompts named a wrong key. What a key types tells what is on it: the host says each press and the text that came with it, and
//! what is shown goes through [`shown`]; what is stored does not. Only letters of the Latin alphabet are learned: who plays with a
//! Cyrillic layout has the Latin letters on the same keys.
//!
//! **Stand-in:** a key that was not pressed yet in this run goes by its US name, unless another one was found to have its letter.
//!
//! The keys with a word on them, the mouse buttons and the buttons of a pad and of the touch screen have their names in the
//! player's language (T10-216): [`word`], from the lines `SS2RSKey.<name>` of the tables given to [`set_strings`].
//!
//! It is kept per thread, as [`crate::pad_words`] keeps its pad: the host says it on the thread that draws.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::l10n::StringTable;

#[derive(Default)]
struct Keys {
    /// The key that was pressed last, when nothing else came since.
    pressed: Option<String>,
    /// What is on a key, by its stored name, where that is another letter.
    labels: BTreeMap<String, String>,
    /// The names of [`WORDS`] in the player's language, where that has others.
    words: BTreeMap<&'static str, String>,
}

/// The names that are words: of keys, mouse buttons, a pad's buttons (as they are stored) and the buttons on the screen.
pub const WORDS: [&str; 42] = [
    "Space",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "Page Up",
    "Page Down",
    "Arrow Up",
    "Arrow Down",
    "Arrow Left",
    "Arrow Right",
    "Left Shift",
    "Right Shift",
    "Left Ctrl",
    "Right Ctrl",
    "Left Alt",
    "Right Alt",
    "Key by Left Shift",
    "Caps Lock",
    "Scroll Lock",
    "Right App",
    "Mouse Button 1",
    "Mouse Button 2",
    "Mouse Button 3",
    "Mouse Button 4",
    "Mouse Button 5",
    "Left Bumper",
    "Right Bumper",
    "Left Trigger",
    "Right Trigger",
    "Left Stick Click",
    "Right Stick Click",
    "D-Pad Up",
    "D-Pad Down",
    "D-Pad Left",
    "D-Pad Right",
    "FIRE",
    "ALT FIRE",
    "USE",
    "JUMP",
    "PAUSE",
];

/// Take the names of [`WORDS`] from `strings`, the tables of the language in force.
pub fn set_strings(strings: &StringTable) {
    let words = WORDS
        .into_iter()
        .filter_map(|name| {
            let tagged = format!("SS2RSKey.{}={name}", name.replace(' ', ""));
            let said = strings.translate(&tagged);
            (said != name).then(|| (name, said.into_owned()))
        })
        .collect();
    KEYS.with_borrow_mut(|keys| keys.words = words);
}

/// `name` in the player's language; a name that is no word, or has none there, stays.
pub fn word(name: &str) -> Cow<'_, str> {
    KEYS.with_borrow(|keys| {
        (keys.words.get(name)).map_or(Cow::Borrowed(name), |said| Cow::Owned(said.clone()))
    })
}

thread_local! {
    static KEYS: RefCell<Keys> = RefCell::default();
}

/// Whether `name` is a letter's.
fn is_letter(name: &str) -> bool {
    matches!(name.as_bytes(), [b'A'..=b'Z'])
}

/// Whether the key called `name` may have a letter on it: a letter or a sign, not a digit or a key with a word on it.
fn may_differ(name: &str) -> bool {
    name == "Slash" || matches!(name.as_bytes(), [c] if !c.is_ascii_digit())
}

/// The key stored as `name` went down; `None` for any other input.
pub fn pressed(name: Option<String>) {
    KEYS.with_borrow_mut(|keys| keys.pressed = name.filter(|name| may_differ(name)));
}

/// `text` was typed: by the key pressed just before, if there was one.
pub fn typed(text: &str) {
    KEYS.with_borrow_mut(|keys| {
        let Some(name) = keys.pressed.take() else {
            return;
        };
        let mut chars = text.chars().flat_map(char::to_uppercase);
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return;
        };
        // An accented letter has a key of its own only where a US keyboard has a sign; on a letter's key it came with Alt Gr.
        let accented = !is_letter(&name) && matches!(c, 'À'..='Þ') && c != '×';
        if c.is_ascii_uppercase() || accented {
            if name.chars().eq([c]) {
                keys.labels.remove(&name);
            } else {
                keys.labels.insert(name, c.into());
            }
        } else if c.is_ascii() && !is_letter(&name) {
            keys.labels.remove(&name);
        }
    });
}

/// What the player reads for the key stored as `name`.
pub fn shown(name: &str) -> Cow<'_, str> {
    KEYS.with_borrow(|keys| {
        if let Some(label) = keys.labels.get(name) {
            return Cow::Owned(label.clone());
        }
        // Another key was found to have this letter: the two have changed places (Y and Z, or A and Q and W and Z).
        let other = |(key, label): &(&String, &String)| is_letter(key) && *label == name;
        let found = keys.labels.iter().find(other).map(|(key, _)| key);
        found
            .or_else(|| keys.words.get(name))
            .map_or(Cow::Borrowed(name), |said| Cow::Owned(said.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(name: &str, text: &str) {
        pressed(Some(name.to_owned()));
        typed(text);
    }

    #[test]
    fn a_key_goes_by_the_letter_it_types() {
        assert_eq!(shown("Z"), "Z");
        // A German keyboard. One of the two tells of both.
        press("Z", "y");
        assert_eq!((&*shown("Z"), &*shown("Y")), ("Y", "Z"));
        press("Y", "Z");
        assert_eq!((&*shown("Z"), &*shown("Y")), ("Y", "Z"));
        press(";", "ö");
        assert_eq!(shown(";"), "Ö");
        // Back to a US layout.
        press("Z", "z");
        press("Y", "y");
        press(";", ":");
        assert_eq!((&*shown("Z"), &*shown("Y"), &*shown(";")), ("Z", "Y", ";"));
    }

    #[test]
    fn a_key_with_a_word_on_it_goes_by_the_word_of_the_language() {
        for (folder, space, button) in [
            ("deu", "Leertaste", "Maustaste 1"),
            ("rus", "Пробел", "Кнопка мыши 1"),
            ("eng", "Space", "Mouse Button 1"),
        ] {
            set_strings(&crate::l10n::own_table(folder));
            assert_eq!(
                (&*shown("Space"), &*shown("Mouse Button 1")),
                (space, button)
            );
            assert_eq!((&*shown("W"), &*shown("F5")), ("W", "F5"));
            // No two of them read alike.
            let said: std::collections::BTreeSet<String> =
                WORDS.iter().map(|name| word(name).into_owned()).collect();
            assert_eq!(said.len(), WORDS.len(), "{folder}");
        }
    }

    #[test]
    fn what_says_nothing_about_a_key_changes_nothing() {
        // Cyrillic, Alt Gr on a Polish keyboard, a French digit, two letters at once.
        press("W", "ц");
        press(";", "ж");
        press("A", "ą");
        press("E", "é");
        press("2", "é");
        press("K", "ab");
        press("Space", " ");
        // Text without a key: the keyboard on the screen.
        typed("q");
        // Another input in between.
        pressed(Some("Q".to_owned()));
        pressed(None);
        typed("a");
        for name in ["W", ";", "A", "E", "2", "K", "Space", "Q"] {
            assert_eq!(shown(name), name);
        }
    }
}
