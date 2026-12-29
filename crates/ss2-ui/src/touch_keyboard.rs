//! The keyboard on the screen for a phone (T10-153, our own look): the lower part of the screen, five rows of ten.
//!
//! The Android window of this app has no system keyboard, so every text field uses this one. The first page has the letters,
//! the digits and what an address needs (`. : / -`), the other one the rest of ASCII. Shift is for one letter.
//!
//! A key works when the finger lands, so fast typing with two thumbs loses nothing; Backspace repeats while it is held. The
//! owner asks [`TouchKeyboard::press`] what a finger typed and feeds it on as the keyboard events it already understands.
//!
//! A gamepad works it too (T10-012b): a focus walks the keys ([`TouchKeyboard::move_focus`]) and
//! [`TouchKeyboard::press_focus`] types the one it is on.

use std::borrow::Cow;

use crate::draw::{Color, DrawList, Quad, TextAlign, TextRun};
use crate::geometry::{Rect, Vec2};
use ss2_core::input::NavInput;

/// The share of the screen's height the keyboard takes, from the bottom: a text field in the middle stays visible.
const HEIGHT: f32 = 0.46;
/// Room around the keys, canvas units.
const MARGIN: f32 = 10.0;
/// Room between two keys, canvas units; a finger that lands there has hit the nearer key.
const GAP: f32 = 8.0;
/// A row is this many letters wide.
const ROW: f32 = 10.0;
/// How long Backspace is held before it repeats, and how often then, seconds.
const REPEAT: (f32, f32) = (0.45, 0.07);

/// What a finger typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    /// A character.
    Char(char),
    /// Delete the character before the cursor.
    Backspace,
    /// The text is finished.
    Enter,
    /// The text is dropped.
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Type(Typed),
    Shift,
    Page,
}

/// The two pages of characters, a row a line; the third row stands between Shift and Backspace.
const PAGES: [[&str; 4]; 2] = [
    ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm"],
    ["1234567890", "!?@#&()'\",", "+=*%$_;[]~", "<>|\\^{}"],
];

/// The keyboard.
#[derive(Clone, Debug, Default)]
pub struct TouchKeyboard {
    shift: bool,
    symbols: bool,
    /// The fingers on it.
    held: Vec<(u64, Key)>,
    /// Seconds until a held Backspace works again.
    repeat: f32,
    /// The row and key a gamepad is on, while one works the keyboard.
    focus: Option<(usize, usize)>,
}

impl TouchKeyboard {
    /// What the keyboard covers of `screen`.
    #[must_use]
    pub fn area(screen: Rect) -> Rect {
        let h = screen.h * HEIGHT;
        Rect {
            x: screen.x,
            y: screen.y + screen.h - h,
            w: screen.w,
            h,
        }
    }

    /// Every key: how many letters wide it is and what it does.
    fn rows(&self) -> [Vec<(f32, Key)>; 5] {
        let page = PAGES[usize::from(self.symbols)];
        let letters = |row: &str| -> Vec<(f32, Key)> {
            row.chars()
                .map(|c| {
                    let c = if self.shift {
                        c.to_ascii_uppercase()
                    } else {
                        c
                    };
                    (1.0, Key::Type(Typed::Char(c)))
                })
                .collect()
        };
        let mut fourth = letters(page[3]);
        fourth.insert(0, (1.5, Key::Shift));
        fourth.push((1.5, Key::Type(Typed::Backspace)));
        let char = |w, c| (w, Key::Type(Typed::Char(c)));
        let fifth = vec![
            (1.5, Key::Type(Typed::Close)),
            (1.3, Key::Page),
            char(0.9, ':'),
            char(0.9, '/'),
            char(2.6, ' '),
            char(0.9, '.'),
            (1.9, Key::Type(Typed::Enter)),
        ];
        [
            letters(page[0]),
            letters(page[1]),
            letters(page[2]),
            fourth,
            fifth,
        ]
    }

    /// Every key's cell (the gaps are part of it) on `screen`.
    fn cells(&self, screen: Rect) -> Vec<(Rect, Key)> {
        let area = Self::area(screen);
        let unit = (area.w - 2.0 * MARGIN) / ROW;
        let h = (area.h - 2.0 * MARGIN) / 5.0;
        let mut cells = Vec::with_capacity(47);
        for (i, row) in self.rows().into_iter().enumerate() {
            let mut x = area.x + MARGIN;
            for (width, key) in row {
                let w = width * unit;
                let y = area.y + MARGIN + i as f32 * h;
                cells.push((Rect { x, y, w, h }, key));
                x += w;
            }
        }
        cells
    }

    /// Whether `finger` landed on the keyboard: what it does until it lifts is no business of the screen behind.
    #[must_use]
    pub fn owns(&self, finger: u64) -> bool {
        self.held.iter().any(|(id, _)| *id == finger)
    }

