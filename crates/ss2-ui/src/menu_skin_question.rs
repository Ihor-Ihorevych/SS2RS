//! The yes/no question over a menu screen in the original's look (T10-090, T10-053): the screen dimmed, the box of the in-game menu, the message in the menus'
//! big font and the two buttons below it, the focused one pulsing on the focus strip. The places are those of the original's `CPopupMenuYesNo` layout (the
//! message in a label 300 units wide in the middle, YES and NO 100 by 32 at 265 and 374 across and 333 down); a message that does not fit four lines takes the
//! large popup's wider box and label (548 and 519 units), as the original has a large variant of each popup.

use super::*;
use crate::question::QuestionView;

/// The width of the message label of the popup and of the large one, in the original's units.
const LABEL_WIDTH: f32 = 300.0;
const LABEL_WIDTH_LARGE: f32 = 519.0;
/// The widths of their boxes.
const BOX_WIDTH: f32 = 338.0;
const BOX_WIDTH_LARGE: f32 = 548.0;
/// Where the message is centred, across and down (the label gadget's middle).
const LABEL_MIDDLE: (f32, f32) = (322.0, 238.0);
/// The most lines the small box holds.
const MAX_LINES: usize = 4;

impl MenuSkin {
    /// The screen dimmed, the box and `text` in it, wrapped and centred as the original's message label does.
    pub(super) fn draw_popup_message(&self, text: &str, out: &mut HudFrame) {
        let zurich = &self.zurich;
        out.quad(self.area.get(), Color([0.0, 0.0, 0.0, 0.6]));
        // A line's height on the canvas; the text keeps its shape, so its width is counted in the font's own units.
        let height = zurich.line_height() as f32 * ZURICH_SCALE * SY;
        let grow = out.menu_grow(height);
        let wrap = |room: f32| {
            let texels = (room * SX / (ZURICH_SCALE * SY * grow)) as i32;
            let mut lines = Vec::new();
            zurich.wrap(text, texels, |line: &str| lines.push(line.to_string()));
            lines
        };
        let mut lines = wrap(LABEL_WIDTH);
        let mut room = LABEL_WIDTH;
        let mut box_width = BOX_WIDTH;
        if lines.len() > MAX_LINES {
            lines = wrap(LABEL_WIDTH_LARGE);
            room = LABEL_WIDTH_LARGE;
            box_width = BOX_WIDTH_LARGE;
        }
        menu_box(out, box_width);
        let step = height * grow * 1.1;
        let total = step * lines.len().saturating_sub(1) as f32 + height;
        let top = LABEL_MIDDLE.1 * SY - total / 2.0;
        for (i, line) in lines.iter().enumerate() {
            let at = Vec2 {
                x: LABEL_MIDDLE.0 * SX,
                y: top + step * i as f32,
            };
            let middle = HAlign::Center;
            Self::line(out, zurich, line, at, height, middle, WHITE, room * SX);
        }
    }

    /// One button of a popup: the focus strip when focused, the label in the middle of its rectangle.
    pub(super) fn draw_popup_button(
        &self,
        rect: Rect,
        label: &str,
        focused: bool,
        time: f32,
        out: &mut HudFrame,
    ) {
        if focused {
            Self::highlight(out, rect);
        }
        let color = if focused {
            focus_color(time)
        } else {
            IDLE_TEXT
        };
        let text_height = 15.0 * SY;
        let at = Vec2 {
            x: rect.x + rect.w / 2.0,
            y: rect.y + (rect.h - text_height) / 2.0,
        };
        let middle = HAlign::Center;
        Self::line(
            out,
            &self.zurich,
            label,
            at,
            text_height,
            middle,
            color,
            rect.w,
        );
    }

    /// Draw `question` over what is already in `out` (canvas units, appended).
    pub(crate) fn draw_question(&self, question: &QuestionView, time: f32, out: &mut HudFrame) {
        // The original's question is one text, so it is looked up with its lines joined by breaks.
        let asked = question.lines.join("\n");
        let asked = self.say("Popup", &asked).replace('\n', " ");
        self.draw_popup_message(&asked, out);
        for (rect, label, focused) in [
            (question.yes, self.say("Popup", "YES"), question.yes_focused),
            (question.no, self.say("Popup", "NO"), !question.yes_focused),
        ] {
            self.draw_popup_button(rect, &label, focused, time, out);
        }
    }
}
