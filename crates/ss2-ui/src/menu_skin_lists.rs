//! The level list and the single player settings in the original's look (T10-190): the list pages' background, logo in the
//! top right and caption top left, the rows on the focus strip, the line that says what the keys do, and the button bar. The
//! positions are those of [`LevelsView`] and [`SetupView`], which the pointer uses too.

use super::*;
use crate::level_select::LevelsView;
use crate::single_setup::SetupView;

/// The screen whose texts the two pages take theirs from (`Singleplayer.*`): the bar's "back" and "select".
const PAGE: &str = "Singleplayer";

impl MenuSkin {
    /// The part both pages share: the background, the logo and the caption, as the other list pages have them.
    fn list_page(&self, caption: &str, out: &mut HudFrame) {
        background(out, self.area.get(), UNDERLAY_TINT);
        let logo = shaped(370.0, 15.0, 225.0, 75.0);
        image(out, MenuImage::Logo, logo, WHITE);
        Self::page_caption(out, &self.zurich, caption);
    }

    /// The line under the list, centred over the button bar and clear of the bar's buttons.
    fn list_hint(&self, hint: &str, y: f32, out: &mut HudFrame) {
        let verdana = &self.verdana;
        let height = verdana.line_height() as f32 * DESCRIPTION_SCALE * 0.8 * SY;
        let at = Vec2 {
            x: CANVAS_W / 2.0,
            y,
        };
        let hint = self.say(PAGE, hint);
        let room = 470.0 * SX;
        Self::line(
            out,
            verdana,
            &hint,
            at,
            height,
            HAlign::Center,
            PALE_BLUE,
            room,
        );
    }

    /// Draw the level list `view` into `out` (canvas units, appended).
    pub fn draw_levels(&self, view: &LevelsView<'_>, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        let caption = self.say("Coop", "SELECT LEVEL");
        self.list_page(&caption, out);

        let pulse = focus_color(time);
        let small = DESCRIPTION_SCALE * 0.8;
        for row in &view.rows {
            let r = row.rect;
            if row.focused {
                Self::highlight(out, r);
            }
            // The levels stand a little in from the heading of their planet.
            let (indent, color, height) = if row.header {
                (8.0 * SX, PALE_BLUE, 13.0 * SY)
            } else {
                (
                    22.0 * SX,
                    if row.focused { pulse } else { IDLE_TEXT },
                    15.0 * SY,
                )
            };
            let at = Vec2 {
                x: r.x + indent,
                y: r.y + (r.h - height) / 2.0,
            };
            let room = r.w - indent - 8.0 * SX;
            let left = HAlign::Left;
            Self::line(out, zurich, &row.label, at, height, left, color, room);
        }
        if view.empty {
            let text = self.say(PAGE, "No levels found in the game data");
            let middle = HAlign::Left;
            let y = 118.0;
            Self::text(
                out,
                verdana,
                DESCRIPTION_SCALE,
                &text,
                62.0,
                y,
                middle,
                PALE_BLUE,
            );
        }
        if let Some((track, thumb)) = view.bar {
            out.quad(track, Color([0.0, 0.0, 0.0, 0.45]));
            out.quad(thumb, Color([0.79, 0.80, 1.0, 0.8]));
        }
        if let Some(note) = view.note {
            let at = Vec2 {
                x: 62.5 * SX,
                y: 97.5 * SY,
            };
            let height = verdana.line_height() as f32 * small * SY;
            let room = 531.0 * SX;
            let note = self.say(PAGE, note);
            let left = HAlign::Left;
            Self::line(out, verdana, &note, at, height, left, PENDING_TEXT, room);
        }
        self.list_hint(view.hint, view.hint_y, out);
        self.draw_choose(PAGE, "select", 591.5, out);
        self.draw_back(PAGE, "back", 54.5, out);
    }

