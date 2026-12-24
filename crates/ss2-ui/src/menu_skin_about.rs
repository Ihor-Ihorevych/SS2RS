//! The About page in the menus' look (T10-053): the page's frame like the other single-column pages (logo, caption, button bar) and the
//! notice in the menus' small font, wrapped to the page. The original has no About page (its credits are a movie), so the text is ours and
//! only the frame is the original's.

use super::*;

/// Where the text starts, across and down, and how wide it may be, in the original's units.
const LEFT: f32 = 54.5;
const TOP: f32 = 108.0;
const WIDTH: f32 = 520.0;
/// The lowest the text may reach (the button bar starts at 408).
const BOTTOM: f32 = 400.0;
/// The gap between two paragraphs.
const GAP: f32 = 5.0;

impl MenuSkin {
    /// The notice's lines, each wrapped to the page. The scale drops a step when the page would overflow.
    pub(super) fn draw_about_text(&self, out: &mut HudFrame) {
        let verdana = &self.verdana;
        let notice: Vec<std::borrow::Cow<'_, str>> = items(ScreenId::About)
            .iter()
            .filter_map(|item| match item {
                Item::Text { line } => Some(self.say("About", line)),
                _ => None,
            })
            .collect();
        let grow = |scale: f32| out.menu_grow(verdana.line_height() as f32 * scale * SY);
        let wrapped = |scale: f32| -> Vec<Vec<String>> {
            let texels = (WIDTH * SX / (scale * SY * grow(scale))) as i32;
            notice
                .iter()
                .map(|text| {
                    let mut lines = Vec::new();
                    verdana.wrap(text, texels, |line: &str| lines.push(line.to_string()));
                    lines
                })
                .collect()
        };
        let height = |scale: f32| verdana.line_height() as f32 * scale * grow(scale);
        let used = |paragraphs: &[Vec<String>], scale: f32| {
            let lines: usize = paragraphs.iter().map(Vec::len).sum();
            lines as f32 * height(scale) + GAP * paragraphs.len() as f32
        };
        let mut scale = DESCRIPTION_SCALE;
        let mut paragraphs = wrapped(scale);
        while used(&paragraphs, scale) > BOTTOM - TOP && scale > DESCRIPTION_SCALE * 0.6 {
            scale *= 0.9;
            paragraphs = wrapped(scale);
        }
        // The pitch is settled before the frame is drawn into.
        let pitch = height(scale);
        let mut y = TOP;
        for paragraph in &paragraphs {
            for line in paragraph {
                let left = HAlign::Left;
                Self::text(out, verdana, scale, line, LEFT, y, left, PALE_BLUE);
                y += pitch;
            }
            y += GAP;
        }
    }
}
