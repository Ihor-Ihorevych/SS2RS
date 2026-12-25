//! The profile list in the original's look (T10-094): the list screens' background and caption, the profiles on
//! the focus strip, the button bar with the keys that make, rename and delete a profile, and the popups over it
//! (the name entry, the delete question and the "OK" message).

use super::*;
use crate::notice::NoticeView;
use crate::profile_screen::ProfileView;

/// What the list does besides choosing and going back, by the keys (the original binds the same two to buttons of a pad).
const SIDES: [&str; 2] = ["INS new", "DEL delete"];
/// The caption while a click chooses the profile to delete.
const DELETE_WHICH: &str = "DELETE WHICH PROFILE?";

impl MenuSkin {
    /// Draw the profile list `view` into `out` (canvas units, appended).
    pub fn draw_profiles(&self, view: &ProfileView, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        background(out, self.area.get(), UNDERLAY_TINT);
        image(
            out,
            MenuImage::Logo,
            shaped(370.0, 15.0, 225.0, 75.0),
            WHITE,
        );
        let left = HAlign::Left;
        let caption = if view.hub.is_some() {
            crate::profile_hub::CAPTION
        } else if view.deleting {
            DELETE_WHICH
        } else {
            "PROFILE SELECTION"
        };
        let caption = self.say("ProfileSelection", caption);
        Self::page_caption(out, zurich, &caption);

        let pulse = focus_color(time);
        // The page of the player's settings: its links, the main menu's way (centred text, the focused one pulsing).
        for link in view.hub.iter().flatten() {
            let color = if link.focused { pulse } else { IDLE_TEXT };
            // A link taller than the original's (a finger) keeps its words in the middle.
            let top = (link.rect.y + (link.rect.h - 25.0 * SY) / 2.0) / SY;
            let centre = HAlign::Center;
            let text = &self.say("ProfileOptions", link.label);
            Self::text(out, zurich, ZURICH_SCALE, text, 320.0, top, centre, color);
        }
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
            let room = r.w * 0.7;
            Self::line(out, zurich, &row.label, at, text_height, left, color, room);
            if !row.right.is_empty() {
                let x = (r.x + r.w - 8.0 * SX) / SX;
                let y = (at.y + 2.0 * SY) / SY;
                let end = HAlign::Right;
                Self::text(out, verdana, small, &row.right, x, y, end, PALE_BLUE);
            }
        }
        // The arrows at the ends of the list (the original's two arrow buttons, centred over and under it).
        if view.more_above {
            let up = HAlign::Center;
            Self::text(out, verdana, small, "^", 320.0, 97.0, up, PALE_BLUE);
        }
        if view.more_below {
            let down = HAlign::Center;
            Self::text(out, verdana, small, "v", 320.0, 384.0, down, PALE_BLUE);
        }

        // The button bar: back at the left, the choice at the right, what else the keys do between them.
        let (bar_y, key, right) = (414.0, 20.0, 591.5);
        let (end, start) = (HAlign::Right, HAlign::Left);
        image(
            out,
            self.choose_key(),
            shaped(right - key, bar_y, key, key),
            WHITE,
        );
        let at = right - key - 4.0;
        let text = &self.say("ProfileSelection", "select");
        Self::text(out, verdana, small, text, at, bar_y + 2.0, end, PALE_BLUE);
        image(out, self.back_key(), shaped(54.5, bar_y, key, key), WHITE);
        let at = 54.5 + key + 4.0;
        let text = &self.say("ProfileSelection", "back");
        Self::text(out, verdana, small, text, at, bar_y + 2.0, start, PALE_BLUE);
        if view.hub.is_none() {
            for (side, text) in Side::ALL.into_iter().zip(SIDES) {
                self.draw_side("ProfileSelection", side, text, out);
            }
        }

        if let Some(question) = &view.question {
            self.draw_question(question, time, out);
        }
        if let Some(name) = &view.naming {
            self.draw_name_entry(name, time, out);
        }
        if let Some(notice) = &view.notice {
            self.draw_notice(notice, time, out);
        }
    }

    /// The "OK" message over the dimmed screen: the popup's box and message, and the one button, focused.
    pub(super) fn draw_notice(&self, notice: &NoticeView, time: f32, out: &mut HudFrame) {
        let message = notice.lines.join(" ");
        self.draw_popup_message(&self.say("Notice", &message), out);
        self.draw_popup_button(notice.ok, &self.say("Popup", "OK"), true, time, out);
    }
}