    /// Draw the single player settings `view` into `out` (canvas units, appended).
    pub fn draw_setup(&self, view: &SetupView<'_>, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        let caption = self.say(PAGE, "SINGLE PLAYER SETTINGS");
        self.list_page(&caption, out);

        let small = DESCRIPTION_SCALE * 0.8;
        let height = verdana.line_height() as f32 * small * SY;
        let at = Vec2 {
            x: 62.5 * SX,
            y: 97.5 * SY,
        };
        let left = HAlign::Left;
        Self::line(
            out,
            verdana,
            view.level,
            at,
            height,
            left,
            PALE_BLUE,
            531.0 * SX,
        );

        let pulse = focus_color(time);
        let text_height = 15.0 * SY;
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
            let label = self.say(PAGE, row.label);
            if row.button {
                let middle = Vec2 {
                    x: r.x + r.w / 2.0,
                    ..at
                };
                let align = HAlign::Center;
                Self::line(out, zurich, &label, middle, text_height, align, color, r.w);
                continue;
            }
            Self::line(out, zurich, &label, at, text_height, left, color, r.w * 0.6);
            // The box's value, as the original's option rows have it, at the right end.
            let value = self.say("SelectDifficulty", &row.value);
            let at = Vec2 {
                x: r.x + r.w - 8.0 * SX,
                ..at
            };
            let right = HAlign::Right;
            Self::line(
                out,
                zurich,
                &value,
                at,
                text_height,
                right,
                PALE_BLUE,
                r.w * 0.3,
            );
        }
        // Just right of the boxes' end.
        let arrow_x = 591.5;
        if let Some(r) = view.more_above {
            let y = finger::mark_top(r, 10.0 * SY) / SY;
            Self::more_mark(out, verdana, "^", arrow_x, y, left);
        }
        if let Some(r) = view.more_below {
            let y = finger::mark_top(r, 10.0 * SY) / SY;
            Self::more_mark(out, verdana, "v", arrow_x, y, left);
        }
        if let Some(warning) = view.warning {
            let warning = self.say(PAGE, warning);
            let room = 531.0 * SX;
            // All of it, between the buttons and the line that says what the keys do: a long translation wraps to
            // more lines, and the type gets smaller until they fit (T10-191).
            let space = (view.hint_y - view.warning_y - 1.0 * SY).max(0.0);
            let (lines, size) = Self::warning_lines(out, verdana, &warning, room, space, height);
            let (drawn, up) = out.menu_line(size);
            let pitch = drawn * 1.1;
            for (i, line) in lines.iter().enumerate() {
                // `line` grows a line about its middle: put it where its top stands at its place in the room.
                let at = Vec2 {
                    x: CANVAS_W / 2.0,
                    y: view.warning_y + i as f32 * pitch + up,
                };
                let middle = HAlign::Center;
                Self::line(out, verdana, line, at, size, middle, PENDING_TEXT, room);
            }
        }
        self.list_hint(view.hint, view.hint_y, out);
        self.draw_choose(PAGE, "select", 591.5, out);
        self.draw_back(PAGE, "back", 54.5, out);
    }

    /// The lines of the set-up page's warning and the height each is drawn at (T10-191, T10-192): `text` broken to
    /// `room` wide, the type made smaller until all of it fits into `space` high; where it cannot get smaller (the
    /// menus' lowest text, [`HudFrame::min_text`]) or there is no more room at the smallest size tried, the lines that
    /// do not fit are cut off and the last one ends in an ellipsis. Text that fits comes out as it always did.
    fn warning_lines(
        out: &HudFrame,
        font: &BitmapFont,
        text: &str,
        room: f32,
        space: f32,
        height: f32,
    ) -> (Vec<String>, f32) {
        let mut size = height;
        let mut lines = loop {
            // What is drawn is as high as the menu's text scale makes it, and so is the room it takes.
            let drawn = out.menu_line(size).0;
            let texels = room / drawn * font.line_height().max(1) as f32;
            let mut lines = Vec::new();
            font.wrap(text, texels as i32, |line: &str| {
                lines.push(line.to_string())
            });
            if lines.len() as f32 * drawn * 1.1 <= space || size < height * 0.4 {
                break lines;
            }
            size *= 0.92;
        };
        let drawn = out.menu_line(size).0;
        let pitch = drawn * 1.1;
        let fits = (0..=lines.len())
            .rev()
            .find(|n| *n as f32 * pitch <= space)
            .unwrap_or(0);
        // The last line needs no gap under it: one line may stand where a whole pitch does not fit.
        let most = if fits == 0 && drawn <= space { 1 } else { fits };
        if lines.len() > most {
            lines.truncate(most);
            if let Some(last) = lines.last_mut() {
                let ellipsis = if font.has_glyph('\u{2026}') {
                    "\u{2026}"
                } else {
                    "..."
                };
                let k = drawn / font.line_height().max(1) as f32;
                let mut cut = last.trim_end().to_string();
                while !cut.is_empty() && (font.width(&cut) + font.width(ellipsis)) as f32 * k > room
                {
                    cut.pop();
                }
                cut.push_str(ellipsis);
                *last = cut;
            }
        }
        (lines, size)
    }
}
