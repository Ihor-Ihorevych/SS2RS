//! The level picker: a scrolling list of levels grouped under headers, driven by [`UiInput`]
//! and drawn into a [`DrawList`] on the placeholder skin (slice of T10-004 for the playable MVP).
//!
//! The app fills it from the install's levels and acts on the [`PickerCommand`] it returns.
//!
//! ```
//! use ss2_core::input::NavInput;
//! use ss2_ui::level_select::{LevelPicker, PickerCommand, PickerEntry};
//! use ss2_ui::UiInput;
//!
//! let mut picker = LevelPicker::new(vec![
//!     PickerEntry::new("1_1_jungle", "01_mdigbo", "Jungle"),
//!     PickerEntry::new("1_2_village", "01_mdigbo", "Village"),
//! ]);
//! picker.handle(UiInput::Nav(NavInput::Down));
//! assert_eq!(
//!     picker.handle(UiInput::Nav(NavInput::Activate)),
//!     Some(PickerCommand::Start("1_2_village".to_string()))
//! );
//! ```

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::draw::{Color, DrawList, Quad, TextAlign, TextRun};
use crate::finger;
use crate::geometry::{CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;
use crate::side_actions::{draw_finger_back, finger_back};
use crate::theme;

/// Width of the list.
pub const LIST_W: f32 = 1100.0;
/// Top of the first visible row.
pub const LIST_TOP: f32 = 200.0;
/// Height of one row.
pub const ROW_H: f32 = 48.0;
/// Gap between rows.
pub const ROW_GAP: f32 = 8.0;
/// How many rows fit on screen at once.
pub const VISIBLE_ROWS: usize = 13;

const HEADER: Color = Color([0.65, 0.65, 0.70, 1.0]);
const HINT: Color = Color([0.55, 0.55, 0.60, 1.0]);

/// One level the player can pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerEntry {
    /// What [`PickerCommand::Start`] returns.
    pub id: String,
    /// Header the level is listed under; consecutive entries with the same group share one.
    pub group: String,
    /// What the row shows; the id when empty.
    pub label: String,
}

impl PickerEntry {
    /// An entry.
    pub fn new(id: &str, group: &str, label: &str) -> Self {
        Self {
            id: id.to_string(),
            group: group.to_string(),
            label: label.to_string(),
        }
    }
}

/// What the app must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerCommand {
    /// Load the level with this id.
    Start(String),
    /// Close the picker.
    Back,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Header(String),
    Level(usize),
}

/// The picker's state.
#[derive(Clone, Debug)]
pub struct LevelPicker {
    entries: Vec<PickerEntry>,
    rows: Vec<Row>,
    /// Index into `rows` of the focused level row; `None` without levels.
    focus: Option<usize>,
    /// First visible row.
    scroll: usize,
    /// Row under a pointer press, if any.
    pressed: Option<usize>,
    /// The press landed on [`finger_back`].
    pressed_back: bool,
    /// While the scroll bar's thumb is dragged: how far below the thumb's top it was grabbed.
    dragging: Option<f32>,
    /// Wheel movement not yet turned into whole rows (trackpads send fractions of a notch).
    wheel_rest: f32,
    /// A sentence for the player over the list, such as why the last level did not load (T03-102).
    note: Option<String>,
    /// The player has a pad in his hands: the last line names its buttons ([`LevelPicker::set_pad`]).
    pad: bool,
}

/// The longest note, in characters: one line at its size between the heading and the list.
const NOTE_CHARS: usize = 110;

/// Rows the list moves per wheel notch.
pub const ROWS_PER_NOTCH: f32 = 3.0;

impl LevelPicker {
    /// A picker over `entries`, in the given order, with the first level focused.
    pub fn new(entries: Vec<PickerEntry>) -> Self {
        let mut rows = Vec::with_capacity(entries.len() + 8);
        let mut group: Option<&str> = None;
        for (i, e) in entries.iter().enumerate() {
            if group != Some(e.group.as_str()) {
                rows.push(Row::Header(e.group.clone()));
                group = Some(e.group.as_str());
            }
            rows.push(Row::Level(i));
        }
        let focus = rows.iter().position(|r| matches!(r, Row::Level(_)));
        let mut picker = Self {
            entries,
            rows,
            focus,
            scroll: 0,
            pressed: None,
            pressed_back: false,
            dragging: None,
            wheel_rest: 0.0,
            note: None,
            pad: false,
        };
        picker.keep_focus_visible();
        picker
    }

