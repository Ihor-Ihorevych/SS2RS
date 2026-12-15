//! The sniper rifle's scope overlay (T09-015m, `CSniperWeaponEntity::Render`, `docs/re/weapon-view.md` section 6).
//!
//! While the sniper is zoomed the original draws, on a 640 x 480 virtual screen stretched over the view and instead of the weapon model: two grey
//! lines through the middle (a vertical one at x 320, a horizontal one at y 240), the wheel picture at the centre (tinted by the aimed entity's colour at
//! half opacity, white when nothing is aimed at), the mask picture as four mirrored quarters of 240 by 240 centred at (200, 120), (440, 120), (200, 360)
//! and (440, 360), black bars over x 0 to 80 and 560 to 640, the eye picture at (480, 230) and the arrow at (160, 230), the LED at (285, 275) (green when the
//! weapon is ready, red otherwise) and two lines of text at y 245 in a light blue: the zoom factor right aligned at x 488 and the distance to the aimed point at
//! x 152 (`---.-` when nothing is aimed at). A picture is drawn at its own size in texels, the positions are its centre.
//!
//! **Stand-ins:** the wheel's turn is not recoverable from the original (its angle is not visible in the decompiled code), so the wheel here turns once
//! over the zoom ramp; the zoom factor's text format (one decimal) is a guess; the original's own font for the two numbers is not known, so the
//! counters' font is used; the aimed entity's colour is red for an enemy the original may aim at and white otherwise.

use crate::draw::Color;
use crate::geometry::Rect;

use super::{HAlign, HudFrame, HudImage, HudMetrics, HudResources};

/// What the scope shows this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeShown {
    /// The zoom factor: 1 over the view's field-of-view multiplier (2 at the press, 4 fully zoomed in single player).
    pub zoom: f32,
    /// The distance in metres to the aimed point; `None` writes `---.-`.
    pub distance: Option<f32>,
    /// The LED is green: the weapon is idle or bored, ready to fire.
    pub ready: bool,
    /// The aimed entity's colour (the wheel's tint, at half opacity); `None` when nothing is aimed at.
    pub aimed_color: Option<Color>,
    /// The wheel's turn in radians (**stand-in**, module docs).
    pub wheel_angle: f32,
}

const LINE_GREY: Color = Color([0.498, 0.498, 0.498, 1.0]);
const TEXT: Color = Color([0.749, 0.749, 1.0, 1.0]);
const BLACK: Color = Color([0.0, 0.0, 0.0, 1.0]);
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);
const GREEN: Color = Color([0.0, 1.0, 0.0, 1.0]);
const RED: Color = Color([1.0, 0.0, 0.0, 1.0]);
/// The size of one quarter of the mask on the 640 x 480 screen.
const QUARTER: f32 = 240.0;
/// The scale of the two numbers (the counters' font; **chosen**).
const TEXT_SCALE: f32 = 0.12;
/// Their size in the fallback font, canvas units (**chosen**).
const FALLBACK_PX: f32 = 14.0;

/// The text of the distance readout.
#[must_use]
pub fn distance_text(distance: Option<f32>) -> String {
    match distance {
        Some(d) if d.is_finite() && d >= 0.0 => format!("{d:.1}"),
        _ => "---.-".to_owned(),
    }
}

