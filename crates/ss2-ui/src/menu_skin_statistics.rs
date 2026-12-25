//! The statistics screen in the original's look (T10-059): the menu background and logo, the lines of
//! [`StatisticsScreen::lines`] in the layout's three fonts at the scales of `Databases/MenuLayout.rsc`
//! (`SeriousZurich`, `SeriousZurichSmall` and `SeriousVerdanaLarge`), the medal, and the button bar with
//! "back" and "continue".

use super::*;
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
            let (x, y, color) = (line.x, line.y, line.color);
            let text = self.say("Statistics", &line.text);
            Self::text(out, font, scale, &text, x, y, align, color);
        }

        // The button bar: "back" at the left, "continue" at the right.
        let (bar_y, key, right) = (414.0, 20.0, 591.5);
        let small = DESCRIPTION_SCALE * 0.8;
        let (end, start) = (HAlign::Right, HAlign::Left);
        let [leave, go_on] = screen.bar();
        if !screen.waiting() {
            image(
                out,
                self.choose_key(),
                shaped(right - key, bar_y, key, key),
                WHITE,
            );
        }
        let at = right - key - 4.0;
        let words = |out: &mut HudFrame, text, x, align| {
            Self::text(out, verdana, small, text, x, bar_y + 2.0, align, PALE_BLUE);
        };
        let go_on = self.say("Statistics", go_on);
        words(out, &go_on, at, end);
        image(out, self.back_key(), shaped(54.5, bar_y, key, key), WHITE);
        let leave = self.say("Statistics", leave);
        words(out, &leave, 54.5 + key + 4.0, start);
    }
}
