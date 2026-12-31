//! The keyboard on the screen for a phone (T10-153, our own look): the lower part of the screen, five rows.
//!
//! The Android window of this app has no system keyboard, so every text field uses this one. It has three pages: the Latin
//! letters with the digits and what an address needs (`. : / -`), the Russian letters (T03-146) and the rest of ASCII; the page
//! key goes round them. Shift is for one letter.
//!
//! A key works when the finger lands, so fast typing with two thumbs loses nothing; Backspace repeats while it is held. The
//! owner asks [`TouchKeyboard::press`] what a finger typed and feeds it on as the keyboard events it already understands.
//!
//! For a finger (the touch controls on, [`crate::finger`]) a row is as tall as a thumb needs, the bottom row stands off the
//! edge where the system's home swipe begins and the outer keys off the sides where its Back swipe begins (T03-146); the
//! screens that show a text field above it ask [`TouchKeyboard::top`] where it begins.
//!
//! A letter that is held shows its other forms (`é è ê` over `e`, `ё є` over `е`): the finger slides to one and lifts, and it
//! takes the place of the letter that was typed when the finger landed (T10-200). Without them no French, Polish or Ukrainian
//! name could be typed. A gamepad has no such choice.
//!
//! A gamepad works it too (T10-012b): a focus walks the keys ([`TouchKeyboard::move_focus`]) and
//! [`TouchKeyboard::press_focus`] types the one it is on.

use std::borrow::Cow;

use crate::draw::{Color, DrawList, Quad, TextAlign, TextRun};
use crate::finger;
use crate::geometry::{Rect, Vec2};
use crate::l10n::StringTable;
use ss2_core::input::NavInput;

/// The share of the screen's height the keyboard takes, from the bottom: a text field in the middle stays visible. (For a
/// finger the rows are made as tall as a thumb needs instead, up to [`MOST`].)
const HEIGHT: f32 = 0.46;
/// Room around the keys, canvas units.
const MARGIN: f32 = 10.0;
/// Room between two keys, canvas units; a finger that lands there has hit the nearer key.
const GAP: f32 = 8.0;
/// A row is this many letters wide.
const ROW: f32 = 10.0;
/// How long Backspace is held before it repeats, and how often then, seconds.
const REPEAT: (f32, f32) = (0.45, 0.07);
/// The most of the screen's height a keyboard made for a finger takes: past it the rows give way (the field being typed in
/// must stay in view above it).
const MOST: f32 = 0.62;
/// For a finger: room under the bottom row and beside the outer keys, as a share of the least height a thumb needs
/// ([`finger::press`]), about 3 mm. The system's home swipe begins at the bottom edge and its Back swipe at the side edges
/// (T03-146): a thumb that lands on an edge key must not be taken for either.
const SAFE: f32 = 0.4;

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
    /// The clipboard's text goes in (T03-146); the field takes what it takes of it.
    Paste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Type(Typed),
    Shift,
    Page,
}

/// The pages of keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// The Latin letters.
    #[default]
    Latin,
    /// The Russian letters, without `Ё` and `Ъ`: a font of the game lacks each of them (`docs/re/fnt.md`).
    Cyrillic,
    /// The marks.
    Symbols,
}

/// The digits of the top row.
const DIGITS: &str = "1234567890";
/// The three rows of letters of each page, a row a line; the third stands between Shift and Backspace.
const LATIN: [&str; 3] = ["qwertyuiop", "asdfghjkl-", "zxcvbnm"];
const CYRILLIC: [&str; 3] = ["йцукенгшщзх", "фывапролджэ", "ячсмитьбю"];
const SYMBOLS: [&str; 3] = ["!?@#&()'\",", "+=*%$_;[]~", "<>|\\^{}"];

/// How long a letter is held before its other forms show, seconds.
const HOLD: f32 = 0.4;