    /// `finger` landed at `at` on `screen` (canvas units). `None` when that is not on the keyboard, else what it typed, if
    /// anything (Shift types nothing).
    pub fn press(&mut self, finger: u64, at: Vec2, screen: Rect) -> Option<Option<Typed>> {
        let inside = |r: &Rect| at.x >= r.x && at.x < r.x + r.w && at.y >= r.y && at.y < r.y + r.h;
        if !inside(&Self::area(screen)) {
            return None;
        }
        // The rim belongs to the nearest key.
        let off = |r: &Rect| {
            let x = (at.x - at.x.clamp(r.x, r.x + r.w)).abs();
            x + (at.y - at.y.clamp(r.y, r.y + r.h)).abs()
        };
        let cells = self.cells(screen);
        let (_, key) = cells
            .iter()
            .find(|(r, _)| inside(r))
            .or_else(|| cells.iter().min_by(|a, b| off(&a.0).total_cmp(&off(&b.0))))?;
        let key = *key;
        self.held.push((finger, key));
        let typed = self.hit(key);
        if typed.is_some() {
            self.repeat = REPEAT.0;
        }
        Some(typed)
    }

    /// What hitting `key` types, if anything.
    fn hit(&mut self, key: Key) -> Option<Typed> {
        match key {
            Key::Shift => {
                self.shift = !self.shift;
                None
            }
            Key::Page => {
                self.symbols = !self.symbols;
                None
            }
            Key::Type(typed) => {
                if matches!(typed, Typed::Char(_)) {
                    self.shift = false;
                }
                Some(typed)
            }
        }
    }

    /// Show the focus a gamepad moves; it starts on the first letter.
    pub fn show_focus(&mut self) {
        self.focus.get_or_insert((1, 0));
    }

    /// Take the focus away: no gamepad is at work.
    pub fn hide_focus(&mut self) {
        self.focus = None;
    }

    /// The middle of key `index` of `row`, letters from the left.
    fn middle(row: &[(f32, Key)], index: usize) -> f32 {
        row[..index].iter().map(|(w, _)| w).sum::<f32>() + row[index].0 / 2.0
    }

    /// Move the focus a key in `dir`: around the row sideways, and up or down (around the rows) to the key nearest
    /// under or over this one. Other inputs do nothing.
    pub fn move_focus(&mut self, dir: NavInput) {
        self.show_focus();
        let rows = self.rows();
        let Some((r, i)) = self.focus else { return };
        let i = i.min(rows[r].len() - 1);
        let (down, side) = match dir {
            NavInput::Up => (rows.len() - 1, 0),
            NavInput::Down => (1, 0),
            NavInput::Left => (0, rows[r].len() - 1),
            NavInput::Right => (0, 1),
            _ => return,
        };
        let to = (r + down) % rows.len();
        let index = if down == 0 {
            (i + side) % rows[r].len()
        } else {
            let x = Self::middle(&rows[r], i);
            (0..rows[to].len())
                .min_by(|&a, &b| {
                    let off = |k| (Self::middle(&rows[to], k) - x).abs();
                    off(a).total_cmp(&off(b))
                })
                .unwrap_or(0)
        };
        self.focus = Some((to, index));
    }

    /// Hit the focused key: what it types, if anything (Shift and the page key type nothing).
    pub fn press_focus(&mut self) -> Option<Typed> {
        self.show_focus();
        let (r, i) = self.focus?;
        let rows = self.rows();
        let key = rows[r][i.min(rows[r].len() - 1)].1;
        self.hit(key)
    }

    /// Shift for the next letter, or not after all.
    pub fn toggle_shift(&mut self) {
        self.shift = !self.shift;
    }

    /// `finger` lifted.
    pub fn release(&mut self, finger: u64) {
        self.held.retain(|(id, _)| *id != finger);
    }

    /// `dt` seconds passed: how many more characters a held Backspace deletes.
    pub fn tick(&mut self, dt: f32) -> usize {
        let deleting = self
            .held
            .iter()
            .any(|(_, key)| *key == Key::Type(Typed::Backspace));
        if !deleting {
            return 0;
        }
        self.repeat -= dt.clamp(0.0, 0.25);
        let mut n = 0;
        while self.repeat <= 0.0 {
            self.repeat += REPEAT.1;
            n += 1;
        }
        n
    }

    /// Every finger lifted: the app lost the focus, or the keyboard went away with a finger on it.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    /// Back to the letters, for the next text. A finger that was on a key is let go of: a held Backspace must not go on
    /// deleting in the next field.
    pub fn reset(&mut self) {
        (self.shift, self.symbols) = (false, false);
        self.focus = None;
        self.release_all();
    }