/// Draw the scope of `scope` into `out` (appending).
pub fn sniper_scope(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    scope: &ScopeShown,
) {
    // A picture of the scope's, centred at (x, y) of the virtual screen, at its size in texels.
    let centred = |image: HudImage, x: f32, y: f32| {
        (res.image_size)(image).map(|(w, h)| {
            let (w, h) = (m.len(w as f32), m.len(h as f32));
            let c = m.point(x, y);
            Rect {
                x: c.x - w / 2.0,
                y: c.y - h / 2.0,
                w,
                h,
            }
        })
    };
    // The 640 x 480 screen is stretched over the HUD area as the original stretches it; the small pieces keep their shape.
    let stretched = |x: f32, y: f32, w: f32, h: f32| {
        let (a, b) = (m.point(x, y), m.point(x + w, y + h));
        Rect {
            x: a.x,
            y: a.y,
            w: b.x - a.x,
            h: b.y - a.y,
        }
    };
    let line = m.len(1.0).max(1.0);
    let (a, b) = (m.point(320.0, 0.0), m.point(320.0, 480.0));
    out.quad(
        Rect {
            x: a.x - line / 2.0,
            y: a.y,
            w: line,
            h: b.y - a.y,
        },
        LINE_GREY,
    );
    let (a, b) = (m.point(0.0, 240.0), m.point(640.0, 240.0));
    out.quad(
        Rect {
            x: a.x,
            y: a.y - line / 2.0,
            w: b.x - a.x,
            h: line,
        },
        LINE_GREY,
    );
    if let Some(rect) = centred(HudImage::SniperWheel, 320.0, 240.0) {
        let mut tint = scope.aimed_color.unwrap_or(WHITE);
        tint.0[3] = 0.5;
        out.image_rotated(HudImage::SniperWheel, rect, scope.wheel_angle, tint);
    }
    if (res.image_size)(HudImage::SniperMask).is_some() {
        // The picture's bright corner is its bottom left; each quarter turns it to the middle of the screen.
        for (x, y, flip_x, flip_y) in [
            (200.0, 120.0, true, false),
            (440.0, 120.0, false, false),
            (200.0, 360.0, true, true),
            (440.0, 360.0, false, true),
        ] {
            let rect = stretched(x - QUARTER / 2.0, y - QUARTER / 2.0, QUARTER, QUARTER);
            let (u0, u1) = if flip_x { (1.0, 0.0) } else { (0.0, 1.0) };
            let (v0, v1) = if flip_y { (1.0, 0.0) } else { (0.0, 1.0) };
            out.image_uv(HudImage::SniperMask, rect, [u0, v0, u1, v1], WHITE);
        }
    }
    for x in [0.0, 560.0] {
        out.quad(stretched(x, 0.0, 80.0, 480.0), BLACK);
    }
    for (image, x, y) in [
        (HudImage::SniperEye, 480.0, 230.0),
        (HudImage::SniperArrow, 160.0, 230.0),
    ] {
        if let Some(rect) = centred(image, x, y) {
            out.image(image, rect, WHITE);
        }
    }
    if let Some(rect) = centred(HudImage::SniperLed, 285.0, 275.0) {
        out.image(
            HudImage::SniperLed,
            rect,
            if scope.ready { GREEN } else { RED },
        );
    }
    let zoom = format!("{:.1}", scope.zoom);
    let distance = distance_text(scope.distance);
    for (text, x, align) in [
        (zoom, 488.0, HAlign::Right),
        (distance, 152.0, HAlign::Left),
    ] {
        let at = m.point(x, 245.0);
        if let Some(font) = res.numbers {
            font.draw_line(out, &text, at, m.len(TEXT_SCALE), align, TEXT);
        } else {
            out.cmds.push(super::HudCmd::Text {
                pos: at,
                text: text.into(),
                px: m.len(FALLBACK_PX),
                color: TEXT,
                align,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(image: HudImage) -> Option<(u32, u32)> {
        match image {
            HudImage::SniperMask => Some((256, 256)),
            HudImage::SniperWheel => Some((128, 128)),
            HudImage::SniperEye | HudImage::SniperArrow => Some((32, 32)),
            HudImage::SniperLed => Some((16, 16)),
            _ => None,
        }
    }

    fn shown(ready: bool) -> ScopeShown {
        ScopeShown {
            zoom: 3.25,
            distance: Some(42.04),
            ready,
            aimed_color: None,
            wheel_angle: 0.0,
        }
    }

    fn draw(scope: &ScopeShown) -> HudFrame {
        let m = HudMetrics::new(640, 480).unwrap();
        let res = HudResources {
            numbers: None,
            messages: None,
            image_size: &sizes,
        };
        let mut out = HudFrame::default();
        sniper_scope(&m, &res, &mut out, scope);
        out
    }

    fn count(frame: &HudFrame, image: HudImage) -> usize {
        frame
            .cmds
            .iter()
            .filter(|c| match c {
                super::super::HudCmd::Image { image: i, .. }
                | super::super::HudCmd::RotatedImage { image: i, .. } => *i == image,
                _ => false,
            })
            .count()
    }

    /// The mask is four quarters, the other pieces one each.
    #[test]
    fn the_scope_draws_its_pieces() {
        let f = draw(&shown(true));
        assert_eq!(count(&f, HudImage::SniperMask), 4);
        for image in [
            HudImage::SniperWheel,
            HudImage::SniperEye,
            HudImage::SniperArrow,
            HudImage::SniperLed,
        ] {
            assert_eq!(count(&f, image), 1, "{image:?}");
        }
    }

    /// A picture that did not load is skipped and the rest is drawn.
    #[test]
    fn a_missing_picture_is_skipped() {
        let m = HudMetrics::new(640, 480).unwrap();
        let none = |_: HudImage| None;
        let res = HudResources {
            numbers: None,
            messages: None,
            image_size: &none,
        };
        let mut out = HudFrame::default();
        sniper_scope(&m, &res, &mut out, &shown(true));
        assert_eq!(count(&out, HudImage::SniperMask), 0);
        assert!(
            !out.cmds.is_empty(),
            "the lines, the bars and the text stay"
        );
    }

    /// The LED is green when the weapon is ready and red otherwise.
    #[test]
    fn the_led_follows_the_weapon() {
        let tint = |ready| {
            draw(&shown(ready))
                .cmds
                .iter()
                .find_map(|c| match c {
                    super::super::HudCmd::Image {
                        image: HudImage::SniperLed,
                        tint,
                        ..
                    } => Some(*tint),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(tint(true), GREEN);
        assert_eq!(tint(false), RED);
    }

    /// The distance reads `---.-` with nothing aimed at.
    #[test]
    fn the_distance_reads_dashes_without_a_target() {
        assert_eq!(distance_text(None), "---.-");
        assert_eq!(distance_text(Some(42.04)), "42.0");
        assert_eq!(distance_text(Some(f32::NAN)), "---.-");
    }
}
