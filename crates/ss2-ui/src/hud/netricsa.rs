//! Netricsa's mission page (T10-008): the screen the player opens with the "display Netricsa" key, a panel over the
//! stopped world with the title `MISSION OBJECTIVES` and the objectives the level has listed so far.
//!
//! **From the original** (`docs/re/secrets-objectives-beacons.md` section 3.3, `hud-classes.md` section 9): the
//! page lists every objective whose state is not "not started", newest slot first, with its added text wrapped to
//! the box; an open objective is drawn in full, an accomplished or failed one at half strength; the list scrolls.
//! The pictures are the game's own (`Textures/Interface/Netricsa`): the panel's rounded side (the right side is
//! the left one mirrored), its tile, and the outline of the text box.
//!
//! **Chosen** (the drawing functions of the original were not read as wholes, `hud-classes-special.md` section 5):
//! the panel's and the box's places on the 640 x 480 canvas, the fonts' scales and the colours, scrolling by whole
//! lines, the hint line at the bottom. The statistics, the level description, the animated rings and the Netricsa
//! sign of the original's page are not drawn.

use std::borrow::Cow;

use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

use super::{BitmapFont, HAlign, HudCmd, HudFrame, HudImage, HudMetrics, HudResources};

/// The panel, in canvas units: it is as wide as its two rounded sides and the tile between them need.
const PANEL: (f32, f32, f32, f32) = (24.0, 24.0, 592.0, 432.0);
/// The part of the panel's height the picture's side takes across (the picture is a quarter as wide as high).
const SIDE_RATIO: f32 = 0.25;
/// Where the title's line sits (its top) and its centre.
const TITLE_AT: (f32, f32) = (320.0, 50.0);
/// The text box inside the panel: left, top, width, height.
const BOX: (f32, f32, f32, f32) = (64.0, 112.0, 512.0, 268.0);
/// Between the box's edge and its text.
const BOX_PAD: f32 = 12.0;
/// The hint line under the box (its top).
const HINT_Y: f32 = 410.0;
/// The scales of the title's font (`SeriousZurich_HD`) and of the list's and the hint's (`SeriousVerdana_HD`), in
/// canvas units per texel.
const TITLE_SCALE: f32 = 0.24;
const LIST_SCALE: f32 = 0.2;
const HINT_SCALE: f32 = 0.15;
/// The size of a line in the fallback font, canvas units, and how many characters of it fit a line.
const FALLBACK_PX: f32 = 14.0;
const FALLBACK_COLUMNS: usize = 58;
/// The width of the outline's pictures in canvas units.
const OUTLINE: f32 = 8.0;
/// The dark layer over the world behind the panel.
const DIM: Color = Color([0.0, 0.0, 0.0, 0.6]);
/// The panel's and outline's tint (white shows the pictures as they are), the title's and the text's colours.
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);
const OUTLINE_TINT: Color = Color([0.45, 0.8, 1.0, 0.9]);
const TITLE: Color = Color([0.55, 0.9, 1.0, 1.0]);
const HINT: Color = Color([0.7, 0.85, 0.95, 0.8]);
/// The scroll bar's track and thumb.
const TRACK: Color = Color([0.45, 0.8, 1.0, 0.2]);
const THUMB: Color = Color([0.45, 0.8, 1.0, 0.7]);

/// One objective as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectiveLine {
    /// The objective's added text.
    pub text: String,
    /// Whether it is done (accomplished or failed): drawn at half strength.
    pub dimmed: bool,
}

/// What the page shows and where it is scrolled to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetricsaPage {
    objectives: Vec<ObjectiveLine>,
    /// The first line shown, counted over every wrapped line of the list.
    first: usize,
    /// How far [`Self::first`] may go, as the last drawing found.
    max_first: usize,
}

/// One wrapped line of the list; `None` text is the space between two objectives.
struct Row {
    text: Option<String>,
    dimmed: bool,
}

impl NetricsaPage {
    /// The page of `objectives`, newest first, scrolled to the top.
    #[must_use]
    pub fn new(objectives: Vec<ObjectiveLine>) -> Self {
        Self {
            objectives,
            first: 0,
            max_first: 0,
        }
    }

