//! The statistics screen in the original's look (T10-059): the menu background and logo, the lines of
//! [`StatisticsScreen::lines`] in the layout's three fonts at the scales of `Databases/MenuLayout.rsc`
//! (`SeriousZurich`, `SeriousZurichSmall` and `SeriousVerdanaLarge`), the medal, and the button bar with
//! "back" and "continue".

use super::*;
use crate::menu_strings::{PART_GAP, detail_text};
use crate::statistics_screen::{MEDAL, StatisticsFont, StatisticsScreen};

/// The scale of `SeriousZurichSmall` (the bonus captions, "YOU CHEATED!").
const ZURICH_SMALL_SCALE: f32 = 0.13;

impl MenuSkin {
    /// Draw the statistics screen into `out` (canvas units, appended).
    pub fn draw_statistics(&self, screen: &StatisticsScreen, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        background(out, self.area.get(), UNDERLAY_TINT);
        image(
            out,
            MenuImage::Logo,
            shaped(370.0, 15.0, 225.0, 75.0),
            WHITE,
        );
        if let Some(medal) = screen.medal() {
            let [x, y, w, h] = MEDAL;
            image(out, MenuImage::Medal(medal), shaped(x, y, w, h), WHITE);
        }
        for line in screen.lines() {
            let (font, scale) = match line.font {
                StatisticsFont::Zurich => (zurich, ZURICH_SCALE),
                StatisticsFont::ZurichSmall => (zurich, ZURICH_SMALL_SCALE),
                StatisticsFont::VerdanaLarge => (verdana, DESCRIPTION_SCALE),
                StatisticsFont::VerdanaSmall => (verdana, DESCRIPTION_SCALE * 0.8),
            };
            let align = match line.align {
                TextAlign::Left => HAlign::Left,
                TextAlign::Center => HAlign::Center,
                TextAlign::Right => HAlign::Right,
            };
            // A player's numbers are three parts (T10-200).
            let text = if line.text.contains(PART_GAP) {
                detail_text(&self.strings, &line.text).into()
            } else {
                self.say("Statistics", &line.text)
            };
            let at = Vec2 {
                x: line.x * SX,
                y: line.y * SY,
            };
            let height = font.line_height() as f32 * scale * SY;
            let room = line.room() * SX;
            Self::line(out, font, &text, at, height, align, line.color, room);
        }

        // The button bar: "back" at the left, "continue" at the right.
        let [leave, go_on] = screen.bar();
        self.draw_back("Statistics", leave, 54.5, out);
        let said = self.say("Statistics", go_on);
        if screen.waiting() {
            // Nothing to press: only what is waited for.
            let (small, x) = (DESCRIPTION_SCALE * 0.8, 591.5 - 24.0);
            Self::text(
                out,
                verdana,
                small,
                &said,
                x,
                416.0,
                HAlign::Right,
                PALE_BLUE,
            );
        } else if !self.draw_plate(crate::statistics_screen::button(), &said, out) {
            self.draw_choose("Statistics", go_on, 591.5, out);
        }
    }
}