    /// Show `text` over the list, one line of it (T03-102).
    pub fn set_note(&mut self, text: &str) {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.note = Some(if line.chars().count() > NOTE_CHARS {
            line.chars()
                .take(NOTE_CHARS - 3)
                .chain("...".chars())
                .collect()
        } else {
            line
        });
    }

    /// The sentence over the list, if any.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Whether the line at the bottom names the buttons of a pad instead of the keys.
    pub fn set_pad(&mut self, pad: bool) {
        self.pad = pad;
    }

    /// The focused level's id.
    pub fn focused(&self) -> Option<&str> {
        match self.rows.get(self.focus?)? {
            Row::Level(i) => Some(self.entries[*i].id.as_str()),
            Row::Header(_) => None,
        }
    }

    /// Focus the level `id` (for example the one played last) and scroll to it; `false` if
    /// there is no such level.
    pub fn select(&mut self, id: &str) -> bool {
        let found = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::Level(i) if self.entries[*i].id == id));
        if found.is_some() {
            self.focus = found;
            self.keep_focus_visible();
        }
        found.is_some()
    }

    /// The first visible row.
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// React to one input.
    pub fn handle(&mut self, input: UiInput) -> Option<PickerCommand> {
        match input {
            UiInput::Nav(NavInput::Back) => return Some(PickerCommand::Back),
            UiInput::Nav(NavInput::Activate) => return self.start_focused(),
            UiInput::Nav(NavInput::Down) => self.step(1, true),
            UiInput::Nav(NavInput::Up) => self.step(-1, true),
            UiInput::Nav(NavInput::Right) => self.page(1),
            UiInput::Nav(NavInput::Left) => self.page(-1),
            UiInput::PointerMoved(p) => {
                if let Some(grab) = self.dragging {
                    self.drag_thumb_to(p.y - grab);
                } else if let Some(row) = self.level_row_at(p) {
                    self.focus = Some(row);
                }
            }
            UiInput::PointerPressed(p) => {
                if let Some(thumb) = self.thumb().filter(|_| self.track_hit(p)) {
                    // On the thumb: grab it where it was pressed. On the track: centre the
                    // thumb on the pointer and grab it there.
                    let grab = if (thumb.y..thumb.y + thumb.h).contains(&p.y) {
                        p.y - thumb.y
                    } else {
                        thumb.h / 2.0
                    };
                    self.dragging = Some(grab);
                    self.drag_thumb_to(p.y - grab);
                    return None;
                }
                self.pressed_back = finger_back().is_some_and(|r| r.contains(p));
                self.pressed = self.level_row_at(p);
                if self.pressed.is_some() {
                    self.focus = self.pressed;
                }
            }
            UiInput::PointerReleased(p) => {
                if self.dragging.take().is_some() {
                    return None;
                }
                let pressed = self.pressed.take();
                if std::mem::take(&mut self.pressed_back)
                    && finger_back().is_some_and(|r| r.contains(p))
                {
                    return Some(PickerCommand::Back);
                }
                if pressed.is_some() && pressed == self.level_row_at(p) {
                    return self.start_focused();
                }
            }
        }
        None
    }

    /// Scroll by a mouse wheel or trackpad: `lines` notches, positive away from the user (up the
    /// list). The focus stays where it is; the pointer or a key brings it back into view.
    pub fn wheel(&mut self, lines: f32) {
        if !lines.is_finite() {
            return;
        }
        self.wheel_rest -= lines * ROWS_PER_NOTCH;
        let rows = self.wheel_rest.trunc();
        self.wheel_rest -= rows;
        self.scroll_to(self.scroll as isize + rows as isize);
    }

    /// Scroll by a finger dragging the list (T03-051): the rows follow it, `canvas_dy` canvas units down when positive.
    pub fn pan(&mut self, canvas_dy: f32) {
        self.wheel(canvas_dy / (pitch() * ROWS_PER_NOTCH));
    }

    /// Whether the last press took the scroll bar's thumb (a finger on it drags the bar, it does not pan the list).
    pub fn scrollbar_grabbed(&self) -> bool {
        self.dragging.is_some()
    }

    /// The largest first visible row.
    fn max_scroll(&self) -> usize {
        self.rows.len().saturating_sub(visible())
    }

    fn scroll_to(&mut self, row: isize) {
        self.scroll = row.clamp(0, self.max_scroll() as isize) as usize;
    }

    /// The scroll bar's track, when the list does not fit.
    fn track(&self) -> Option<Rect> {
        (self.rows.len() > visible()).then(|| Rect {
            x: (CANVAS_W - LIST_W) / 2.0 + LIST_W + 16.0,
            y: LIST_TOP,
            w: 8.0,
            h: list_height(),
        })
    }

    /// The scroll bar's thumb, when the list does not fit.
    fn thumb(&self) -> Option<Rect> {
        let track = self.track()?;
        let n = self.rows.len() as f32;
        Some(Rect {
            y: track.y + track.h * self.scroll as f32 / n,
            h: track.h * visible() as f32 / n,
            ..track
        })
    }

    /// Whether `p` presses the scroll bar: the thin track widened to an easy target.
    fn track_hit(&self, p: Vec2) -> bool {
        // A finger drags the rows themselves; the bar only shows where they are.
        !finger::on()
            && self.track().is_some_and(|t| {
                Rect {
                    x: t.x - 16.0,
                    w: t.w + 32.0,
                    ..t
                }
                .contains(p)
            })
    }

    /// Scroll so the thumb's top is at canvas height `top`.
    fn drag_thumb_to(&mut self, top: f32) {
        let Some(track) = self.track() else { return };
        let row = ((top - track.y) / track.h * self.rows.len() as f32).round();
        if row.is_finite() {
            self.scroll_to(row as isize);
        }
    }

    /// Append this frame's quads and texts to `out`.
    pub fn draw(&self, out: &mut DrawList) {
        out.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: 100.0,
            },
            text: Cow::Borrowed("Choose a level"),
            size: 56.0,
            color: theme::TEXT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
        if let Some(note) = &self.note {
            out.texts.push(TextRun {
                pos: Vec2 {
                    x: CANVAS_W / 2.0,
                    y: LIST_TOP - 38.0,
                },
                text: Cow::Owned(note.clone()),
                size: 28.0,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
        if self.focus.is_none() {
            out.texts.push(TextRun {
                pos: Vec2 {
                    x: CANVAS_W / 2.0,
                    y: LIST_TOP + ROW_H,
                },
                text: Cow::Borrowed("No levels found in the game data"),
                size: 36.0,
                color: HINT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
        for (slot, row) in self
            .rows
            .iter()
            .enumerate()
            .skip(self.scroll)
            .take(visible())
        {
            let rect = row_rect(slot - self.scroll);
            // The words stay as they were, in the middle of a taller row.
            let inset = (rect.h - ROW_H) / 2.0;
            match row {
                Row::Header(name) => out.texts.push(TextRun {
                    pos: Vec2 {
                        x: rect.x,
                        y: rect.y + 10.0 + inset,
                    },
                    text: Cow::Owned(name.clone()),
                    size: 30.0,
                    color: HEADER,
                    align: TextAlign::Left,
                    wrap: None,
                    spans: Vec::new(),
                }),
                Row::Level(i) => {
                    let focused = self.focus == Some(slot);
                    out.quads.push(Quad {
                        rect,
                        color: if focused { theme::FOCUSED } else { theme::IDLE },
                    });
                    let e = &self.entries[*i];
                    let label = if e.label.is_empty() { &e.id } else { &e.label };
                    out.texts.push(TextRun {
                        pos: Vec2 {
                            x: rect.x + 24.0,
                            y: rect.y + 8.0 + inset,
                        },
                        text: Cow::Owned(label.clone()),
                        size: 32.0,
                        color: theme::TEXT,
                        align: TextAlign::Left,
                        wrap: None,
                        spans: Vec::new(),
                    });
                }
            }
        }
        // A scroll bar when the list does not fit.
        if let (Some(track), Some(thumb)) = (self.track(), self.thumb()) {
            out.quads.push(Quad {
                rect: track,
                color: theme::TRACK,
            });
            out.quads.push(Quad {
                rect: thumb,
                color: theme::TRACK_FILL,
            });
        }
        out.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: LIST_TOP + list_height() + 24.0,
            },
            text: Cow::Borrowed(if self.pad {
                "A: play    Left/Right: a page    B: back"
            } else if finger::on() {
                "Tap a level to play it, drag the list to see the others."
            } else {
                "Enter: play    Left/Right or wheel: scroll    Esc or right button: back"
            }),
            size: 28.0,
            color: HINT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
        draw_finger_back(out);
    }

    fn start_focused(&self) -> Option<PickerCommand> {
        self.focused()
            .map(|id| PickerCommand::Start(id.to_string()))
    }

    /// Move to the next level row in direction `dir`, wrapping around if `wrap`.
    fn step(&mut self, dir: isize, wrap: bool) {
        let Some(start) = self.focus else { return };
        let n = self.rows.len() as isize;
        let mut i = start as isize;
        loop {
            i += dir;
            if !(0..n).contains(&i) {
                if !wrap {
                    return;
                }
                i = i.rem_euclid(n);
            }
            if i as usize == start {
                return;
            }
            if matches!(self.rows[i as usize], Row::Level(_)) {
                self.focus = Some(i as usize);
                self.keep_focus_visible();
                return;
            }
        }
    }

    /// Move about one screen of levels in direction `dir`, stopping at the ends.
    fn page(&mut self, dir: isize) {
        for _ in 0..visible() - 1 {
            self.step(dir, false);
        }
    }

    /// Scroll so the focused row, and the header right above it, are on screen.
    fn keep_focus_visible(&mut self) {
        let Some(f) = self.focus else { return };
        let top = if f > 0 && matches!(self.rows[f - 1], Row::Header(_)) {
            f - 1
        } else {
            f
        };
        if top < self.scroll {
            self.scroll = top;
        } else if f >= self.scroll + visible() {
            self.scroll = f + 1 - visible();
        }
    }

    /// Where a tap at `p` goes (T03-072): a near miss of the list counts for its nearest level, up to `reach`
    /// canvas units. The scroll bar and a drag of it are as they were.
    pub fn snap_tap(&self, p: Vec2, reach: f32) -> Vec2 {
        if self.dragging.is_some() || self.track_hit(p) {
            return p;
        }
        let rows = (self.scroll..self.rows.len().min(self.scroll + visible()))
            .filter(|&i| matches!(self.rows[i], Row::Level(_)))
            .map(|i| row_rect(i - self.scroll));
        crate::tap_snap::snap(p, reach, rows, &[])
    }

    /// The level row drawn under canvas point `p`.
    fn level_row_at(&self, p: Vec2) -> Option<usize> {
        (self.scroll..self.rows.len().min(self.scroll + visible())).find(|&i| {
            matches!(self.rows[i], Row::Level(_)) && row_rect(i - self.scroll).contains(p)
        })
    }
}

/// Where visible slot `slot` is drawn.
fn row_rect(slot: usize) -> Rect {
    Rect {
        x: (CANVAS_W - LIST_W) / 2.0,
        y: LIST_TOP + slot as f32 * pitch(),
        w: LIST_W,
        h: finger::row_height(ROW_H + ROW_GAP, ROW_H),
    }
}

/// From one row to the next: a finger needs taller rows (T03-106).
fn pitch() -> f32 {
    finger::pitch(ROW_H + ROW_GAP)
}

/// How many rows are in view: fewer for a finger, whose rows are taller.
fn visible() -> usize {
    finger::rows(VISIBLE_ROWS, ROW_H + ROW_GAP, 3)
}

/// Height of all visible slots.
fn list_height() -> f32 {
    visible() as f32 * pitch() - ROW_GAP
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(n: usize) -> Vec<PickerEntry> {
        (0..n)
            .map(|i| {
                let group = format!("{:02}_episode", i / 5 + 1);
                PickerEntry::new(&format!("level_{i:02}"), &group, &format!("Level {i}"))
            })
            .collect()
    }

    fn nav(p: &mut LevelPicker, n: NavInput) -> Option<PickerCommand> {
        p.handle(UiInput::Nav(n))
    }

    #[test]
    fn a_note_stands_between_the_heading_and_the_list_on_one_line() {
        let mut p = LevelPicker::new(vec![PickerEntry::new("a", "g", "A")]);
        let before = drawn(&p).texts.len();
        p.set_note("Jungle could not be loaded:\n  the file is   damaged");
        assert_eq!(
            p.note(),
            Some("Jungle could not be loaded: the file is damaged")
        );
        let list = drawn(&p);
        assert_eq!(list.texts.len(), before + 1);
        let note = (list.texts.iter())
            .find(|t| t.text.starts_with("Jungle could"))
            .expect("the note is drawn");
        assert!(note.pos.y > 100.0 + 56.0 && note.pos.y + note.size <= LIST_TOP);
        p.set_note(&"x".repeat(500));
        assert_eq!(p.note().map(str::len), Some(NOTE_CHARS));
    }

    fn drawn(p: &LevelPicker) -> DrawList {
        let mut out = DrawList::default();
        p.draw(&mut out);
        out
    }

    fn centre(r: Rect) -> Vec2 {
        Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        }
    }

    fn texts(d: &DrawList) -> Vec<String> {
        d.texts.iter().map(|t| t.text.to_string()).collect()
    }

    #[test]
    fn the_first_level_is_focused_and_activate_starts_it() {
        let mut p = LevelPicker::new(entries(3));
        assert_eq!(p.focused(), Some("level_00"));
        assert_eq!(
            nav(&mut p, NavInput::Activate),
            Some(PickerCommand::Start("level_00".to_string()))
        );
        assert_eq!(nav(&mut p, NavInput::Back), Some(PickerCommand::Back));
    }

    #[test]
    fn focus_moves_over_levels_skipping_headers_and_wraps() {
        let mut p = LevelPicker::new(entries(7)); // groups of 5 and 2
        for i in 1..7 {
            assert_eq!(nav(&mut p, NavInput::Down), None);
            assert_eq!(p.focused(), Some(format!("level_{i:02}").as_str()));
        }
        nav(&mut p, NavInput::Down);
        assert_eq!(p.focused(), Some("level_00"), "wraps to the first");
        nav(&mut p, NavInput::Up);
        assert_eq!(p.focused(), Some("level_06"), "wraps to the last");
    }

    #[test]
    fn the_wheel_scrolls_within_the_list_and_keeps_fractions() {
        let mut p = LevelPicker::new(entries(40)); // 40 levels + 8 headers = 48 rows
        p.wheel(-1.0); // towards the user: down the list
        assert_eq!(p.scroll(), 3);
        p.wheel(-0.5);
        p.wheel(-0.5);
        assert_eq!(p.scroll(), 6, "two half notches make one");
        p.wheel(-100.0);
        assert_eq!(p.scroll(), 48 - VISIBLE_ROWS, "stops at the end");
        p.wheel(100.0);
        assert_eq!(p.scroll(), 0, "stops at the top");
        p.wheel(f32::NAN);
        assert_eq!(p.scroll(), 0);
        assert_eq!(p.focused(), Some("level_00"), "the focus stays");
        // A list that fits never scrolls.
        let mut short = LevelPicker::new(entries(3));
        short.wheel(-5.0);
        assert_eq!(short.scroll(), 0);
    }

    #[test]
    fn a_finger_dragging_the_list_moves_the_rows_with_it() {
        let mut p = LevelPicker::new(entries(40));
        let pitch = ROW_H + ROW_GAP;
        // The finger moves up the screen (negative): the content goes up, the list scrolls down, one row a pitch.
        p.pan(-3.0 * pitch);
        assert_eq!(p.scroll(), 3);
        // Small moves add up instead of being lost.
        for _ in 0..4 {
            p.pan(-pitch / 4.0);
        }
        assert_eq!(p.scroll(), 4);
        p.pan(2.0 * pitch);
        assert_eq!(p.scroll(), 2, "down again");
        p.pan(1.0e6);
        assert_eq!(p.scroll(), 0, "stops at the top");
        assert!(!p.scrollbar_grabbed());
        let track = p.track().unwrap();
        p.handle(UiInput::PointerPressed(Vec2 {
            x: track.x + track.w / 2.0,
            y: track.y + 5.0,
        }));
        assert!(p.scrollbar_grabbed(), "a press on the bar is the bar's");
    }

    #[test]
    fn the_scroll_bar_drags_and_jumps_and_a_drag_never_starts_a_level() {
        let mut p = LevelPicker::new(entries(40));
        let track = p.track().unwrap();
        let x = track.x + track.w / 2.0;
        // Grab the thumb at its top and drag half the track down.
        let grab = Vec2 {
            x,
            y: track.y + 1.0,
        };
        assert_eq!(p.handle(UiInput::PointerPressed(grab)), None);
        p.handle(UiInput::PointerMoved(Vec2 {
            x: x + 300.0, // straying sideways keeps the drag
            y: grab.y + track.h / 2.0,
        }));
        assert_eq!(p.scroll(), 24);
        // Released over a level row: still no start.
        assert_eq!(
            p.handle(UiInput::PointerReleased(centre(row_rect(3)))),
            None
        );
        // Moving afterwards hovers rows again instead of scrolling.
        p.handle(UiInput::PointerMoved(Vec2 { x, y: track.y }));
        assert_eq!(p.scroll(), 24);
        // A press on the track below the thumb centres the thumb there; the bottom end clamps.
        p.handle(UiInput::PointerPressed(Vec2 {
            x: x + 12.0, // the target is wider than the drawn track
            y: track.y + track.h - 1.0,
        }));
        p.handle(UiInput::PointerReleased(Vec2 { x, y: track.y }));
        assert_eq!(p.scroll(), 48 - VISIBLE_ROWS);
        // The drawn thumb follows the scroll.
        let thumb = p.thumb().unwrap();
        assert!(drawn(&p).quads.iter().any(|q| q.rect == thumb));
        assert!((thumb.y + thumb.h - (track.y + track.h)).abs() < 0.01);
    }

    #[test]
    fn headers_show_once_per_group_and_labels_fall_back_to_the_id() {
        let mut list = entries(7);
        list[1].label.clear();
        let p = LevelPicker::new(list);
        let t = texts(&drawn(&p));
        assert_eq!(t.iter().filter(|s| *s == "01_episode").count(), 1);
        assert_eq!(t.iter().filter(|s| *s == "02_episode").count(), 1);
        assert!(t.iter().any(|s| s == "level_01"), "{t:?}");
        assert!(t.iter().any(|s| s == "Level 0"));
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_focus_visible_and_draws_only_what_fits() {
        let mut p = LevelPicker::new(entries(40));
        for _ in 0..30 {
            nav(&mut p, NavInput::Down);
        }
        assert_eq!(p.focused(), Some("level_30"));
        assert!(p.scroll() > 0);
        let d = drawn(&p);
        assert!(texts(&d).iter().any(|s| s == "Level 30"));
        assert!(!texts(&d).iter().any(|s| s == "Level 0"), "scrolled away");
        let row_quads = d
            .quads
            .iter()
            .filter(|q| q.color == theme::IDLE || q.color == theme::FOCUSED)
            .count();
        assert!(row_quads <= VISIBLE_ROWS, "{row_quads}");
        assert_eq!(
            d.quads.iter().filter(|q| q.color == theme::FOCUSED).count(),
            1
        );
        // Back to the top: the first header is visible again.
        nav(&mut p, NavInput::Down);
        for _ in 0..9 {
            nav(&mut p, NavInput::Down);
        }
        assert_eq!(p.focused(), Some("level_00"));
        assert_eq!(p.scroll(), 0, "the header above the first level shows too");
    }

    #[test]
    fn left_and_right_move_a_page() {
        let mut p = LevelPicker::new(entries(40));
        nav(&mut p, NavInput::Right);
        let after = p.focused().unwrap().to_string();
        assert!(after.as_str() > "level_05", "{after}");
        nav(&mut p, NavInput::Left);
        assert_eq!(p.focused(), Some("level_00"));
        nav(&mut p, NavInput::Left);
        assert_eq!(p.focused(), Some("level_00"), "a page does not wrap");
    }

    #[test]
    fn select_focuses_a_level_by_id() {
        let mut p = LevelPicker::new(entries(40));
        assert!(p.select("level_35"));
        assert_eq!(p.focused(), Some("level_35"));
        assert!(texts(&drawn(&p)).iter().any(|s| s == "Level 35"));
        assert!(!p.select("nope"));
        assert_eq!(p.focused(), Some("level_35"));
    }

    #[test]
    fn the_pointer_focuses_and_a_click_starts_the_row_under_it() {
        let mut p = LevelPicker::new(entries(7));
        let d = drawn(&p);
        let rows: Vec<Rect> = d
            .quads
            .iter()
            .filter(|q| q.color == theme::IDLE || q.color == theme::FOCUSED)
            .map(|q| q.rect)
            .collect();
        let centre = |r: Rect| Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        };
        let third = centre(rows[2]);
        assert_eq!(p.handle(UiInput::PointerMoved(third)), None);
        assert_eq!(p.focused(), Some("level_02"));
        assert_eq!(p.handle(UiInput::PointerPressed(third)), None);
        assert_eq!(
            p.handle(UiInput::PointerReleased(third)),
            Some(PickerCommand::Start("level_02".to_string()))
        );
        // Press on one row, release on another: nothing.
        p.handle(UiInput::PointerPressed(centre(rows[0])));
        assert_eq!(p.handle(UiInput::PointerReleased(centre(rows[1]))), None);
        // Outside every row: nothing changes.
        let before = p.focused().map(str::to_string);
        p.handle(UiInput::PointerMoved(Vec2 { x: 5.0, y: 5.0 }));
        assert_eq!(p.focused().map(str::to_string), before);
    }

    #[test]
    fn without_levels_only_back_works_and_the_reason_shows() {
        let mut p = LevelPicker::new(Vec::new());
        assert_eq!(p.focused(), None);
        assert_eq!(nav(&mut p, NavInput::Activate), None);
        assert_eq!(nav(&mut p, NavInput::Down), None);
        assert_eq!(nav(&mut p, NavInput::Back), Some(PickerCommand::Back));
        let t = texts(&drawn(&p));
        assert!(t.iter().any(|s| s.contains("No levels")), "{t:?}");
    }

    #[test]
    fn every_drawn_rect_is_on_the_canvas() {
        let mut p = LevelPicker::new(entries(40));
        for _ in 0..25 {
            nav(&mut p, NavInput::Down);
            for q in drawn(&p).quads {
                let r = q.rect;
                assert!(r.x >= 0.0 && r.y >= 0.0, "{r:?}");
                assert!(r.x + r.w <= CANVAS_W && r.y + r.h <= crate::geometry::CANVAS_H);
            }
        }
    }

    // T03-072: a finger in the gap under a level starts it; the header above the first level counts for it.
    #[test]
    fn a_tap_just_off_a_level_counts_for_it() {
        let mut p = LevelPicker::new(entries(3));
        let level = row_rect(1);
        let near = Vec2 {
            x: level.x + 10.0,
            y: level.y - 1.0,
        };
        let at = p.snap_tap(near, 100.0);
        assert_eq!(p.level_row_at(near), None);
        assert_eq!(p.level_row_at(at), Some(1));
        p.handle(UiInput::PointerPressed(at));
        assert!(p.handle(UiInput::PointerReleased(at)).is_some());
    }
}