/// A letter and its other forms (T10-200). Where a font of the game lacks one, the letter it is written with is drawn for it.
const FORMS: [(char, &str); 20] = [
    ('a', "äàáâãåąæ"),
    ('c', "çćč"),
    ('d', "ď"),
    ('e', "éèêëęě"),
    ('g', "ğ"),
    ('i', "íìîïı"),
    ('l', "ł"),
    ('n', "ñńň"),
    ('o', "öóòôõøőœ"),
    ('r', "ř"),
    ('s', "ßśšş"),
    ('t', "ť"),
    ('u', "üúùûůű"),
    ('y', "ýÿ"),
    ('z', "żźž"),
    ('е', "ёє"),
    ('г', "ґ"),
    ('и', "ії"),
    ('у', "ў"),
    ('ь', "ъ"),
];

/// The other forms of `letter`, in capitals for a capital.
pub(crate) fn forms(letter: char) -> Vec<char> {
    let one = |mut all: std::char::ToLowercase| all.next().filter(|_| all.next().is_none());
    let small = one(letter.to_lowercase()).unwrap_or(letter);
    let Some((_, forms)) = FORMS.iter().find(|(of, _)| *of == small) else {
        return Vec::new();
    };
    let capital = |c: char| match c {
        // The capital of the Turkish pair that `I` is not.
        'ı' => Some('İ'),
        // Two letters.
        'ß' => None,
        c => c.to_uppercase().next(),
    };
    if small == letter {
        forms.chars().collect()
    } else {
        forms.chars().filter_map(capital).collect()
    }
}

/// The forms of a letter that a finger is on.
#[derive(Clone, Debug)]
struct Choice {
    finger: u64,
    /// The letter as it was typed, then its other forms, and where each stands.
    cells: Vec<(Rect, char)>,
    /// How long the finger has been there.
    held: f32,
    picked: usize,
}

impl Choice {
    /// For `letter`, typed with the key `key` on `screen`: a row over the key that begins with the letter itself above the
    /// finger and goes to where there is more room.
    fn new(finger: u64, letter: char, key: Rect, screen: Rect) -> Option<Self> {
        let forms = forms(letter);
        if forms.is_empty() {
            return None;
        }
        let to_right = key.x + key.w / 2.0 < screen.x + screen.w / 2.0;
        let room = if to_right {
            screen.x + screen.w - key.x
        } else {
            key.x + key.w - screen.x
        };
        let w = key.w.min(room / (forms.len() + 1) as f32);
        let first = if to_right { key.x } else { key.x + key.w - w };
        let step = if to_right { w } else { -w };
        let cell = |i: usize| Rect {
            x: first + i as f32 * step,
            y: key.y - key.h,
            w,
            h: key.h,
        };
        let letters = std::iter::once(letter).chain(forms);
        Some(Self {
            finger,
            cells: letters.enumerate().map(|(i, c)| (cell(i), c)).collect(),
            held: 0.0,
            picked: 0,
        })
    }

    fn is_open(&self) -> bool {
        self.held >= HOLD
    }

    /// Whether `cell` lies under the row while it shows.
    fn covers(&self, cell: &Rect) -> bool {
        let over = |r: &Rect| {
            let across = r.x + 1.0 < cell.x + cell.w && cell.x + 1.0 < r.x + r.w;
            across && r.y + 1.0 < cell.y + cell.h && cell.y + 1.0 < r.y + r.h
        };
        self.is_open() && self.cells.iter().any(|(r, _)| over(r))
    }
}

/// How big the keyboard is for a screen: the whole keyboard and the room round the keys, canvas units.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    height: f32,
    top: f32,
    bottom: f32,
    side: f32,
}

/// The keyboard.
#[derive(Clone, Debug, Default)]
pub struct TouchKeyboard {
    shift: bool,
    page: Page,
    /// The letters it opens on: Latin, or Cyrillic where the game is played in Russian.
    home: Page,
    /// The field takes no Cyrillic letter (an address, a port): the page is not offered.
    latin_only: bool,
    /// The fingers on it.
    held: Vec<(u64, Key)>,
    /// Seconds until a held Backspace works again.
    repeat: f32,
    /// The row and key a gamepad is on, while one works the keyboard.
    focus: Option<(usize, usize)>,
    /// The other forms of the letter that was typed last, while its finger is down.
    choice: Option<Choice>,
    /// The language of the words on the keys (T10-209).
    strings: StringTable,
}

