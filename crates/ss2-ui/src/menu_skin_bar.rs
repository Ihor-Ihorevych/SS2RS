//! The button bar in the words of what the player has in his hands (T10-166): while a pad is in use the bar shows the
//! pictures of its buttons instead of the keys, and the lines that name a key name the button that does the same.
//! With a finger (T03-112) there are no keys to show: what can be pressed in the bar stands on a plate of its own, and the
//! lines say "tap".

use super::*;
use crate::pad_words;
use crate::side_actions::bar_back;

/// What the player works the menus with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hand {
    Keys,
    Pad,
    Finger,
}

/// The plate of a word in the bar that a finger presses.
const PLATE: Color = Color([0.16, 0.24, 0.42, 0.75]);
/// The light line along its top.
const PLATE_EDGE: Color = Color([0.45, 0.6, 0.9, 0.8]);

/// The lines that name a key, and what they say to a player with a pad. The pad types on the screen's own keyboard,
/// where Start is Enter and B is Esc.
const PAD_WORDS: [(&str, &str); 8] = [
    (
        "Type the text. Enter keeps it, Esc leaves it as it was.",
        "Type the text. Start keeps it, B leaves it as it was.",
    ),
    (
        "Press the pad button to use. Start or Esc keeps the old one, Delete takes it away.",
        "Press the pad button to use. Start keeps the old one.",
    ),
    (
        "Press the key or mouse button to use. Delete takes the keys away, Esc keeps them.",
        "Press the key or mouse button to use. B keeps the old ones.",
    ),
    (
        "Enter then type; Enter keeps the text.",
        "A, then type; Start keeps the text.",
    ),
    (
        "Enter, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it.",
        "A, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it. X clears it.",
    ),
    (
        "Enter then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it.",
        "A, then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it. X clears it.",
    ),
    (
        "Enter keeps them, Esc goes back to the old ones.",
        "A keeps them, B goes back to the old ones.",
    ),
    (
        "Your name in a co-op game. Enter, then type; Enter keeps it.",
        "Your name in a co-op game. A, then type; Start keeps it.",
    ),
];

/// The same lines for a finger. The words ENTER and "cancel" are those of the screen's own keyboard, YES and NO the two
/// buttons under the question.
const FINGER_WORDS: [(&str, &str); 11] = [
    (
        "Type the text. Enter keeps it, Esc leaves it as it was.",
        "Type the text. ENTER keeps it, cancel leaves it as it was.",
    ),
    (
        "Press the pad button to use. Start or Esc keeps the old one, Delete takes it away.",
        "Press the pad button to use. A tap keeps the old one.",
    ),
    (
        "Press the key or mouse button to use. Delete takes the keys away, Esc keeps them.",
        "Press the key or mouse button to use. A tap keeps the old ones.",
    ),
    (
        "Enter then type; Enter keeps the text.",
        "Tap it, then type; ENTER keeps the text.",
    ),
    (
        "Enter, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it.",
        "Tap it, then press a pad button: the new one goes first, the one before stays second, and no other action keeps it.",
    ),
    (
        "Enter then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it.",
        "Tap it, then press a key: the new key goes first, the one before stays second, and no other action keeps it.",
    ),
    (
        "Enter keeps them, Esc goes back to the old ones.",
        "YES keeps them, NO goes back to the old ones.",
    ),
    (
        "Your name in a co-op game. Enter, then type; Enter keeps it.",
        "Your name in a co-op game. Tap it, then type; ENTER keeps it.",
    ),
    (
        "Left and right change a value. Most take effect at once; the display mode and the resolution wait for Apply; anti-aliasing applies on the next level load.",
        "Tap a value to change it, or the arrows beside it. Most take effect at once; the display mode and the resolution wait for Apply; anti-aliasing applies on the next level load.",
    ),
    (
        "Left and right move the slider; a press or a drag along its bar sets it. It takes effect at once.",
        "Tap its bar or drag along it to set it. It takes effect at once.",
    ),
    (
        "Left and right change a value; it takes effect at once.",
        "Tap a value to change it, or the arrows beside it. It takes effect at once.",
    ),
];

/// `text` as `table` says it, or as it is.
fn said_as<'a>(table: &[(&str, &'static str)], text: &'a str) -> &'a str {
    table
        .iter()
        .find(|(keys, _)| *keys == text)
        .map_or(text, |(_, other)| other)
}

impl MenuSkin {
    /// Say whether the player has a pad in his hands: the button bar and the hints name its buttons then.
    pub fn set_pad(&self, pad: bool) {
        self.pad.set(pad);
    }

    /// What the player works the menus with. A pad in the hands comes before the touch screen under them.
    fn hand(&self) -> Hand {
        if self.pad.get() {
            Hand::Pad
        } else if finger::on() {
            Hand::Finger
        } else {
            Hand::Keys
        }
    }