    /// The objectives listed.
    #[must_use]
    pub fn objectives(&self) -> &[ObjectiveLine] {
        &self.objectives
    }

    /// The first line shown.
    #[must_use]
    pub fn first_line(&self) -> usize {
        self.first
    }

    /// Scroll by `lines` (negative: up), as far as the list goes.
    pub fn scroll(&mut self, lines: i32) {
        let to = (self.first as i64 + i64::from(lines)).clamp(0, self.max_first as i64);
        self.first = to as usize;
    }

    fn rows(&self, font: Option<&BitmapFont>, room: f32) -> Vec<Row> {
        // `room` is in texels of the list's font.
        let mut rows = Vec::new();
        for (i, objective) in self.objectives.iter().enumerate() {
            if i > 0 {
                rows.push(Row {
                    text: None,
                    dimmed: false,
                });
            }
            let mut push = |line: &str| {
                rows.push(Row {
                    text: Some(line.to_owned()),
                    dimmed: objective.dimmed,
                });
            };
            match font {
                Some(font) => font.wrap(&objective.text, room as i32, &mut push),
                None => wrap_columns(&objective.text, FALLBACK_COLUMNS, &mut push),
            }
        }
        rows
    }

    /// Draw the page over the whole window.
    pub fn draw(&mut self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        let at = |x: f32, y: f32, w: f32, h: f32| {
            let a = m.point(x, y);
            let b = m.point(x + w, y + h);
            Rect {
                x: a.x,
                y: a.y,
                w: b.x - a.x,
                h: b.y - a.y,
            }
        };
        let window = Rect {
            x: 0.0,
            y: 0.0,
            w: m.window.0,
            h: m.window.1,
        };
        out.quad(window, DIM);

        // The panel: the rounded side, the tile, the side mirrored.
        let (px, py, pw, ph) = PANEL;
        let side = ph * SIDE_RATIO;
        let have = |image| (res.image_size)(image).is_some();
        if have(HudImage::NetricsaPanelCorner) && have(HudImage::NetricsaPanelTile) {
            out.image(HudImage::NetricsaPanelCorner, at(px, py, side, ph), WHITE);
            out.image(
                HudImage::NetricsaPanelTile,
                at(px + side, py, pw - 2.0 * side, ph),
                WHITE,
            );
            out.image_uv(
                HudImage::NetricsaPanelCorner,
                at(px + pw - side, py, side, ph),
                [1.0, 0.0, 0.0, 1.0],
                WHITE,
            );
        } else {
            out.quad(at(px, py, pw, ph), Color([0.05, 0.13, 0.22, 0.95]));
        }

        text(
            m,
            out,
            res.numbers,
            "MISSION OBJECTIVES",
            Vec2 {
                x: m.point(TITLE_AT.0, TITLE_AT.1).x,
                y: m.point(TITLE_AT.0, TITLE_AT.1).y,
            },
            TITLE_SCALE,
            HAlign::Center,
            TITLE,
        );

        let (bx, by, bw, bh) = BOX;
        outline(out, res, &at, (bx, by, bw, bh));

        // The list.
        let font = res.messages;
        let (pitch, lines) = match font {
            Some(font) => (
                font.line_height() as f32 * LIST_SCALE,
                ((bh - 2.0 * BOX_PAD) / (font.line_height() as f32 * LIST_SCALE)) as usize,
            ),
            None => (
                FALLBACK_PX * 1.3,
                ((bh - 2.0 * BOX_PAD) / (FALLBACK_PX * 1.3)) as usize,
            ),
        };
        let lines = lines.max(1);
        // The box is as wide on the screen as the window's canvas says, but text is sized by the uniform scale: the
        // room is counted in pixels and turned into texels.
        let room_px = at(0.0, 0.0, bw - 2.0 * BOX_PAD - OUTLINE, 0.0).w;
        let rows = self.rows(font, room_px / m.len(LIST_SCALE));
        self.max_first = rows.len().saturating_sub(lines);
        self.first = self.first.min(self.max_first);
        for (n, row) in rows.iter().skip(self.first).take(lines).enumerate() {
            let Some(line) = &row.text else { continue };
            let alpha = if row.dimmed { 0.5 } else { 1.0 };
            let origin = m.point(bx + BOX_PAD, by + BOX_PAD + n as f32 * pitch);
            text(
                m,
                out,
                font,
                line,
                origin,
                LIST_SCALE,
                HAlign::Left,
                Color([1.0, 1.0, 1.0, alpha]),
            );
        }
        // The scroll bar, where the list is longer than the box.
        if self.max_first > 0 {
            let (tx, ty, th) = (bx + bw - OUTLINE - 2.0, by + BOX_PAD, bh - 2.0 * BOX_PAD);
            out.quad(at(tx, ty, 3.0, th), TRACK);
            let share = lines as f32 / rows.len() as f32;
            let thumb = (th * share).max(10.0);
            let offset = (th - thumb) * self.first as f32 / self.max_first as f32;
            out.quad(at(tx, ty + offset, 3.0, thumb), THUMB);
        }

        text(
            m,
            out,
            res.messages,
            "TAB / ESC: close      UP / DOWN: scroll",
            m.point(TITLE_AT.0, HINT_Y),
            HINT_SCALE,
            HAlign::Center,
            HINT,
        );
    }
}

