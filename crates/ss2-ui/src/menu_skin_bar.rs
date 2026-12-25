//! The button bar in the words of what the player has in his hands (T10-166): while a pad is in use the bar shows the
//! pictures of its buttons instead of the keys, and the lines that name a key name the button that does the same.

use super::*;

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

/// `text` as a player with a pad reads it: a line that names a key names the button instead.
pub(super) fn pad_words(text: &str) -> &str {
    PAD_WORDS
        .iter()
        .find(|(keys, _)| *keys == text)
        .map_or(text, |(_, pad)| pad)
}

impl MenuSkin {
    /// Say whether the player has a pad in his hands: the button bar and the hints name its buttons then.
    pub fn set_pad(&self, pad: bool) {
        self.pad.set(pad);
    }

    /// The picture of what chooses.
    pub(super) fn choose_key(&self) -> MenuImage {
        if self.pad.get() {
            MenuImage::Pad(PadPicture::A)
        } else {
            MenuImage::Enter
        }
    }

    /// The picture of what goes back.
    pub(super) fn back_key(&self) -> MenuImage {
        if self.pad.get() {
            MenuImage::Pad(PadPicture::B)
        } else {
            MenuImage::Esc
        }
    }

    /// A side action of the bar of the screen `page`. `text` begins with its key ("F2 specify IP"), whose place the
    /// pad's button takes.
    pub(super) fn draw_side(&self, page: &str, side: Side, text: &str, out: &mut HudFrame) {
        let verdana = &self.verdana;
        let (y, key, small) = (414.0, 20.0, DESCRIPTION_SCALE * 0.8);
        let rect = side.rect();
        let middle = (rect.x + rect.w / 2.0) / SX;
        let said = self.say(page, text);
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
        let what = said.split_once(' ').map_or(&*said, |(_, what)| what);
        let width = verdana.width(what) as f32 * small * SY / SX;
        let left = middle - (key + 4.0 + width) / 2.0;
        let button = MenuImage::Pad(match side {
            Side::First => PadPicture::X,
            Side::Second => PadPicture::Y,
        });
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

    /// The lines a pad reads are translated as those of the keyboard are.
    #[test]
    fn a_line_for_the_pad_has_a_translation_where_the_keyboards_has_one() {
        let known = |text: &str| KEYS.iter().any(|(_, t, _)| *t == text);
        for (keys, pad) in PAD_WORDS {
            assert_eq!(known(keys), known(pad), "{pad}");
        }
    }
}
