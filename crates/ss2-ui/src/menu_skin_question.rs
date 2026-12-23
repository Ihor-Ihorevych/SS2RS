//! The yes/no question over a menu screen in the original's look (T10-090): the screen dimmed, a dark box
//! with the question in the menus' fonts and the two buttons, the focused one pulsing on the focus strip.

use super::*;
use crate::question::QuestionView;

impl MenuSkin {
    /// Draw `question` over what is already in `out` (canvas units, appended).
    pub(crate) fn draw_question(&self, question: &QuestionView, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        let area = self.area.get();
        out.quad(area, Color([0.0, 0.0, 0.0, 0.6]));
        out.quad(question.panel, Color([0.0, 0.0, 0.0, 0.85]));
        let middle = HAlign::Center;
        let centre = (question.panel.x + question.panel.w / 2.0) / SX;
        let first = question.panel.y / SY + 22.0;
        // The original's question is one text; a translation breaks it into lines itself.
        let asked = question.lines.join("\n");
        for (i, line) in self.say("Popup", &asked).lines().enumerate() {
            let y = first + 22.0 * i as f32;
            Self::text(
                out,
                verdana,
                DESCRIPTION_SCALE,
                line,
                centre,
                y,
                middle,
                PALE_BLUE,
            );
        }
        let pulse = focus_color(time);
        let text_height = 15.0 * SY;
        for (rect, label, focused) in [
            (question.yes, self.say("Popup", "YES"), question.yes_focused),
            (question.no, self.say("Popup", "NO"), !question.yes_focused),
        ] {
            if focused {
                Self::highlight(out, rect);
            }
            let color = if focused { pulse } else { IDLE_TEXT };
            let at = Vec2 {
                x: rect.x + rect.w / 2.0,
                y: rect.y + (rect.h - text_height) / 2.0,
            };
            Self::line(out, zurich, &label, at, text_height, middle, color, rect.w);
        }
    }
}
