//! Bitmap-font text for the HUD (T10-003; `docs/re/fnt.md`): the glyph rectangles of a `.fnt` atlas, laid out as
//! one image command per glyph, plus the number formatting the HUD's counters use.
//!
//! This is the part of text rendering the HUD needs, not the general text system of T10-002 (shaping, wrapping
//! in a box of any script, coloured runs): the glyph table is plain data (`ss2-app` fills it from
//! `ss2_format_fnt::Font`), a line is laid out by the font's own rule (pen, x offset, advance, no kerning) and a
//! paragraph is wrapped at spaces.

use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

use super::frame::{HudCmd, HudFrame, HudImage};
use super::textfx::LetterState;

/// One glyph: its rectangle in the atlas and how it is placed (`ss2_format_fnt::Glyph`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphRect {
    /// Left edge in the atlas, texels.
    pub x: u32,
    /// Top edge in the atlas, texels.
    pub y: u32,
    /// Width, texels (may be 0 for a space).
    pub w: u32,
    /// Height, texels.
    pub h: u32,
    /// Draw the rectangle this many texels right of the pen.
    pub x_offset: i32,
    /// Move the pen by this many texels afterwards.
    pub advance: i32,
}

/// A character that shows nothing in any script (joiners, direction marks, the byte-order mark, variation selectors): it gets no
/// stand-in.
fn is_invisible(ch: char) -> bool {
    matches!(
        ch,
        '\u{AD}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{0300}'..='\u{036F}'
    )
}

/// How a line is anchored at the point it is drawn at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    /// The point is the left edge.
    Left,
    /// The point is the middle of the line.
    Center,
    /// The point is the right edge.
    Right,
}

/// A bitmap font: glyph table, code table and the atlas it indexes.
#[derive(Clone, Debug, PartialEq)]
pub struct BitmapFont {
    image: HudImage,
    atlas: (u32, u32),
    glyphs: Vec<GlyphRect>,
    code_table: Vec<u32>,
    line_height: i32,
    /// Texels of the font this one stands for per texel of its own; 1 for a font that stands for itself.
    grain: f32,
}

impl BitmapFont {
    /// A font drawn from the image `image`, an atlas of `atlas` texels. `glyphs[0]` is the fallback glyph;
    /// `code_table[c]` is the glyph index of character code `c` (0 = none). Returns `None` for an empty glyph
    /// table or an atlas with no area.
    pub fn new(
        image: HudImage,
        atlas: (u32, u32),
        glyphs: Vec<GlyphRect>,
        code_table: Vec<u32>,
        line_height: i32,
    ) -> Option<Self> {
        if glyphs.is_empty() || atlas.0 == 0 || atlas.1 == 0 {
            return None;
        }
        Some(Self {
            image,
            atlas,
            glyphs,
            code_table,
            line_height,
            grain: 1.0,
        })
    }

    /// This font in the place of one whose lines are `line_height` texels high (T10-220): every size it gives and takes is
    /// then in that font's texels, so what was laid out for the other one fits. Without a height it stays as it is.
    #[must_use]
    pub fn standing_in_for(mut self, line_height: i32) -> Self {
        if self.line_height > 0 && line_height > 0 {
            self.grain = line_height as f32 / self.line_height as f32;
            self.line_height = line_height;
        }
        self
    }

    /// The height of a line, texels.
    pub fn line_height(&self) -> i32 {
        self.line_height
    }

    /// The glyph index the code table gives `ch`; 0 when it has none.
    fn index_of(&self, ch: char) -> usize {
        self.code_table.get(ch as usize).map_or(0, |&i| i as usize)
    }

    /// Whether the font has a glyph of its own for `ch` (not the blank one, and not a stand-in).
    pub(crate) fn has_glyph(&self, ch: char) -> bool {
        self.index_of(ch) != 0
    }

    /// The glyph for `ch`. **Stand-in (T10-169):** a letter the font lacks is drawn as the plain letter it stands for (`Ё` as `Е`,
    /// `Ś` as `S`, a Greek letter as its Latin one) and one with no such letter as `?`, where the original leaves a blank of the
    /// width of glyph 0; a control character and what a font maps to glyph 0 on purpose (the invisible ones) stay blank.
    fn glyph(&self, ch: char) -> &GlyphRect {
        let mut index = self.index_of(ch);
        if index == 0 && !ch.is_control() && !is_invisible(ch) {
            index = super::fold::stand_in(ch)
                .map(|plain| self.index_of(plain))
                .filter(|&found| found != 0)
                .unwrap_or_else(|| self.index_of('?'));
        }
        self.glyphs.get(index).unwrap_or(&self.glyphs[0])
    }

    /// The width of `text` in texels: the sum of its glyphs' advances.
    pub fn width(&self, text: &str) -> i32 {
        (self.own_width(text) as f32 * self.grain).round() as i32
    }

    /// [`width`](Self::width) in the atlas's own texels.
    fn own_width(&self, text: &str) -> i32 {
        text.chars()
            .filter(|&c| c != '\n' && c != '\r')
            .fold(0i32, |w, c| w.saturating_add(self.glyph(c).advance))
    }

