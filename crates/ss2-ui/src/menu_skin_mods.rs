//! The right half of the mod page (T13-007): the mod under the focus, in place of the save list's picture. The list itself, its
//! caption and the button bar are the save and load screens' (`menu_skin_slots.rs`, [`crate::slot_screen::SlotMode::Mods`]).

use super::*;
use crate::slot_screen::SlotEntry;

/// The width of the text column, in characters of the small font: what the host wraps its lines to.
pub const DETAIL_COLUMNS: usize = 34;
/// The lines of description the page shows (the rest is cut off; the host keeps the important ones first).
pub const DETAIL_LINES: usize = 16;

impl MenuSkin {
    /// Draw the mod `entry`: its name, a line of status (`level`: on, off, or why it cannot run) and the description lines.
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
            &entry.level,
            centre,
            138.0,
            middle,
            PENDING_TEXT,
        );
        for (i, line) in entry.details.iter().take(DETAIL_LINES).enumerate() {
            let y = 164.0 + 14.0 * i as f32;
            Self::text(out, verdana, small, line, 388.0, y, left, PALE_BLUE);
        }
    }
}
