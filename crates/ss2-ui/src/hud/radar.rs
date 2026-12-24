//! The radar's picture (T09-291): the dial, the compass letters, the marks and the pointer at the top of the dial.
//! What is shown and where on the dial is the game's (`ss2_game::radar`); this module only draws it.
//!
//! **From the original** (`docs/re/hud-classes-special.md` section 3): the five pictures and their scales, the dial
//! and the letters turning with the player, the outline and the pointer standing still, the marks' reach from the
//! middle and the letters' colour. **Chosen:** the letters' font.

use std::borrow::Cow;
use std::f32::consts::FRAC_PI_2;

use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

use super::{HAlign, HudCmd, HudFrame, HudImage, HudMetrics, HudResources, WHITE};

/// `shep_fStretch`, `shep_fStretchPoints` and `shep_fStretchArrows`: canvas units per texel.
const DIAL_STRETCH: f32 = 0.275;
const DOT_STRETCH: f32 = 0.2;
const ARROW_STRETCH: f32 = 0.25;
/// How far from the middle a mark at the full range is, in dial sides.
const REACH: f32 = 0.45;
/// The compass letters: their distance from the middle in dial sides, how far above the middle their circle's centre
/// is (canvas units), their font's scale and colour. North is the world's +X.
const LETTER_REACH: f32 = 0.36;
const LETTER_RAISE: f32 = 4.0;
const LETTER_SCALE: f32 = 0.125;
const LETTER_COLOR: Color = Color([0.75, 0.75, 0.75, 1.0]);
/// The pointer's half width and half height per texel, canvas units.
const POINTER_HALF: (f32, f32) = (0.2, 0.2222);
/// The size of a letter in the fallback font, canvas units.
const FALLBACK_PX: f32 = 10.0;

/// One mark on the dial.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadarDot {
    /// From the middle in shares of the range: right is `+x`, down is `+y`.
    pub at: (f32, f32),
    /// Its colour.
    pub color: Color,
    /// `Some` for an arrow at the rim, turned this far clockwise from up.
    pub arrow: Option<f32>,
}

/// The radar to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct RadarShown {
    /// The dial's top left corner on the HUD canvas.
    pub corner: (f32, f32),
    /// The player's heading: how far the dial and the letters are turned, radians clockwise.
    pub turn: f32,
    /// The marks, back to front.
    pub dots: Vec<RadarDot>,
}

/// Draw `radar`. Nothing is drawn when the dial's picture did not load.
pub fn radar(m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame, radar: &RadarShown) {
    let Some((w, h)) = (res.image_size)(HudImage::RadarDial) else {
        return;
    };
    let m = &m.anchored(radar.corner);
    let dial = m.rect(
        radar.corner.0,
        radar.corner.1,
        w as f32 * DIAL_STRETCH,
        h as f32 * DIAL_STRETCH,
    );
    let middle = Vec2 {
        x: dial.x + dial.w / 2.0,
        y: dial.y + dial.h / 2.0,
    };
    out.image_rotated(HudImage::RadarDial, dial, radar.turn, WHITE);
    out.image(HudImage::RadarOutline, dial, WHITE);
    letters(m, res, out, middle, dial.w, radar.turn);
    for dot in &radar.dots {
        let (image, stretch) = match dot.arrow {
            Some(_) => (HudImage::RadarArrow, ARROW_STRETCH),
            None => (HudImage::RadarPoint, DOT_STRETCH),
        };
        let Some((w, h)) = (res.image_size)(image) else {
            continue;
        };
        let rect = around(
            Vec2 {
                x: middle.x + dot.at.0 * REACH * dial.w,
                y: middle.y + dot.at.1 * REACH * dial.h,
            },
            m.len(w as f32 * stretch),
            m.len(h as f32 * stretch),
        );
        match dot.arrow {
            Some(angle) => out.image_rotated(image, rect, angle, dot.color),
            None => out.image(image, rect, dot.color),
        }
    }
    if let Some((w, h)) = (res.image_size)(HudImage::RadarPointer) {
        let rect = around(
            Vec2 {
                x: middle.x,
                y: dial.y,
            },
            m.len(2.0 * POINTER_HALF.0 * w as f32),
            m.len(2.0 * POINTER_HALF.1 * h as f32),
        );
        out.image(HudImage::RadarPointer, rect, WHITE);
    }
}