    /// `text`, a line that may name a key, as the player with this in his hands reads it.
    pub(super) fn in_hand<'a>(&self, text: &'a str) -> &'a str {
        match self.hand() {
            Hand::Keys => text,
            Hand::Pad => said_as(&PAD_WORDS, text),
            Hand::Finger => said_as(&FINGER_WORDS, text),
        }
    }

    /// The word `said` on the plate that a finger presses, `rect` being the area that counts.
    fn plate(&self, rect: Rect, said: &str, out: &mut HudFrame) {
        // A little in from the area on every side: two of them never touch, and a near miss still counts.
        let inset = (rect.h * 0.1).min(10.0);
        let plate = Rect {
            x: rect.x + inset,
            y: rect.y + inset,
            w: rect.w - 2.0 * inset,
            h: rect.h - 2.0 * inset,
        };
        out.quad(plate, PLATE);
        out.quad(Rect { h: 2.0, ..plate }, PLATE_EDGE);
        let height = self.verdana.line_height() as f32 * DESCRIPTION_SCALE * SY;
        let at = Vec2 {
            x: plate.x + plate.w / 2.0,
            y: plate.y + (plate.h - height) / 2.0,
        };
        let (font, middle) = (&self.verdana, HAlign::Center);
        let room = plate.w * 0.94;
        Self::line(out, font, said, at, height, middle, WHITE, room);
    }

    /// The left end of the bar of the screen `page`: `text` ("back") with the key that does it at `left` on the original's
    /// screen, or the plate a finger presses.
    pub(super) fn draw_back(&self, page: &str, text: &str, left: f32, out: &mut HudFrame) {
        let said = self.say(page, text);
        let picture = match self.hand() {
            Hand::Finger => return self.plate(bar_back(left - 6.0), &said, out),
            Hand::Pad => MenuImage::Pad(pad_words::picture(PadPicture::B)),
            Hand::Keys => MenuImage::Esc,
        };
        let (y, key, small) = (414.0, 20.0, DESCRIPTION_SCALE * 0.8);
        image(out, picture, shaped(left, y, key, key), WHITE);
        let (x, align) = (left + key + 4.0, HAlign::Left);
        let font = &self.verdana;
        Self::text(out, font, small, &said, x, y + 2.0, align, PALE_BLUE);
    }

    /// The right end of the bar: `text` (what the focused thing does) with the key that does it, ending at `right`. A
    /// finger presses the thing itself, so for it there is nothing here.
    pub(super) fn draw_choose(&self, page: &str, text: &str, right: f32, out: &mut HudFrame) {
        let picture = match self.hand() {
            Hand::Finger => return,
            Hand::Pad => MenuImage::Pad(pad_words::picture(PadPicture::A)),
            Hand::Keys => MenuImage::Enter,
        };
        let (y, key, small) = (414.0, 20.0, DESCRIPTION_SCALE * 0.8);
        image(out, picture, shaped(right - key, y, key, key), WHITE);
        let said = self.say(page, text);
        let (x, align) = (right - key - 4.0, HAlign::Right);
        let font = &self.verdana;
        Self::text(out, font, small, &said, x, y + 2.0, align, PALE_BLUE);
    }

    /// A button of the bar that only a finger needs a plate for; `false`, and nothing drawn, without one.
    pub(super) fn draw_plate(&self, rect: Rect, said: &str, out: &mut HudFrame) -> bool {
        let finger = self.hand() == Hand::Finger;
        if finger {
            self.plate(rect, said, out);
        }
        finger
    }

    /// A side action of the bar of the screen `page`. `text` begins with its key ("F2 specify IP"), whose place the
    /// pad's button takes.
    pub(super) fn draw_side(&self, page: &str, side: Side, text: &str, out: &mut HudFrame) {
        let verdana = &self.verdana;
        let (y, key, small) = (414.0, 20.0, DESCRIPTION_SCALE * 0.8);
        let rect = side.rect();
        let middle = (rect.x + rect.w / 2.0) / SX;
        let said = self.say(page, text);
        let what = said.split_once(' ').map_or(&*said, |(_, what)| what);
        if self.draw_plate(rect, what, out) {
            return;
        }
        if !self.pad.get() {
            let align = HAlign::Center;
            Self::text(
                out,
                verdana,
                small,
                &said,
                middle,
                y + 2.0,
                align,
                PALE_BLUE,
            );
            return;
        }
        let width = verdana.width(what) as f32 * small * SY / SX;
        let left = middle - (key + 4.0 + width) / 2.0;
        let button = MenuImage::Pad(pad_words::picture(match side {
            Side::First => PadPicture::X,
            Side::Second => PadPicture::Y,
        }));
        image(out, button, shaped(left, y, key, key), WHITE);
        let align = HAlign::Left;
        let x = left + key + 4.0;
        Self::text(out, verdana, small, what, x, y + 2.0, align, PALE_BLUE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu_strings::KEYS;

    /// The lines a pad and a finger read are translated as those of the keyboard are.
    #[test]
    fn a_line_for_the_pad_or_a_finger_has_a_translation_where_the_keyboards_has_one() {
        let known = |text: &str| KEYS.iter().any(|(_, t, _)| *t == text);
        for (keys, other) in PAD_WORDS.into_iter().chain(FINGER_WORDS) {
            assert_eq!(known(keys), known(other), "{other}");
        }
    }

    /// T03-112: a finger is told of no key: every line that names one has its own words for it.
    #[test]
    fn no_line_for_a_finger_names_a_key() {
        for (keys, _) in PAD_WORDS {
            assert_ne!(said_as(&FINGER_WORDS, keys), keys, "it names a key");
        }
        for (_, finger) in FINGER_WORDS {
            for key in ["Enter", "Esc", "Delete", "Start", "Left", "right"] {
                assert!(!finger.contains(key), "{finger}");
            }
        }
    }
}