impl TouchKeyboard {
    /// The language of the words on the keys.
    pub fn set_strings(&mut self, strings: StringTable) {
        self.strings = strings;
    }

    /// How big it is on a screen `screen_h` canvas units high. Without a finger ([`finger::press`]) it is what it was: 46 % of
    /// the screen with room of 10 units around the keys. For a finger a row is as tall as [`finger::LEAST_MM`] (7 mm) and the
    /// keyboard no taller than [`MOST`] of the screen, with the safe room under it and beside it.
    fn shape(screen_h: f32) -> Shape {
        let Some(press) = finger::press() else {
            return Shape {
                height: screen_h * HEIGHT,
                top: MARGIN,
                bottom: MARGIN,
                side: MARGIN,
            };
        };
        let base = (screen_h * HEIGHT - 2.0 * MARGIN) / 5.0;
        let safe = press * SAFE;
        let want = (press * finger::LEAST_MM / finger::AIM_MM).max(base);
        let most = (screen_h * MOST - MARGIN - safe) / 5.0;
        let cell = want.min(most);
        Shape {
            height: 5.0 * cell + MARGIN + safe,
            top: MARGIN,
            bottom: safe,
            side: safe.max(MARGIN),
        }
    }

    /// What the keyboard covers of `screen`.
    #[must_use]
    pub fn area(screen: Rect) -> Rect {
        let h = Self::shape(screen.h).height;
        Rect {
            x: screen.x,
            y: screen.y + screen.h - h,
            w: screen.w,
            h,
        }
    }

    /// How far down a screen `screen_h` units high the keyboard begins: what a text field shown over it must stay above
    /// (T03-146).
    #[must_use]
    pub fn top(screen_h: f32) -> f32 {
        screen_h - Self::shape(screen_h).height
    }

    /// The page that shows now.
    #[must_use]
    pub fn page(&self) -> Page {
        self.page
    }

    /// Show `page` (for a still picture of one).
    pub fn set_page(&mut self, page: Page) {
        self.page = page;
    }

    /// The letters the keyboard opens on: Cyrillic for a game played in Russian, else Latin.
    pub fn set_home(&mut self, cyrillic: bool) {
        self.home = if cyrillic {
            Page::Cyrillic
        } else {
            Page::Latin
        };
        self.page = self.first_page();
    }

    /// Whether the field being typed in takes Latin letters only (a server's address, a port): the Cyrillic page is not
    /// offered then, and a field that was Cyrillic is Latin again. A new field starts on its first page.
    pub fn set_latin_only(&mut self, on: bool) {
        if self.latin_only != on {
            self.latin_only = on;
            self.page = self.first_page();
            self.shift = false;
        }
    }

    /// The page a field starts on.
    fn first_page(&self) -> Page {
        if self.latin_only {
            Page::Latin
        } else {
            self.home
        }
    }

    /// The pages the page key goes round, in order, from the first.
    fn order(&self) -> Vec<Page> {
        if self.latin_only {
            return vec![Page::Latin, Page::Symbols];
        }
        let other = if self.home == Page::Cyrillic {
            Page::Latin
        } else {
            Page::Cyrillic
        };
        vec![self.home, other, Page::Symbols]
    }

    /// The page the page key leads to.
    fn next_page(&self) -> Page {
        let order = self.order();
        let at = order.iter().position(|p| *p == self.page).unwrap_or(0);
        order[(at + 1) % order.len()]
    }

