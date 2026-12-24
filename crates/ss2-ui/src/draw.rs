//! The renderer-independent output of the UI: quads and text runs in canvas units.

use std::borrow::Cow;
use std::ops::Range;

use crate::geometry::{Rect, Vec2};
use crate::menu_skin::MenuImage;

/// Linear RGBA color, each channel 0.0..=1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color(pub [f32; 4]);

/// A filled rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// Where to draw, in canvas units.
    pub rect: Rect,
    /// Fill color.
    pub color: Color,
}

/// A picture of the menus' own set (T10-044), drawn over the quads and under the text. Only the menus'
/// skin has the pictures: the placeholder look leaves them out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    /// Which picture.
    pub image: MenuImage,
    /// Where to draw, in canvas units.
    pub rect: Rect,
    /// What the picture is multiplied with.
    pub tint: Color,
}

/// Horizontal anchoring of a [`TextRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    /// `pos.x` is the left edge.
    Left,
    /// `pos.x` is the horizontal center.
    Center,
    /// `pos.x` is the right edge.
    Right,
}

/// A colour for part of a [`TextRun`].
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpan {
    /// The bytes of [`TextRun::text`] it colours. A range that is empty, reaches past the end or cuts a
    /// character in two colours nothing.
    pub range: Range<usize>,
    /// Their colour.
    pub color: Color,
}

/// A piece of text: one line, or a paragraph when [`wrap`](Self::wrap) is set, broken at its `\n` too.
/// Without `wrap` only the embedded font breaks at `\n`; the menus' bitmap fonts skip it.
///
/// Wrapping here is for text nothing is placed under: whoever draws the run breaks it by its own font, so the
/// caller does not learn how many lines came out. A layout that needs that number (the chat box, the lists of
/// the data wizard and the lobby) keeps breaking its lines by a count of characters.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    /// Anchor position (top edge; horizontal meaning depends on `align`).
    pub pos: Vec2,
    /// The text. Fixed labels are borrowed (`Cow::Borrowed`) so that drawing them allocates nothing; text built at run time is owned.
    pub text: Cow<'static, str>,
    /// Font size in canvas units.
    pub size: f32,
    /// Text color.
    pub color: Color,
    /// Horizontal anchoring.
    pub align: TextAlign,
    /// The widest a line may be, canvas units: the text is broken at spaces and every line is anchored by
    /// `align` at `pos.x`, one and a quarter `size` below the one before. `None`: never broken.
    pub wrap: Option<f32>,
    /// Parts in another colour than `color`, in the order of the text and not overlapping.
    pub spans: Vec<TextSpan>,
}

impl TextRun {
    /// The text cut into pieces of one colour each, in order; together they are the whole text.
    pub fn pieces(&self) -> impl Iterator<Item = (&str, Color)> {
        let text = self.text.as_ref();
        let mut at = 0usize;
        let mut spans = self.spans.iter();
        let mut held: Option<(&str, Color)> = None;
        std::iter::from_fn(move || {
            if let Some(piece) = held.take() {
                return Some(piece);
            }
            for span in spans.by_ref() {
                let Some(inside) = text.get(span.range.clone()) else {
                    continue;
                };
                if inside.is_empty() || span.range.start < at {
                    continue;
                }
                let before = &text[at..span.range.start];
                at = span.range.end;
                if before.is_empty() {
                    return Some((inside, span.color));
                }
                held = Some((inside, span.color));
                return Some((before, self.color));
            }
            let rest = &text[at..];
            at = text.len();
            (!rest.is_empty()).then_some((rest, self.color))
        })
    }
}

/// Everything the UI wants drawn this frame, back to front.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrawList {
    /// Filled rectangles.
    pub quads: Vec<Quad>,
    /// Pictures of the menus' set (drawn after the quads).
    pub pictures: Vec<Picture>,
    /// Text runs (drawn after all quads and pictures).
    pub texts: Vec<TextRun>,
    /// Text runs in the menus' title font whatever their size (drawn with `texts`; the placeholder look
    /// has one font and draws them like the rest).
    pub titles: Vec<TextRun>,
}

impl DrawList {
    /// Empty the list **keeping its capacity**, so that filling it again each frame does not allocate (`docs/UI_BUDGET.md`).
    pub fn clear(&mut self) {
        self.quads.clear();
        self.pictures.clear();
        self.texts.clear();
        self.titles.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_empties_the_list_and_keeps_its_capacity() {
        let mut l = DrawList::default();
        for i in 0..10 {
            l.quads.push(Quad {
                rect: Rect {
                    x: i as f32,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
                color: Color([1.0; 4]),
            });
            l.texts.push(TextRun {
                pos: Vec2 { x: 0.0, y: 0.0 },
                text: "x".into(),
                size: 10.0,
                color: Color([1.0; 4]),
                align: TextAlign::Left,
                wrap: None,
                spans: Vec::new(),
            });
        }
        let (qc, tc) = (l.quads.capacity(), l.texts.capacity());
        l.clear();
        assert!(l.quads.is_empty() && l.texts.is_empty());
        assert_eq!((l.quads.capacity(), l.texts.capacity()), (qc, tc));
    }

    #[test]
    fn spans_cut_the_text_into_coloured_pieces_and_bad_ones_are_left_out() {
        let (base, red, blue) = (
            Color([1.0; 4]),
            Color([1.0, 0.0, 0.0, 1.0]),
            Color([0.0; 4]),
        );
        let span = |range, color| TextSpan { range, color };
        let mut run = TextRun {
            pos: Vec2 { x: 0.0, y: 0.0 },
            text: "Ян: hi".into(),
            size: 10.0,
            color: base,
            align: TextAlign::Left,
            wrap: None,
            spans: vec![span(0..4, red), span(6..8, blue)],
        };
        assert_eq!(
            run.pieces().collect::<Vec<_>>(),
            [("Ян", red), (": ", base), ("hi", blue)]
        );
        // Cuts a letter in two, past the end, empty, and overlapping the one before.
        run.spans = vec![
            span(1..4, red),
            span(4..99, red),
            span(5..5, red),
            span(4..6, blue),
            span(5..8, red),
        ];
        assert_eq!(
            run.pieces().collect::<Vec<_>>(),
            [("Ян", base), (": ", blue), ("hi", base)]
        );
        run.spans.clear();
        assert_eq!(run.pieces().collect::<Vec<_>>(), [("Ян: hi", base)]);
    }

    #[test]
    fn draw_list_default_is_empty() {
        let l = DrawList::default();
        assert!(l.quads.is_empty() && l.texts.is_empty());
    }
}