    /// Draw it over `screen`.
    pub fn draw(&self, screen: Rect, list: &mut DrawList) {
        let mut quad = |x, y, w, h, color| {
            let rect = Rect { x, y, w, h };
            list.quads.push(Quad {
                rect,
                color: Color(color),
            });
        };
        let area = Self::area(screen);
        quad(area.x, area.y, area.w, area.h, [0.035, 0.03, 0.055, 0.94]);
        quad(area.x, area.y, area.w, 4.0, [1.0, 0.5, 0.1, 1.0]);
        let rows = self.rows();
        let focused = self
            .focus
            .map(|(r, i)| rows[..r].iter().map(Vec::len).sum::<usize>() + i.min(rows[r].len() - 1));
        for (n, (cell, key)) in self.cells(screen).into_iter().enumerate() {
            let held = self.held.iter().any(|(_, k)| *k == key);
            let on = held || (key == Key::Shift && self.shift);
            let face = match key {
                _ if on => [1.0, 0.78, 0.2, 1.0],
                Key::Type(Typed::Enter) => [0.85, 0.3, 0.04, 1.0],
                Key::Type(Typed::Char(_)) => [0.13, 0.14, 0.24, 1.0],
                _ => [0.07, 0.07, 0.13, 1.0],
            };
            let (x, y) = (cell.x + GAP / 2.0, cell.y + GAP / 2.0);
            let (w, h) = (cell.w - GAP, cell.h - GAP);
            // The cap stands on its dark side, and sinks onto it under a finger.
            let sink = if held { 4.0 } else { 0.0 };
            // The gamepad's key stands in a white frame.
            if focused == Some(n) {
                quad(
                    x - GAP / 2.0,
                    y - GAP / 2.0,
                    w + GAP,
                    h + GAP,
                    [1.0, 1.0, 1.0, 1.0],
                );
            }
            quad(x, y, w, h, [0.0, 0.0, 0.0, 1.0]);
            quad(x, y + sink, w, h - 5.0, face);
            quad(x, y + sink, w, 3.0, face.map(|c| (c * 1.9 + 0.02).min(1.0)));
            let label: Cow<'static, str> = match key {
                Key::Type(Typed::Char(' ')) => "space".into(),
                Key::Type(Typed::Char(c)) => c.to_string().into(),
                Key::Type(Typed::Backspace) => "delete".into(),
                Key::Type(Typed::Enter) => "ENTER".into(),
                Key::Type(Typed::Close) => "cancel".into(),
                Key::Shift => "shift".into(),
                Key::Page if self.symbols => "abc".into(),
                Key::Page => "!?#".into(),
            };
            let size = if label.chars().count() == 1 {
                46.0
            } else {
                30.0
            };
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: cell.x + cell.w / 2.0,
                    y: y + sink + (h - 5.0 - size * 1.25) / 2.0,
                },
                text: label,
                size,
                color: Color(if on {
                    [0.05, 0.02, 0.05, 1.0]
                } else {
                    [1.0, 0.97, 0.88, 1.0]
                }),
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: -240.0,
        y: 0.0,
        w: 2400.0,
        h: 1080.0,
    };

    /// Tap the middle of the key that types `wanted`, on this page.
    fn tap(k: &mut TouchKeyboard, wanted: Key) -> Option<Typed> {
        let cells = k.cells(SCREEN);
        let (r, _) = cells.iter().find(|(_, key)| *key == wanted).expect("a key");
        let at = Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        };
        let typed = k.press(1, at, SCREEN).expect("on the keyboard");
        k.release(1);
        typed
    }

    /// Put a finger (id 1) on the key `wanted` and leave it there.
    fn tap_down(k: &mut TouchKeyboard, wanted: Key) -> Option<Typed> {
        let cells = k.cells(SCREEN);
        let (r, _) = cells.iter().find(|(_, key)| *key == wanted).expect("a key");
        let at = Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        };
        k.press(1, at, SCREEN).expect("on the keyboard")
    }

    #[test]
    fn an_address_is_typed_on_the_first_page() {
        let mut k = TouchKeyboard::default();
        for c in "tcp://0.tcp.eu-x.io:25600".chars() {
            assert_eq!(tap(&mut k, Key::Type(Typed::Char(c))), Some(Typed::Char(c)));
        }
        assert_eq!(tap(&mut k, Key::Type(Typed::Enter)), Some(Typed::Enter));
    }

    #[test]
    fn every_printable_ascii_character_can_be_typed() {
        let mut have = std::collections::BTreeSet::new();
        for (shift, symbols) in [(false, false), (true, false), (false, true)] {
            let k = TouchKeyboard {
                shift,
                symbols,
                ..TouchKeyboard::default()
            };
            have.extend(
                k.cells(SCREEN)
                    .into_iter()
                    .filter_map(|(_, key)| match key {
                        Key::Type(Typed::Char(c)) => Some(c),
                        _ => None,
                    }),
            );
        }
        let missing: String = (' '..='~').filter(|c| !have.contains(c)).collect();
        assert_eq!(missing, "`", "the back quote opens the console");
    }

    #[test]
    fn a_gamepad_walks_the_keys_and_types_them() {
        let mut k = TouchKeyboard::default();
        assert_eq!(k.press_focus(), Some(Typed::Char('q')));
        k.move_focus(NavInput::Right);
        assert_eq!(k.press_focus(), Some(Typed::Char('w')));
        k.move_focus(NavInput::Up);
        assert_eq!(k.press_focus(), Some(Typed::Char('2')));
        // Left from the first key goes to the last, and down and up wrap round the rows.
        k.move_focus(NavInput::Left);
        k.move_focus(NavInput::Left);
        assert_eq!(k.press_focus(), Some(Typed::Char('0')));
        k.move_focus(NavInput::Up);
        assert_eq!(k.press_focus(), Some(Typed::Enter));
        k.move_focus(NavInput::Down);
        assert_eq!(k.press_focus(), Some(Typed::Char('0')));
        // Shift under the thumb types nothing and makes the next letter a capital.
        k.focus = Some((3, 0));
        assert_eq!(k.press_focus(), None);
        k.move_focus(NavInput::Right);
        assert_eq!(k.press_focus(), Some(Typed::Char('Z')));
        let mut list = DrawList::default();
        k.draw(SCREEN, &mut list);
        let white = |q: &Quad| q.color == Color([1.0; 4]);
        assert_eq!(list.quads.iter().filter(|q| white(q)).count(), 1);
        k.reset();
        let mut list = DrawList::default();
        k.draw(SCREEN, &mut list);
        assert!(!list.quads.iter().any(white));
    }

    #[test]
    fn shift_is_for_one_letter() {
        let mut k = TouchKeyboard::default();
        assert_eq!(tap(&mut k, Key::Shift), None);
        assert_eq!(
            tap(&mut k, Key::Type(Typed::Char('H'))),
            Some(Typed::Char('H'))
        );
        assert_eq!(
            tap(&mut k, Key::Type(Typed::Char('i'))),
            Some(Typed::Char('i'))
        );
    }

    #[test]
    fn the_rows_are_full_and_stay_on_the_screen() {
        for symbols in [false, true] {
            let k = TouchKeyboard {
                symbols,
                ..TouchKeyboard::default()
            };
            for row in k.rows() {
                let wide: f32 = row.iter().map(|(w, _)| w).sum();
                assert!((wide - ROW).abs() < 1e-4, "{wide}");
            }
        }
    }

    #[test]
    fn a_finger_beside_it_is_not_its_own_and_one_on_its_rim_is() {
        let mut k = TouchKeyboard::default();
        assert_eq!(k.press(1, Vec2 { x: 900.0, y: 300.0 }, SCREEN), None);
        assert!(!k.owns(1));
        let corner = Vec2 {
            x: SCREEN.x + 1.0,
            y: 1079.0,
        };
        assert_eq!(k.press(1, corner, SCREEN), Some(Some(Typed::Close)));
        assert!(k.owns(1));
        k.release(1);
        assert!(!k.owns(1));
    }

    /// T03-146: a finger still on Backspace when the keyboard goes away (the field closed, the app lost the focus) must not
    /// delete in the next field.
    #[test]
    fn a_held_backspace_does_not_go_on_after_a_reset() {
        let mut k = TouchKeyboard::default();
        assert_eq!(
            tap_down(&mut k, Key::Type(Typed::Backspace)),
            Some(Typed::Backspace)
        );
        assert!(k.owns(1));
        k.reset();
        assert!(!k.owns(1), "the finger is let go of");
        assert_eq!((0..60).map(|_| k.tick(1.0 / 60.0)).sum::<usize>(), 0);
        // And a lost focus lets go of it as well.
        tap_down(&mut k, Key::Type(Typed::Backspace));
        k.release_all();
        assert!(!k.owns(1));
    }

    #[test]
    fn a_held_backspace_repeats_and_a_letter_does_not() {
        let mut k = TouchKeyboard::default();
        k.held.push((1, Key::Type(Typed::Char('a'))));
        assert_eq!(k.tick(0.2), 0);
        k.held[0].1 = Key::Type(Typed::Backspace);
        k.repeat = REPEAT.0;
        let deleted: usize = (0..60).map(|_| k.tick(1.0 / 60.0)).sum();
        assert!((7..=9).contains(&deleted), "{deleted} in a second");
    }
}
