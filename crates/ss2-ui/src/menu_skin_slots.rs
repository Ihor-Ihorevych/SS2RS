//! The save and load screens in the original's look (T10-033): the list screens' background and caption, the
//! rows on the focus strip, the focused save's picture and details on the right, the button bar and the
//! "Overwrite?" question. The positions are those of [`SlotView`], which the pointer uses too.

use super::*;
use crate::data_wizard::field_view;
use crate::menu_strings::detail_text;
use crate::name_entry::NameView;
use crate::slot_screen::{SlotMode, SlotView, picture_rect};

/// The most lines about a save that stand under its picture.
const MAX_DETAILS: usize = 4;
/// How wide, in characters of the small font, a hint under an empty list is broken.
const HINT_COLUMNS: usize = 72;

impl MenuSkin {
    /// Draw the save or load screen `view` into `out` (canvas units, appended).
    pub fn draw_slots(&self, view: &SlotView<'_>, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        background(out, self.area.get(), UNDERLAY_TINT);
        image(
            out,
            MenuImage::Logo,
            shaped(370.0, 15.0, 225.0, 75.0),
            WHITE,
        );
        let caption = match view.mode {
            SlotMode::Save => "SAVE GAME",
            SlotMode::Load => "LOAD GAME",
            SlotMode::Movies => "MOVIES",
            SlotMode::Demos => "PLAY DEMOS",
            SlotMode::Mods => "SELECT MOD",
            SlotMode::Players => "PLAYERS",
            SlotMode::Levels => "SELECT LEVEL",
        };
        let page = match view.mode {
            SlotMode::Save => "SaveGame",
            SlotMode::Load => "LoadGame",
            SlotMode::Movies => "Movies",
            SlotMode::Demos => "PlayDemo",
            SlotMode::Mods => "Mods",
            SlotMode::Players => "Players",
            SlotMode::Levels => "Levels",
        };
        let caption = self.say(page, caption);
        Self::page_caption(out, zurich, &caption);

        let pulse = focus_color(time);
        let text_height = 15.0 * SY;
        let small = DESCRIPTION_SCALE * 0.8;
        for row in &view.rows {
            let r = row.rect;
            if row.focused {
                Self::highlight(out, r);
            }
            let color = if row.focused { pulse } else { IDLE_TEXT };
            let at = Vec2 {
                x: r.x + 8.0 * SX,
                y: r.y + (r.h - text_height) / 2.0,
            };
            Self::line(
                out,
                zurich,
                &self.say(page, &row.label),
                at,
                text_height,
                HAlign::Left,
                color,
                r.w * 0.6,
            );
            if !row.right.is_empty() {
                let x = (r.x + r.w - 8.0 * SX) / SX;
                let y = (at.y + 2.0 * SY) / SY;
                let end = HAlign::Right;
                let right = self.say(page, &row.right);
                Self::text(out, verdana, small, &right, x, y, end, PALE_BLUE);
            }
        }
        if view.rows.is_empty() {
            let (middle, y) = (HAlign::Left, 118.0);
            Self::text(
                out,
                verdana,
                DESCRIPTION_SCALE,
                &self.say(page, view.mode.nothing()),
                62.0,
                y,
                middle,
                PALE_BLUE,
            );
            // What to do about it (T03-061), in lines under it.
            if let Some(hint) = view.mode.nothing_to_do() {
                let hint = self.say(page, hint);
                for (i, line) in crate::notice::wrap(&hint, HINT_COLUMNS).iter().enumerate() {
                    let y = y + 26.0 + 14.0 * i as f32;
                    Self::text(out, verdana, small, line, 62.0, y, middle, PALE_BLUE);
                }
            }
        }
        let (arrow_x, last) = (
            370.0,
            view.rows
                .last()
                .map_or(112.0 * SY, |r| finger::mark_top(r.rect, 10.0 * SY))
                / SY,
        );
        if view.more_above {
            let up = HAlign::Left;
            Self::more_mark(out, verdana, "^", arrow_x, 112.0, up);
        }
        if view.more_below {
            let down = HAlign::Left;
            Self::more_mark(out, verdana, "v", arrow_x, last, down);
        }

        // The mod under the focus: its name and what its files say, in place of a picture (T13-007).
        if let (SlotMode::Mods, Some(entry)) = (view.mode, view.detail) {
            self.draw_mod_detail(entry, out);
        } else if let Some(entry) = view.detail {
            let frame = picture_rect();
            let border = 2.0 * SY;
            let outer = Rect {
                x: frame.x - border,
                y: frame.y - border,
                w: frame.w + 2.0 * border,
                h: frame.h + 2.0 * border,
            };
            out.quad(outer, Color([0.0, 0.0, 0.0, 0.8]));
            image(out, MenuImage::Level, frame, WHITE);
            // Centred under the picture and shrunk to stay clear of the list, which ends at 364.5 units.
            let room = 240.0 * SX;
            let mut put = |font: &BitmapFont, scale: f32, text: &str, y: f32, color: Color| {
                let at = Vec2 {
                    x: 485.0 * SX,
                    y: y * SY,
                };
                let height = font.line_height() as f32 * scale * SY;
                Self::line(out, font, text, at, height, HAlign::Center, color, room);
            };
            let level = self.say(page, &entry.level);
            put(zurich, ZURICH_SCALE * 0.85, &level, 274.0, WHITE);
            // A level's name is its row's: once is enough.
            if view.mode != SlotMode::Levels {
                let name = self.say(page, &entry.name);
                put(verdana, small, &name, 298.0, PALE_BLUE);
            }
            put(verdana, small, &entry.date, 312.0, PALE_BLUE);
            // The fourth line is that of a game with mods (T10-186): the lines stand closer then.
            let lines = entry.details.len().min(MAX_DETAILS);
            let step = if lines > 3 { 12.0 } else { 14.0 };
            for (i, line) in entry.details.iter().take(lines).enumerate() {
                let line = detail_text(&self.strings, line);
                put(verdana, small, &line, 326.0 + step * i as f32, WHITE);
            }
        }

        if let Some(message) = view.message {
            let middle = HAlign::Center;
            Self::text(
                out,
                verdana,
                small,
                &self.say(page, message),
                320.0,
                372.0,
                middle,
                PENDING_TEXT,
            );
        }

        // The button bar.
        let select = match view.mode {
            SlotMode::Save => "save",
            SlotMode::Load => "load",
            SlotMode::Movies | SlotMode::Demos => "play",
            SlotMode::Mods => "on / off, left / right: order",
            SlotMode::Players => "throw out",
            SlotMode::Levels => "vote",
        };
        self.draw_choose(page, select, 591.5, out);
        self.draw_back(page, "back", 54.5, out);

        if let Some(ask) = &view.confirm {
            out.quad(self.area.get(), Color([0.0, 0.0, 0.0, 0.6]));
            out.quad(
                stretched(150.0, 190.0, 340.0, 110.0),
                Color([0.0, 0.0, 0.0, 0.85]),
            );
            let middle = HAlign::Center;
            let scale = ZURICH_SCALE * 0.8;
            let asked = match view.mode {
                SlotMode::Players => "THROW OUT?",
                SlotMode::Levels => "VOTE FOR IT?",
                _ => "OVERWRITE?",
            };
            Self::text(
                out,
                zurich,
                scale,
                &self.say("Popup", asked),
                320.0,
                202.0,
                middle,
                WHITE,
            );
            let at = Vec2 {
                x: 320.0 * SX,
                y: 228.0 * SY,
            };
            let height = verdana.line_height() as f32 * small * SY;
            let room = 320.0 * SX;
            let name = self.say("Slots", &ask.name);
            Self::line(out, verdana, &name, at, height, middle, PALE_BLUE, room);
            for (rect, label, focused) in [
                (ask.yes, self.say("Popup", "YES"), ask.yes_focused),
                (ask.no, self.say("Popup", "NO"), !ask.yes_focused),
            ] {
                if focused {
                    Self::highlight(out, rect);
                }
                let color = if focused { pulse } else { IDLE_TEXT };
                let at = Vec2 {
                    x: rect.x + rect.w / 2.0,
                    y: rect.y + (rect.h - text_height) / 2.0,
                };
                let room = rect.w;
                Self::line(out, zurich, &label, at, text_height, middle, color, room);
            }
        }
        if let Some(name) = &view.naming {
            self.draw_name_entry(name, time, out);
        }
    }

