//! The right half of the mod page (T13-007): the mod under the focus, in place of the save list's picture. The list itself, its
//! caption and the button bar are the save and load screens' (`menu_skin_slots.rs`, [`crate::slot_screen::SlotMode::Mods`]).

use super::*;
use crate::slot_screen::SlotEntry;

/// The width of the text column, in characters of the small font: what the host wraps its lines to.
pub const DETAIL_COLUMNS: usize = 34;
/// The lines of description the page shows (the rest is cut off; the host keeps the important ones first).
pub const DETAIL_LINES: usize = 16;
/// The same under the mod's picture.
pub const DETAIL_LINES_WITH_PICTURE: usize = 10;
/// How wide the texts about a mod may be, in the original's units: clear of the list, which ends at 364.5, as the lines under a save's
/// picture are (T10-226).
const ROOM: f32 = 240.0;

impl MenuSkin {
    /// Draw the mod `entry`: its name, a line of status (`level`: on, off, or why it cannot run), its picture when
    /// `level_id` names one (the host then has it in [`MenuImage::Level`]) and the description lines.
    pub(super) fn draw_mod_detail(&self, entry: &SlotEntry, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        let small = DESCRIPTION_SCALE * 0.8;
        let (middle, left) = (HAlign::Center, HAlign::Left);
        let mut put = |font: &BitmapFont, scale: f32, text: &str, y: f32, color: Color| {
            let at = Vec2 {
                x: 485.0 * SX,
                y: y * SY,
            };
            let height = font.line_height() as f32 * scale * SY;
            Self::line(out, font, text, at, height, middle, color, ROOM * SX);
        };
        put(zurich, ZURICH_SCALE * 0.85, &entry.name, 114.0, WHITE);
        let status = self.say("Mods", &entry.level);
        put(verdana, small, &status, 138.0, PENDING_TEXT);
        let (top, lines) = if entry.level_id.is_empty() {
            (164.0, DETAIL_LINES)
        } else {
            let frame = stretched(437.0, 154.0, 96.0, 72.0);
            image(out, MenuImage::Level, frame, WHITE);
            (232.0, DETAIL_LINES_WITH_PICTURE)
        };
        // The host counted characters, not their width: where the widest line has no room, all of them are smaller. Each line's room is
        // its share of the widest one's, so that they come out at one size.
        let shown = entry.details.iter().take(lines);
        let widest = shown.clone().map(|l| verdana.width(l)).max().unwrap_or(0);
        let height = verdana.line_height() as f32 * small * SY;
        for (i, line) in shown.enumerate() {
            let at = Vec2 {
                x: 388.0 * SX,
                y: (top + 14.0 * i as f32) * SY,
            };
            let room = ROOM * SX * verdana.width(line) as f32 / widest.max(1) as f32;
            Self::line(out, verdana, line, at, height, left, PALE_BLUE, room);
        }
    }
}
