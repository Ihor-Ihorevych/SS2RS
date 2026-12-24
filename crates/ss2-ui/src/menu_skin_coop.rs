//! The multiplayer screens in the original's look (T10-150): the background and caption of its list screens, the
//! hub's centred links, the setting rows, the lists on the focus strip, the button bar with the two side actions of
//! the server list, and the popups. The positions are those of [`CoopView`], which the pointer uses too.

use super::*;
use crate::coop_menu::CoopView;

impl MenuSkin {
    /// Draw the multiplayer screen `view` into `out` (canvas units, appended).
    pub fn draw_coop(&self, view: &CoopView, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        let (left, middle, right) = (HAlign::Left, HAlign::Center, HAlign::Right);
        background(out, self.area.get(), UNDERLAY_TINT);
        let logo = shaped(370.0, 15.0, 225.0, 75.0);
        image(out, MenuImage::Logo, logo, WHITE);
        let caption = &self.say("Coop", view.caption);
        Self::text(out, zurich, ZURICH_SCALE, caption, 54.5, 70.5, left, WHITE);

        let pulse = focus_color(time);
        let text_height = 15.0 * SY;
        let small = DESCRIPTION_SCALE * 0.8;
        let color_of = |focused: bool| if focused { pulse } else { IDLE_TEXT };
        for link in &view.links {
            let (x, y) = ((link.rect.x + link.rect.w / 2.0) / SX, link.rect.y / SY);
            let color = color_of(link.focused);
            let label = &self.say("Coop", link.label.as_str());
            Self::text(out, zurich, ZURICH_SCALE, label, x, y, middle, color);
        }
        for row in &view.rows {
            let r = row.rect;
            if row.focused {
                Self::highlight(out, r);
            }
            let color = color_of(row.focused);
            let y = r.y + (r.h - text_height) / 2.0;
            let mut put = |s: &str, x: f32, align: HAlign, color: Color, room: f32| {
                let at = Vec2 { x, y };
                Self::line(out, zurich, s, at, text_height, align, color, room);
            };
            put(
                &self.say("Coop", row.label),
                r.x + 8.0 * SX,
                left,
                color,
                r.w * 0.5,
            );
            let centre = r.x + r.w * 0.80;
            // A typed value (a name, a password) is not looked up.
            let typed = matches!(row.label, "PLAYER NAME" | "PASSWORD" | "CHARACTER");
            let value = match row.value.as_str() {
                "NONE" if row.label == "PASSWORD" => self.say("Coop", "NONE"),
                value if typed => value.into(),
                value => self.say("Coop", value),
            };
            put(&value, centre, middle, PALE_BLUE, r.w * 0.24);
            if row.can_decrease {
                put("<", r.x + r.w * 0.67, middle, color, r.w);
            }
            if row.can_increase {
                put(">", r.x + r.w * 0.93, middle, color, r.w);
            }
        }
        for row in &view.list {
            let r = row.rect;
            if row.focused {
                Self::highlight(out, r);
            }
            let at = Vec2 {
                x: r.x + 8.0 * SX,
                y: r.y + (r.h - text_height) / 2.0,
            };
            let color = color_of(row.focused);
            let room = if row.right.is_empty() {
                r.w * 0.94
            } else {
                r.w * 0.5
            };
            Self::line(out, zurich, &row.label, at, text_height, left, color, room);
            if !row.right.is_empty() {
                let x = (r.x + r.w - 8.0 * SX) / SX;
                let y = (at.y + 2.0 * SY) / SY;
                Self::text(out, verdana, small, &row.right, x, y, right, PALE_BLUE);
            }
        }
        if view.more_above {
            Self::text(out, verdana, small, "^", 320.0, 97.0, middle, PALE_BLUE);
        }
        if view.more_below {
            Self::text(out, verdana, small, "v", 320.0, 384.0, middle, PALE_BLUE);
        }
        let height = verdana.line_height() as f32 * small * SY;
        for (i, line) in view.hints.iter().enumerate() {
            let at = Vec2 {
                x: CANVAS_W / 2.0,
                y: (view.hints_y + 18.0 * i as f32) * SY,
            };
            let room = 580.0 * SX;
            let line = &self.say("Coop", line.as_str());
            Self::line(out, verdana, line, at, height, middle, PALE_BLUE, room);
        }

        // The button bar: back at the left, the choice at the right, the server list's two actions beside them.
        let (bar_y, key, edge) = (414.0, 20.0, 591.5);
        let enter = shaped(edge - key, bar_y, key, key);
        image(out, MenuImage::Enter, enter, WHITE);
        let (y, at) = (bar_y + 2.0, edge - key - 4.0);
        Self::text(
            out,
            verdana,
            small,
            &self.say("Coop", "select"),
            at,
            y,
            right,
            PALE_BLUE,
        );
        image(out, MenuImage::Esc, shaped(54.5, bar_y, key, key), WHITE);
        let at = 54.5 + key + 4.0;
        Self::text(
            out,
            verdana,
            small,
            &self.say("Coop", "back"),
            at,
            y,
            left,
            PALE_BLUE,
        );
        for action in &view.actions {
            let x = (action.rect.x + action.rect.w / 2.0) / SX;
            let label = &self.say("Coop", action.label.as_str());
            Self::text(out, verdana, small, label, x, y, middle, PALE_BLUE);
        }

        if let Some(name) = &view.naming {
            self.draw_name_entry(name, time, out);
        }
        if let Some(notice) = &view.notice {
            self.draw_notice(notice, time, out);
        }
    }
}