    /// The "Enter name" popup over the dimmed screen: the caption, the text field with its cursor blinking,
    /// and the OK and CANCEL buttons (the focus strip follows the pointer).
    pub(super) fn draw_name_entry(&self, name: &NameView, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        out.quad(self.area.get(), Color([0.0, 0.0, 0.0, 0.6]));
        out.quad(name.panel, Color([0.0, 0.0, 0.0, 0.85]));
        let middle = HAlign::Center;
        let centre = (name.panel.x + name.panel.w / 2.0) / SX;
        let top = name.panel.y / SY + 16.0;
        let title = ZURICH_SCALE * 0.8;
        let caption = self.say("Popup", name.title);
        Self::text(out, zurich, title, &caption, centre, top, middle, WHITE);

        // The field: a lighter frame round a dark box, the text from its left edge.
        let border = 1.5 * SY;
        let frame = Rect {
            x: name.field.x - border,
            y: name.field.y - border,
            w: name.field.w + 2.0 * border,
            h: name.field.h + 2.0 * border,
        };
        out.quad(frame, Color([0.55, 0.58, 0.8, 0.9]));
        out.quad(name.field, Color([0.02, 0.02, 0.06, 1.0]));
        let blink = ((time * 2.0) as u32).is_multiple_of(2);
        let shown = field_view(&name.text, name.cursor, blink);
        let text_height = 15.0 * SY;
        let at = Vec2 {
            x: name.field.x + 6.0 * SX,
            y: name.field.y + (name.field.h - text_height) / 2.0,
        };
        let room = name.field.w - 12.0 * SX;
        let (left, pale) = (HAlign::Left, PALE_BLUE);
        Self::line(out, verdana, &shown, at, text_height, left, pale, room);

        let pulse = focus_color(time);
        for (rect, label, hovered) in [
            (
                name.ok,
                &self.say("Popup", "OK"),
                name.hover_ok == Some(true),
            ),
            (
                name.cancel,
                &self.say("Popup", "CANCEL"),
                name.hover_ok == Some(false),
            ),
        ] {
            if hovered {
                Self::highlight(out, rect);
            }
            let color = if hovered { pulse } else { IDLE_TEXT };
            let at = Vec2 {
                x: rect.x + rect.w / 2.0,
                y: rect.y + (rect.h - text_height) / 2.0,
            };
            Self::line(out, zurich, label, at, text_height, middle, color, rect.w);
        }
    }
}