    /// Draw one line of `text` into `out`. `at` is the line's anchor in window pixels (its top edge; the
    /// horizontal meaning is `align`); `px_per_texel` is the size of one texel on screen.
    pub fn draw_line(
        &self,
        out: &mut HudFrame,
        text: &str,
        at: Vec2,
        px_per_texel: f32,
        align: HAlign,
        tint: Color,
    ) {
        let px = Vec2 {
            x: px_per_texel,
            y: px_per_texel,
        };
        self.draw_letters(out, text, at, px, align, tint, |_| LetterState::PLAIN);
    }

    /// [`draw_line`](Self::draw_line) with its own pixels per texel across and down (`px`), and each character changed
    /// by what `letter` says of its place in `text`: its size and turn about its own centre, and its offset in window pixels.
    /// The pen is not changed.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_letters(
        &self,
        out: &mut HudFrame,
        text: &str,
        at: Vec2,
        px: Vec2,
        align: HAlign,
        tint: Color,
        letter: impl Fn(usize) -> LetterState,
    ) {
        // From here on in the atlas's own texels.
        let px = Vec2 {
            x: px.x * self.grain,
            y: px.y * self.grain,
        };
        let width = self.own_width(text) as f32 * px.x;
        let left = match align {
            HAlign::Left => at.x,
            HAlign::Center => at.x - width / 2.0,
            HAlign::Right => at.x - width,
        };
        let mut pen = 0i32;
        for (i, ch) in text.chars().enumerate() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let g = self.glyph(ch);
            if g.w > 0 && g.h > 0 {
                let l = letter(i);
                let (w, h) = (g.w as f32 * px.x, g.h as f32 * px.y);
                let (aw, ah) = (self.atlas.0 as f32, self.atlas.1 as f32);
                let rect = Rect {
                    x: left
                        + (pen + g.x_offset) as f32 * px.x
                        + w * (1.0 - l.scale[0]) / 2.0
                        + l.offset[0],
                    y: at.y + h * (1.0 - l.scale[1]) / 2.0 + l.offset[1],
                    w: w * l.scale[0],
                    h: h * l.scale[1],
                };
                let uv = [
                    g.x as f32 / aw,
                    g.y as f32 / ah,
                    (g.x + g.w) as f32 / aw,
                    (g.y + g.h) as f32 / ah,
                ];
                let image = self.image;
                out.cmds.push(if l.turn == 0.0 {
                    HudCmd::Image {
                        image,
                        rect,
                        uv,
                        tint,
                    }
                } else {
                    HudCmd::RotatedImage {
                        image,
                        rect,
                        uv,
                        angle: l.turn,
                        tint,
                    }
                });
            }
            pen = pen.saturating_add(g.advance);
        }
    }

    /// Break `text` into lines no wider than `max_width` texels, at spaces (a word wider than the box stays on
    /// a line of its own); `\n` starts a line. Calls `line` once per line, in order.
    pub fn wrap<'t>(&self, text: &'t str, max_width: i32, mut line: impl FnMut(&'t str)) {
        let max_width = (max_width as f32 / self.grain) as i32;
        for paragraph in text.split('\n') {
            let mut start = 0usize;
            let mut width = 0i32;
            let mut last_space: Option<usize> = None;
            for (i, ch) in paragraph.char_indices() {
                let advance = self.glyph(ch).advance;
                if ch == ' ' {
                    last_space = Some(i);
                } else if width.saturating_add(advance) > max_width && i > start {
                    if let Some(at) = last_space.take().filter(|&s| s >= start) {
                        line(paragraph[start..at].trim_end());
                        start = at + 1;
                        width = self.own_width(&paragraph[start..i]);
                    } else {
                        line(&paragraph[start..i]);
                        start = i;
                        width = 0;
                    }
                }
                width = width.saturating_add(advance);
            }
            line(paragraph[start..].trim_end());
        }
    }
}

/// The room [`format_count`] needs: an `i64` has at most 19 digits and a sign.
pub const COUNT_BUF: usize = 20;

/// `n` in decimal, written into `buf` (a stack array, so a counter drawn every frame allocates nothing).
pub fn format_count(n: i64, buf: &mut [u8; COUNT_BUF]) -> &str {
    let mut at = COUNT_BUF;
    let mut rest = n.unsigned_abs();
    loop {
        at -= 1;
        buf[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if n < 0 {
        at -= 1;
        buf[at] = b'-';
    }
    // Only ASCII digits and a minus sign were written.
    std::str::from_utf8(&buf[at..]).unwrap_or("0")
}

/// What a health or armour value shows as text and as its bar: the value rounded **up** to a whole number and limited
/// to `0..=max`. The original keeps health and armour as whole numbers, a hit's damage cut to one, and shows them as
/// they are; ours are fractional, and rounding up gives the same number after one hit (a player on 0.4 health is alive
/// and shows 1). **Stand-in:** fractions of several hits add up here and can show 1 less than the original.
pub fn vital_text_value(value: f32, max: f32) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    let max = if max.is_finite() { max.max(0.0) } else { 0.0 };
    value.clamp(0.0, max).ceil() as i64
}

/// The text of a script line without its localization key: a line from the game's tables reads
/// `TTRS:<key>=<default text>` and shows the text after the first `=`; any other line is shown as it is (the
/// level picker does the same for level names).
pub fn strip_key(line: &str) -> &str {
    match line.strip_prefix("TTRS:") {
        Some(rest) => rest.split_once('=').map_or(rest, |(_, text)| text),
        None => line,
    }
}