fn around(centre: Vec2, w: f32, h: f32) -> Rect {
    Rect {
        x: centre.x - w / 2.0,
        y: centre.y - h / 2.0,
        w,
        h,
    }
}

fn letters(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    middle: Vec2,
    side: f32,
    turn: f32,
) {
    for (quarter, letter) in ["N", "E", "S", "W"].into_iter().enumerate() {
        // At no turn the player faces -Z, and north (+X) is to the right.
        let angle = turn + quarter as f32 * FRAC_PI_2;
        let at = Vec2 {
            x: middle.x + angle.cos() * LETTER_REACH * side,
            y: middle.y - m.len(LETTER_RAISE) + angle.sin() * LETTER_REACH * side,
        };
        match res.messages {
            Some(font) => font.draw_line(
                out,
                letter,
                at,
                m.len(LETTER_SCALE),
                HAlign::Center,
                LETTER_COLOR,
            ),
            None => out.cmds.push(HudCmd::Text {
                pos: at,
                text: Cow::Borrowed(letter),
                px: m.len(FALLBACK_PX),
                color: LETTER_COLOR,
                align: HAlign::Center,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size_of(image: HudImage) -> Option<(u32, u32)> {
        Some(match image {
            HudImage::RadarDial | HudImage::RadarOutline => (256, 256),
            _ => (32, 32),
        })
    }

    fn drawn(radar_shown: &RadarShown, sizes: &dyn Fn(HudImage) -> Option<(u32, u32)>) -> HudFrame {
        let m = HudMetrics::new(640, 480).unwrap();
        let res = HudResources {
            numbers: None,
            messages: None,
            image_size: sizes,
        };
        let mut out = HudFrame::default();
        radar(&m, &res, &mut out, radar_shown);
        out
    }

    fn centre(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn the_dial_turns_and_the_marks_reach_045_of_its_side() {
        let shown = RadarShown {
            corner: (560.0, 45.0),
            turn: 1.25,
            dots: vec![
                RadarDot {
                    at: (0.5, -1.0),
                    color: WHITE,
                    arrow: None,
                },
                RadarDot {
                    at: (-1.0, 0.0),
                    color: WHITE,
                    arrow: Some(-FRAC_PI_2),
                },
            ],
        };
        let frame = drawn(&shown, &size_of);
        let HudCmd::RotatedImage {
            image: HudImage::RadarDial,
            rect,
            angle,
            ..
        } = frame.cmds[0]
        else {
            panic!("the dial comes first: {:?}", frame.cmds[0]);
        };
        assert_eq!(angle, 1.25);
        assert!((rect.x - 560.0).abs() < 1.0e-3 && (rect.w - 70.4).abs() < 1.0e-3);
        let (cx, cy) = centre(rect);
        let dot = frame.cmds.iter().find_map(|c| match c {
            HudCmd::Image {
                image: HudImage::RadarPoint,
                rect,
                ..
            } => Some(centre(*rect)),
            _ => None,
        });
        let (x, y) = dot.expect("a dot");
        assert!((x - (cx + 0.5 * 0.45 * 70.4)).abs() < 1.0e-3);
        assert!((y - (cy - 0.45 * 70.4)).abs() < 1.0e-3);
        assert!(frame.cmds.iter().any(|c| matches!(
            c,
            HudCmd::RotatedImage { image: HudImage::RadarArrow, angle, .. } if *angle == -FRAC_PI_2
        )));
        // North is at the dial's turn from the right.
        let north = frame.cmds.iter().find_map(|c| match c {
            HudCmd::Text { pos, text, .. } if text == "N" => Some(*pos),
            _ => None,
        });
        let north = north.expect("north");
        assert!((north.x - (cx + 1.25f32.cos() * 0.36 * 70.4)).abs() < 1.0e-3);
        assert!((north.y - (cy - 4.0 + 1.25f32.sin() * 0.36 * 70.4)).abs() < 1.0e-3);
    }

    #[test]
    fn without_the_dials_picture_nothing_is_drawn() {
        let shown = RadarShown {
            corner: (560.0, 45.0),
            turn: 0.0,
            dots: Vec::new(),
        };
        assert!(drawn(&shown, &|_| None).cmds.is_empty());
    }
}