    /// Every key: how many letters wide it is and what it does.
    fn rows(&self) -> [Vec<(f32, Key)>; 5] {
        let (page, longest) = match self.page {
            Page::Latin => (LATIN, 10.0),
            Page::Cyrillic => (CYRILLIC, 11.0),
            Page::Symbols => (SYMBOLS, 10.0),
        };
        let width = ROW / longest;
        let letters = |row: &str| -> Vec<(f32, Key)> {
            row.chars()
                .map(|c| {
                    let c = if self.shift && c.is_alphabetic() {
                        c.to_uppercase().next().unwrap_or(c)
                    } else {
                        c
                    };
                    (width, Key::Type(Typed::Char(c)))
                })
                .collect()
        };
        // The digits and, far from the page key and from Enter, the key that drops the text: eleven keys.
        let narrow = ROW / 11.0;
        let mut first: Vec<(f32, Key)> = DIGITS
            .chars()
            .map(|c| (narrow, Key::Type(Typed::Char(c))))
            .collect();
        first.push((narrow, Key::Type(Typed::Close)));
        let mut fourth = letters(page[2]);
        let side = (ROW - fourth.len() as f32 * width) / 2.0;
        fourth.insert(0, (side, Key::Shift));
        fourth.push((side, Key::Type(Typed::Backspace)));
        let char = |w, c| (w, Key::Type(Typed::Char(c)));
        // A name in Russian has a hyphen and a comma; the colon and the slash are for addresses, which are Latin.
        let (one, two) = if self.page == Page::Cyrillic {
            ('-', ',')
        } else {
            (':', '/')
        };
        let fifth = vec![
            (1.4, Key::Page),
            (1.2, Key::Type(Typed::Paste)),
            char(0.9, one),
            char(0.9, two),
            char(2.6, ' '),
            char(0.9, '.'),
            (2.1, Key::Type(Typed::Enter)),
        ];
        [first, letters(page[0]), letters(page[1]), fourth, fifth]
    }