/// The text box: a dark fill, a thin line round it and the game's rounded corner picture at its four corners (the
/// picture is left out without it).
fn outline(
    out: &mut HudFrame,
    res: &HudResources<'_>,
    at: &dyn Fn(f32, f32, f32, f32) -> Rect,
    (x, y, w, h): (f32, f32, f32, f32),
) {
    let c = OUTLINE;
    out.quad(at(x, y, w, h), Color([0.0, 0.0, 0.0, 0.35]));
    let line = Color([0.45, 0.8, 1.0, 0.35]);
    let t = 0.75;
    out.quad(at(x, y, w, t), line);
    out.quad(at(x, y + h - t, w, t), line);
    out.quad(at(x, y, t, h), line);
    out.quad(at(x + w - t, y, t, h), line);
    if (res.image_size)(HudImage::NetricsaBoxCorner).is_none() {
        return;
    }
    // The picture is the top left corner; mirrored for the others.
    for (cx, cy, uv) in [
        (x, y, [0.0, 0.0, 1.0, 1.0]),
        (x + w - c, y, [1.0, 0.0, 0.0, 1.0]),
        (x, y + h - c, [0.0, 1.0, 1.0, 0.0]),
        (x + w - c, y + h - c, [1.0, 1.0, 0.0, 0.0]),
    ] {
        out.image_uv(
            HudImage::NetricsaBoxCorner,
            at(cx, cy, c, c),
            uv,
            OUTLINE_TINT,
        );
    }
}

/// One line in `font` at `scale` canvas units per texel over a shadow, or in the fallback text.
#[allow(clippy::too_many_arguments)]
fn text(
    m: &HudMetrics,
    out: &mut HudFrame,
    font: Option<&BitmapFont>,
    text: &str,
    at: Vec2,
    scale: f32,
    align: HAlign,
    color: Color,
) {
    let Some(font) = font else {
        out.cmds.push(HudCmd::Text {
            pos: at,
            text: Cow::Owned(text.to_owned()),
            px: m.len(FALLBACK_PX),
            color,
            align,
        });
        return;
    };
    let px = m.len(scale);
    let drop = m.len(1.0);
    let shadow = Vec2 {
        x: at.x + drop,
        y: at.y + drop,
    };
    let shade = Color([0.0, 0.0, 0.0, color.0[3] * 0.75]);
    font.draw_line(out, text, shadow, px, align, shade);
    font.draw_line(out, text, at, px, align, color);
}

