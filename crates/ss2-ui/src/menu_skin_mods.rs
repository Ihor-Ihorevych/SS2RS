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

impl MenuSkin {
    /// Draw the mod `entry`: its name, a line of status (`level`: on, off, or why it cannot run), its picture when
    /// `level_id` names one (the host then has it in [`MenuImage::Level`]) and the description lines.
    pub(super) fn draw_mod_detail(&self, entry: &SlotEntry, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        let small = DESCRIPTION_SCALE * 0.8;
        let (middle, left) = (HAlign::Center, HAlign::Left);
        let centre = 485.0;
        Self::text(
            out,
            zurich,
            ZURICH_SCALE * 0.85,
            &entry.name,
            centre,
            114.0,
            middle,
            WHITE,
        );
        Self::text(
            out,
            verdana,
            small,
            &self.say("Mods", &entry.level),
            centre,
            138.0,
            middle,
            PENDING_TEXT,
        );
        let (top, lines) = if entry.level_id.is_empty() {
            (164.0, DETAIL_LINES)
        } else {
            let frame = stretched(437.0, 154.0, 96.0, 72.0);
            image(out, MenuImage::Level, frame, WHITE);
            (232.0, DETAIL_LINES_WITH_PICTURE)
        };
        for (i, line) in entry.details.iter().take(lines).enumerate() {
            let y = top + 14.0 * i as f32;
            Self::text(out, verdana, small, line, 388.0, y, left, PALE_BLUE);
        }
    }
}