    /// Every key's cell (the gaps are part of it) on `screen`.
    fn cells(&self, screen: Rect) -> Vec<(Rect, Key)> {
        let area = Self::area(screen);
        let shape = Self::shape(screen.h);
        let unit = (area.w - 2.0 * shape.side) / ROW;
        let h = (area.h - shape.top - shape.bottom) / 5.0;
        let mut cells = Vec::with_capacity(48);
        for (i, row) in self.rows().into_iter().enumerate() {
            let mut x = area.x + shape.side;
            for (width, key) in row {
                let w = width * unit;
                let y = area.y + shape.top + i as f32 * h;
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
        let &(cell, key) = cells
            .iter()
            .find(|(r, _)| inside(r))
            .or_else(|| cells.iter().min_by(|a, b| off(&a.0).total_cmp(&off(&b.0))))?;
        self.held.push((finger, key));
        // A second finger types on: the letter under the first stays as it is.
        self.choice = match key {
            Key::Type(Typed::Char(c)) if !self.latin_only => Choice::new(finger, c, cell, screen),
            _ => None,
        };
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
                self.page = self.next_page();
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

    /// `finger` is at `at` now: it goes along the forms of the letter it holds.
    pub fn slide(&mut self, finger: u64, at: Vec2) {
        let Some(choice) = (self.choice.as_mut()).filter(|c| c.finger == finger && c.is_open())
        else {
            return;
        };
        let off = |i: &usize| {
            let r = choice.cells[*i].0;
            (r.x + r.w / 2.0 - at.x).abs()
        };
        choice.picked = (0..choice.cells.len())
            .min_by(|a, b| off(a).total_cmp(&off(b)))
            .unwrap_or(0);
    }

    /// `finger` lifted. The form of the letter it chose, which takes the place of the letter it typed when it landed; `None`
    /// when that one stays.
    pub fn release(&mut self, finger: u64) -> Option<char> {
        self.held.retain(|(id, _)| *id != finger);
        let choice = self.choice.take_if(|c| c.finger == finger)?;
        (choice.is_open() && choice.picked > 0).then(|| choice.cells[choice.picked].1)
    }

    /// `dt` seconds passed: how many more characters a held Backspace deletes.
    pub fn tick(&mut self, dt: f32) -> usize {
        if let Some(choice) = &mut self.choice {
            choice.held += dt.clamp(0.0, 0.25);
        }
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
        self.choice = None;
    }

    /// Back to the letters, for the next text. A finger that was on a key is let go of: a held Backspace must not go on
    /// deleting in the next field.
    pub fn reset(&mut self) {
        self.shift = false;
        self.page = self.first_page();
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
        quad(area.x, area.y, area.w, area.h, [0.035, 0.03, 0.055, 1.0]);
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
                Key::Type(Typed::Close) => [0.4, 0.07, 0.07, 1.0],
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
            let word = |english| crate::own_text::say(&self.strings, english);
            let label: Cow<'static, str> = match key {
                Key::Type(Typed::Char(' ')) => word("space"),
                Key::Type(Typed::Char(c)) => c.to_string().into(),
                Key::Type(Typed::Backspace) => word("delete"),
                Key::Type(Typed::Enter) => word("ENTER"),
                Key::Type(Typed::Close) => word("cancel"),
                Key::Type(Typed::Paste) => word("paste"),
                Key::Shift => "shift".into(),
                // The page it leads to.
                Key::Page => match self.next_page() {
                    Page::Latin => "abc".into(),
                    Page::Cyrillic => "\u{430}\u{431}\u{432}".into(),
                    Page::Symbols => "!?#".into(),
                },
            };
            // What the forms of a letter cover shows no label: the texts are drawn over all the areas.
            if self.choice.as_ref().is_some_and(|c| c.covers(&cell)) {
                continue;
            }
            // In the corner of a letter with other forms: the first of them.
            let form = match key {
                Key::Type(Typed::Char(c)) if !self.latin_only => forms(c).first().copied(),
                _ => None,
            };
            if let Some(form) = form.filter(|_| !on) {
                list.texts.push(TextRun {
                    pos: Vec2 {
                        x: x + w - 10.0,
                        y: y + sink + 5.0,
                    },
                    text: form.to_string().into(),
                    size: 24.0,
                    color: Color([0.62, 0.62, 0.74, 1.0]),
                    align: TextAlign::Right,
                    wrap: None,
                    spans: Vec::new(),
                });
            }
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
        let Some(choice) = self.choice.as_ref().filter(|c| c.is_open()) else {
            return;
        };
        for (i, (r, letter)) in choice.cells.iter().enumerate() {
            let (face, ink) = if i == choice.picked {
                ([1.0, 0.78, 0.2, 1.0], [0.05, 0.02, 0.05, 1.0])
            } else {
                ([0.24, 0.25, 0.4, 1.0], [1.0, 0.97, 0.88, 1.0])
            };
            let mut quad = |by: f32, color| {
                list.quads.push(Quad {
                    rect: Rect {
                        x: r.x + by,
                        y: r.y + by,
                        w: r.w - 2.0 * by,
                        h: r.h - 2.0 * by,
                    },
                    color: Color(color),
                });
            };
            quad(0.0, [1.0, 0.5, 0.1, 1.0]);
            quad(3.0, face);
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: r.x + r.w / 2.0,
                    y: r.y + (r.h - 54.0 * 1.25) / 2.0,
                },
                text: letter.to_string().into(),
                size: 54.0,
                color: Color(ink),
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

    /// The middle of the key that types `c`.
    fn middle_of(k: &TouchKeyboard, c: char) -> Vec2 {
        let cells = k.cells(SCREEN);
        let key = Key::Type(Typed::Char(c));
        let (r, _) = cells.iter().find(|(_, k)| *k == key).expect("a key");
        Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        }
    }

    /// T10-200: a letter that is held offers its other forms; the finger slides to one and lifts.
    #[test]
    fn a_held_letter_offers_its_other_forms() {
        // Each form of each letter of both pages, small and capital, is reached, and all of them are on the screen.
        let mut have = std::collections::BTreeSet::new();
        for (page, shift) in [
            (Page::Latin, false),
            (Page::Latin, true),
            (Page::Cyrillic, false),
            (Page::Cyrillic, true),
        ] {
            let fresh = TouchKeyboard {
                page,
                shift,
                ..TouchKeyboard::default()
            };
            for (_, key) in fresh.cells(SCREEN) {
                let Key::Type(Typed::Char(letter)) = key else {
                    continue;
                };
                for (i, form) in forms(letter).into_iter().enumerate() {
                    let mut k = fresh.clone();
                    let at = middle_of(&k, letter);
                    assert_eq!(k.press(1, at, SCREEN), Some(Some(Typed::Char(letter))));
                    k.tick(0.25);
                    k.tick(0.25);
                    let (r, c) = k.choice.as_ref().expect("a choice").cells[i + 1];
                    assert_eq!(c, form);
                    assert!(r.x >= SCREEN.x - 0.1 && r.x + r.w <= SCREEN.x + SCREEN.w + 0.1);
                    k.slide(
                        1,
                        Vec2 {
                            x: r.x + r.w / 2.0,
                            y: at.y,
                        },
                    );
                    assert_eq!(k.release(1), Some(form));
                    assert_eq!(k.release(1), None);
                    have.insert(form);
                }
            }
        }
        for c in "äöüßÄÖÜéèçÉñÑłśżŁěšřŘıİёъієїґЁЪІЄЇҐ".chars() {
            assert!(have.contains(&c), "{c}");
        }
    }

    /// T10-200: a tap, a slow tap, a second finger and an address type the letter alone.
    #[test]
    fn a_letter_stays_when_no_form_is_chosen() {
        let far = |at: Vec2| Vec2 {
            x: at.x + 500.0,
            ..at
        };
        let mut k = TouchKeyboard::default();
        let at = middle_of(&k, 'e');
        // A tap that slips.
        k.press(1, at, SCREEN);
        k.slide(1, far(at));
        assert_eq!(k.release(1), None);
        // A slow tap.
        k.press(1, at, SCREEN);
        (0..60).for_each(|_| assert_eq!(k.tick(1.0 / 60.0), 0));
        k.slide(1, at);
        assert_eq!(k.release(1), None);
        // The other thumb typed on.
        k.press(1, at, SCREEN);
        k.tick(0.25);
        k.press(2, middle_of(&k, 'q'), SCREEN);
        k.tick(0.25);
        k.slide(1, far(at));
        assert_eq!(k.release(1), None);
        k.release(2);
        // The keyboard went away.
        k.press(1, at, SCREEN);
        k.tick(0.25);
        k.tick(0.25);
        k.release_all();
        assert_eq!(k.release(1), None);
        // An address.
        k.set_latin_only(true);
        k.press(1, at, SCREEN);
        k.tick(0.25);
        k.tick(0.25);
        k.slide(1, far(at));
        assert_eq!(k.release(1), None);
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
        for (shift, page) in [
            (false, Page::Latin),
            (true, Page::Latin),
            (false, Page::Symbols),
        ] {
            let k = TouchKeyboard {
                shift,
                page,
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
        // Left from the first key goes to the last (the key that drops the text ends the top row), and down and up wrap round
        // the rows.
        k.move_focus(NavInput::Left);
        assert_eq!(k.press_focus(), Some(Typed::Char('1')));
        k.move_focus(NavInput::Left);
        assert_eq!(k.press_focus(), Some(Typed::Close));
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

    /// T03-146: Russian is typed on a page of its own, with capitals, a hyphen and a comma, and without the two letters a font of
    /// the game lacks.
    #[test]
    fn the_russian_page_types_the_letters_and_leaves_out_the_two_a_font_lacks() {
        let mut k = TouchKeyboard::default();
        // Latin, then Russian, then the marks, and round.
        assert_eq!(tap(&mut k, Key::Page), None);
        assert_eq!(k.page, Page::Cyrillic);
        let letters = |k: &TouchKeyboard| -> String {
            k.cells(SCREEN)
                .into_iter()
                .filter_map(|(_, key)| match key {
                    Key::Type(Typed::Char(c)) if c.is_alphabetic() => Some(c),
                    _ => None,
                })
                .collect()
        };
        let small = letters(&k);
        let all: String = ('\u{430}'..='\u{44f}').collect();
        let mut have: Vec<char> = small.chars().collect();
        have.sort_unstable();
        // Every letter of the alphabet but \u{44a} (the hard sign) is a key, and \u{451} is none.
        let want: Vec<char> = all.chars().filter(|c| *c != '\u{44a}').collect();
        assert_eq!(have, want);
        assert!(!small.contains('\u{451}') && !small.contains('\u{44a}'));
        assert_eq!(
            tap(&mut k, Key::Type(Typed::Char('\u{439}'))),
            Some(Typed::Char('\u{439}'))
        );
        // One capital.
        assert_eq!(tap(&mut k, Key::Shift), None);
        assert_eq!(
            tap(&mut k, Key::Type(Typed::Char('\u{42f}'))),
            Some(Typed::Char('\u{42f}'))
        );
        assert_eq!(letters(&k), small, "small again");
        // A hyphen and a comma are on it; the colon and the slash (addresses) are not.
        for c in ['-', ',', '.', ' '] {
            tap(&mut k, Key::Type(Typed::Char(c)));
        }
        assert!(
            !k.cells(SCREEN)
                .iter()
                .any(|(_, key)| matches!(key, Key::Type(Typed::Char(':' | '/'))))
        );
        assert_eq!(tap(&mut k, Key::Page), None);
        assert_eq!(k.page, Page::Symbols);
        assert_eq!(tap(&mut k, Key::Page), None);
        assert_eq!(k.page, Page::Latin);
    }

    /// T03-146: a game in Russian opens on the Russian letters, with the Latin ones one tap away; a field that takes only
    /// Latin letters (an address) has no Russian page, and the next field starts on the home page again.
    #[test]
    fn the_home_page_follows_the_language_and_an_address_stays_latin() {
        let mut k = TouchKeyboard::default();
        k.set_home(true);
        assert_eq!(k.page, Page::Cyrillic);
        tap(&mut k, Key::Page);
        assert_eq!(k.page, Page::Latin, "the Latin letters are one tap away");
        tap(&mut k, Key::Page);
        assert_eq!(k.page, Page::Symbols);
        tap(&mut k, Key::Page);
        assert_eq!(k.page, Page::Cyrillic);
        k.reset();
        assert_eq!(k.page, Page::Cyrillic);
        // An address: Latin and the marks only.
        k.set_latin_only(true);
        assert_eq!(k.page, Page::Latin);
        tap(&mut k, Key::Page);
        assert_eq!(k.page, Page::Symbols);
        tap(&mut k, Key::Page);
        assert_eq!(k.page, Page::Latin);
        k.reset();
        assert_eq!(k.page, Page::Latin);
        // The next field is a name again.
        k.set_latin_only(false);
        assert_eq!(k.page, Page::Cyrillic);
        k.set_home(false);
        assert_eq!(k.page, Page::Latin);
    }

    /// T03-146: the key that drops all the text is as far from the page key (and from Enter) as the keyboard allows, so
    /// that a thumb that slips while it changes the page cannot lose a long address; the paste key types what it says.
    #[test]
    fn the_key_that_drops_the_text_is_far_from_the_page_key_and_enter() {
        let k = TouchKeyboard::default();
        let cells = k.cells(SCREEN);
        let of = |wanted: Key| cells.iter().find(|(_, key)| *key == wanted).unwrap().0;
        let (close, page, enter) = (
            of(Key::Type(Typed::Close)),
            of(Key::Page),
            of(Key::Type(Typed::Enter)),
        );
        let middle = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        for other in [page, enter] {
            let (a, b) = (middle(close), middle(other));
            let apart = (a.0 - b.0).hypot(a.1 - b.1);
            assert!(apart > 3.0 * close.h, "{close:?} is near {other:?}");
        }
        // It is a corner: nothing is above it or to its right.
        assert!(
            cells
                .iter()
                .all(|(r, _)| r.y + 1.0 >= close.y && r.x <= close.x + 1.0)
        );
        let mut k = TouchKeyboard::default();
        assert_eq!(
            tap(&mut k, Key::Type(Typed::Paste)),
            Some(Typed::Paste),
            "a paste key is there"
        );
    }

    /// T03-146: for a finger every row is as tall as the project's least size for a thumb, the bottom row stands off the edge
    /// and the outer keys off the sides, and the keyboard leaves room for the field above it; without a finger nothing is as it
    /// was changed but the keys.
    #[test]
    fn for_a_finger_the_rows_are_seven_millimetres_and_off_the_edges() {
        // A phone of 446 pixels to the inch with a canvas of 1.13 pixels to the unit: 7.5 mm are 116 units.
        let press = finger::units_of_mm(finger::AIM_MM, 446.0, 1220.0 / 1080.0);
        let least = finger::units_of_mm(finger::LEAST_MM, 446.0, 1220.0 / 1080.0);
        assert!((press - 116.6).abs() < 0.5, "{press}");
        let before = TouchKeyboard::area(SCREEN);
        assert!(
            (before.h - 0.46 * 1080.0).abs() < 1e-3,
            "no finger, no change"
        );
        let k = TouchKeyboard::default();
        let plain = k.cells(SCREEN);
        assert!(plain[0].0.h < least, "the old rows were under 7 mm");
        finger::with_press(Some(press), || {
            let area = TouchKeyboard::area(SCREEN);
            let cells = k.cells(SCREEN);
            for (r, key) in &cells {
                assert!(
                    r.h >= least - 1e-3,
                    "{key:?} is {} units, 7 mm are {least}",
                    r.h
                );
            }
            // The bottom row stands off the edge by the room for the home swipe, the outer keys off the sides.
            let bottom = cells.iter().map(|(r, _)| r.y + r.h).fold(0.0, f32::max);
            let screen_bottom = SCREEN.y + SCREEN.h;
            assert!(
                screen_bottom - bottom >= 0.35 * press,
                "{}",
                screen_bottom - bottom
            );
            let (left, right) = cells.iter().fold((f32::MAX, f32::MIN), |(l, r), (c, _)| {
                (l.min(c.x), r.max(c.x + c.w))
            });
            assert!(left - SCREEN.x >= 0.35 * press && SCREEN.x + SCREEN.w - right >= 0.35 * press);
            // It does not take more than the share of the screen, and the field over it is told where it begins.
            assert!(area.h <= 0.62 * SCREEN.h + 1e-3);
            assert!((TouchKeyboard::top(SCREEN.h) - area.y).abs() < 1e-3);
            // A finger on the bottom edge is still on a key.
            let mut k = TouchKeyboard::default();
            let edge = Vec2 {
                x: SCREEN.x + SCREEN.w / 2.0,
                y: SCREEN.y + SCREEN.h - 1.0,
            };
            assert_eq!(k.press(1, edge, SCREEN), Some(Some(Typed::Char(' '))));
        });
        // A very dense screen is held to the share, the rows giving way.
        finger::with_press(Some(300.0), || {
            let area = TouchKeyboard::area(SCREEN);
            assert!(area.h <= 0.62 * SCREEN.h + 1e-3, "{}", area.h);
        });
        assert_eq!(TouchKeyboard::area(SCREEN), before);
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
        for page in [Page::Latin, Page::Cyrillic, Page::Symbols] {
            let k = TouchKeyboard {
                page,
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
        // The corner at the bottom left is the page key's, the one at the top right drops the text.
        let corner = Vec2 {
            x: SCREEN.x + 1.0,
            y: 1079.0,
        };
        assert_eq!(k.press(1, corner, SCREEN), Some(None));
        assert_eq!(k.page, Page::Cyrillic);
        k.release(1);
        let top = TouchKeyboard::area(SCREEN);
        let corner = Vec2 {
            x: SCREEN.x + SCREEN.w - 1.0,
            y: top.y + 1.0,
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