/// Break `text` at spaces into lines of at most `columns` characters (the fallback font has no widths).
fn wrap_columns(text: &str, columns: usize, mut line: impl FnMut(&str)) {
    for paragraph in text.split('\n') {
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            if !current.is_empty() && current.chars().count() + 1 + word.chars().count() > columns {
                line(&current);
                current.clear();
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
        line(&current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::GlyphRect;

    fn font() -> BitmapFont {
        // Every character 10 texels wide, 20 high.
        let glyph = GlyphRect {
            x: 0,
            y: 0,
            w: 10,
            h: 20,
            x_offset: 0,
            advance: 10,
        };
        BitmapFont::new(
            HudImage::MessageFont,
            (64, 64),
            vec![glyph],
            vec![0; 256],
            20,
        )
        .expect("a font")
    }

    fn objectives(n: usize) -> Vec<ObjectiveLine> {
        (0..n)
            .map(|i| ObjectiveLine {
                text: format!(
                    "Objective number {i} needs a long wrapped sentence to say what to do"
                ),
                dimmed: i % 2 == 1,
            })
            .collect()
    }

    fn draw(page: &mut NetricsaPage, with_font: bool) -> HudFrame {
        let m = HudMetrics::new(1280, 720).unwrap();
        let f = font();
        let size = |_: HudImage| None;
        let res = HudResources {
            numbers: with_font.then_some(&f),
            messages: with_font.then_some(&f),
            image_size: &size,
        };
        let mut out = HudFrame::default();
        page.draw(&m, &res, &mut out);
        out
    }

    fn texts(frame: &HudFrame) -> Vec<String> {
        frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Text { text, .. } => Some(text.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_title_and_the_objectives_are_drawn_without_fonts_too() {
        let mut page = NetricsaPage::new(objectives(2));
        let shown = texts(&draw(&mut page, false));
        assert!(shown.iter().any(|t| t == "MISSION OBJECTIVES"), "{shown:?}");
        assert!(shown.iter().any(|t| t.starts_with("Objective number 0")));
        assert!(shown.iter().any(|t| t.starts_with("Objective number 1")));
    }

    #[test]
    fn an_empty_list_draws_the_title_only() {
        let mut page = NetricsaPage::new(Vec::new());
        let shown = texts(&draw(&mut page, false));
        assert_eq!(shown.len(), 2, "the title and the hint: {shown:?}");
    }

    #[test]
    fn scrolling_stays_inside_the_list_and_moves_the_first_line() {
        let mut page = NetricsaPage::new(objectives(12));
        let top = texts(&draw(&mut page, false));
        assert!(top.iter().any(|t| t.starts_with("Objective number 0")));
        page.scroll(-5);
        assert_eq!(page.first_line(), 0);
        page.scroll(3);
        let moved = texts(&draw(&mut page, false));
        assert_eq!(page.first_line(), 3);
        assert_ne!(top, moved);
        page.scroll(10_000);
        draw(&mut page, false);
        let last = page.first_line();
        assert!(last > 3);
        page.scroll(1);
        assert_eq!(page.first_line(), last, "the end of the list stops it");
        let end = texts(&draw(&mut page, false));
        assert!(
            end.iter().any(|t| t.starts_with("Objective number 11"))
                || end.iter().any(|t| t.contains("to do"))
        );
    }

    #[test]
    fn a_done_objective_is_dimmed_and_an_open_one_is_not() {
        let mut page = NetricsaPage::new(objectives(2));
        let frame = draw(&mut page, false);
        let alpha_of = |prefix: &str| {
            frame.cmds.iter().find_map(|c| match c {
                HudCmd::Text { text, color, .. } if text.starts_with(prefix) => Some(color.0[3]),
                _ => None,
            })
        };
        assert_eq!(alpha_of("Objective number 0"), Some(1.0));
        assert_eq!(alpha_of("Objective number 1"), Some(0.5));
    }

    #[test]
    fn with_a_font_the_text_is_wrapped_to_the_box() {
        let long = "walk to the far village and talk to the elder ".repeat(12);
        let mut page = NetricsaPage::new(vec![ObjectiveLine {
            text: long,
            dimmed: false,
        }]);
        let frame = draw(&mut page, true);
        // Glyph images stand for the lines; the wrapped text makes several rows of them.
        let rows: std::collections::BTreeSet<i32> = frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Image { rect, tint, .. } if tint.0[0] == 1.0 && tint.0[3] == 1.0 => {
                    Some(rect.y as i32)
                }
                _ => None,
            })
            .collect();
        assert!(rows.len() >= 2, "{rows:?}");
    }
}
