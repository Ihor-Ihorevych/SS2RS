//! Where the HUD lies in a window (T10-003; `docs/re/hud-classes.md` section 5 "Canvas").
//!
//! The original lays every element out on a **640 x 480** canvas that it stretches over the whole draw port, and
//! multiplies element sizes by a scale factor derived from the aspect ratio. This port keeps the first half as
//! it is (a position `(x, y)` maps to `x / 640` of the HUD area's width and `y / 480` of its height, so the
//! health stays in the left corner and the ammunition in the right one at any aspect ratio) and makes the factor
//! uniform: sizes scale with the smaller of the two axes, so icons are never stretched. **Chosen, not read:** the
//! HUD area is the window capped at 21:9 and centred (the safe area of `docs/UI_SCALING.md`), so on a wider
//! screen the corners do not drift to the far edges of the monitor.
//!
//! The HUD is drawn in **window pixels**; the app turns them into canvas units with the renderer's own canvas
//! (`ss2_ui::Canvas::to_canvas`), the way the cutscene bars are.

use crate::accessibility::TEXT_SCALE_RANGE;
use crate::geometry::{Rect, Vec2};

/// The width of the original's HUD canvas.
pub const HUD_W: f32 = 640.0;
/// The height of the original's HUD canvas.
pub const HUD_H: f32 = 480.0;

/// The widest region the HUD spreads over, as width over height (21:9).
pub const MAX_ASPECT: f32 = 21.0 / 9.0;
/// The same for a player who wants the HUD closer to the middle of a wide screen (16:9, T10-057).
pub const NARROW_ASPECT: f32 = 16.0 / 9.0;

/// Strips along the window's edges, in window pixels, that the HUD keeps out of: a phone's notch, rounded corners and
/// gesture bar (T03-008).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    /// From the left edge.
    pub left: f32,
    /// From the top edge.
    pub top: f32,
    /// From the right edge.
    pub right: f32,
    /// From the bottom edge.
    pub bottom: f32,
}

/// How the 640 x 480 HUD canvas lies in a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudMetrics {
    /// The window size in pixels.
    pub window: (f32, f32),
    /// The region the HUD canvas is stretched over, in window pixels.
    pub area: Rect,
    /// Pixels per canvas unit for sizes (the same on both axes).
    pub scale: f32,
    /// The player's UI size (T10-080), 1.0 unless set: each element of the HUD takes it through [`HudMetrics::anchored`].
    pub user: f32,
    /// The player's text size (the accessibility option, T10-010b), 1.0 unless set: only letters take it.
    pub text: f32,
    /// The lowest line of text, window pixels, on a display whose system scale factor is above 100 % (T10-057b); 0 is none.
    pub min_text_px: f32,
}

impl HudMetrics {
    /// The metrics for a window of `width` by `height` pixels; `None` for a window with no area.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        Self::with_insets(width, height, Insets::default())
    }

    /// The metrics for a window of `width` by `height` pixels whose edges, `insets` deep, the HUD stays out of: the
    /// canvas is stretched over what is left, at most 21:9 and centred in it. `None` for a window with no area, or one
    /// the insets leave none of.
    pub fn with_insets(width: u32, height: u32, insets: Insets) -> Option<Self> {
        Self::within(width, height, insets, MAX_ASPECT)
    }

    /// [`HudMetrics::with_insets`] with the HUD at most `max_aspect` wide (width over height).
    pub fn within(width: u32, height: u32, insets: Insets, max_aspect: f32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let (w, h) = (width as f32, height as f32);
        let side = |inset: f32| {
            if inset.is_finite() {
                inset.max(0.0)
            } else {
                0.0
            }
        };
        let (left, top) = (side(insets.left), side(insets.top));
        let safe_w = w - left - side(insets.right);
        let safe_h = h - top - side(insets.bottom);
        if safe_w < 1.0 || safe_h < 1.0 {
            return None;
        }
        let area_w = safe_w.min(safe_h * max_aspect);
        let area = Rect {
            x: left + (safe_w - area_w) / 2.0,
            y: top,
            w: area_w,
            h: safe_h,
        };
        Some(Self {
            window: (w, h),
            area,
            scale: (area.w / HUD_W).min(area.h / HUD_H),
            user: 1.0,
            text: 1.0,
            min_text_px: 0.0,
        })
    }

    /// The same metrics for a player who wants the HUD at `user` of its size, from 0.5 to 1.0 as the menus take it. Nothing moves until an element
    /// asks for its own metrics with [`HudMetrics::anchored`].
    #[must_use]
    pub fn with_user_scale(mut self, user: f32) -> Self {
        self.user = if user.is_finite() {
            user.clamp(0.5, 1.0)
        } else {
            1.0
        };
        self
    }

    /// These metrics with letters `text` times as big.
    #[must_use]
    pub fn with_text_scale(mut self, text: f32) -> Self {
        self.text = if text.is_finite() && text > 0.0 {
            text.clamp(TEXT_SCALE_RANGE.0, TEXT_SCALE_RANGE.1)
        } else {
            1.0
        };
        self
    }

    /// These metrics with no line of text below `px` window pixels.
    #[must_use]
    pub fn with_min_text(mut self, px: f32) -> Self {
        self.min_text_px = if px.is_finite() { px.max(0.0) } else { 0.0 };
        self
    }

    /// Window pixels per texel of a bitmap font whose lines are `line_height` texels high, drawn at `scale` canvas units
    /// per texel and `grow` times as big; raised so that a line is never below [`HudMetrics::min_text_px`].
    pub fn font_px(&self, scale: f32, line_height: i32, grow: f32) -> f32 {
        let px = self.len(scale) * grow;
        if self.min_text_px > 0.0 && line_height > 0 && px > 0.0 {
            px.max(self.min_text_px / line_height as f32)
        } else {
            px
        }
    }

    /// The metrics of the element that stands at HUD canvas point `at`: its sizes, and its distances from the corner, edge or middle of the HUD area
    /// nearest to `at` (by thirds of the canvas), shrink by the player's UI size. So every element keeps its corner and its parts stay together.
    /// The window, and with it the crosshair's place, stays.
    #[must_use]
    pub fn anchored(&self, at: (f32, f32)) -> Self {
        let u = self.user;
        if u >= 1.0 {
            return *self;
        }
        let part = |v: f32, whole: f32| {
            if v < whole / 3.0 {
                0.0
            } else if v > whole * 2.0 / 3.0 {
                1.0
            } else {
                0.5
            }
        };
        let ax = self.area.x + self.area.w * part(at.0, HUD_W);
        let ay = self.area.y + self.area.h * part(at.1, HUD_H);
        Self {
            area: Rect {
                x: ax + (self.area.x - ax) * u,
                y: ay + (self.area.y - ay) * u,
                w: self.area.w * u,
                h: self.area.h * u,
            },
            scale: self.scale * u,
            // Taken once: the result must not shrink again.
            user: 1.0,
            text: self.text,
            min_text_px: self.min_text_px,
            ..*self
        }
    }

    /// Where the HUD canvas point `(x, y)` is, in window pixels.
    pub fn point(&self, x: f32, y: f32) -> Vec2 {
        Vec2 {
            x: self.area.x + x / HUD_W * self.area.w,
            y: self.area.y + y / HUD_H * self.area.h,
        }
    }

    /// A length of `units` canvas units, in pixels.
    pub fn len(&self, units: f32) -> f32 {
        units * self.scale
    }

    /// The rectangle at HUD canvas point `(x, y)` of `w` by `h` canvas units, in window pixels.
    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let p = self.point(x, y);
        Rect {
            x: p.x,
            y: p.y,
            w: self.len(w),
            h: self.len(h),
        }
    }

    /// The centre of the window, where the crosshair is.
    pub fn center(&self) -> Vec2 {
        Vec2 {
            x: self.window.0 / 2.0,
            y: self.window.1 / 2.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hud_at_the_full_size_is_where_it_was() {
        let m = HudMetrics::new(1920, 1080).unwrap().with_user_scale(1.0);
        for at in [(20.0, 440.0), (320.0, 32.0), (620.0, 445.0)] {
            assert_eq!(m.anchored(at), m, "{at:?}");
        }
    }

    #[test]
    fn a_smaller_hud_keeps_its_corners_and_its_parts_together() {
        let full = HudMetrics::new(1920, 1080).unwrap();
        let half = full.with_user_scale(0.5);
        // The bottom-left element: its distance from that corner and its size halve.
        let left = half.anchored((30.0, 440.0));
        let (a, b) = (full.point(30.0, 440.0), left.point(30.0, 440.0));
        assert!((b.x - a.x / 2.0).abs() < 0.01);
        assert!((1080.0 - b.y - (1080.0 - a.y) / 2.0).abs() < 0.01);
        // Two parts 100 canvas units apart stay as far apart as their sizes say.
        let apart = left.point(130.0, 440.0).x - left.point(30.0, 440.0).x;
        let was = full.point(130.0, 440.0).x - full.point(30.0, 440.0).x;
        assert!((apart - was / 2.0).abs() < 0.01 && (left.len(10.0) - full.len(5.0)).abs() < 0.01);
        // The top middle one stays on the middle line at the top, the bottom right one at its corner.
        let top = half.anchored((320.0, 32.0)).point(320.0, 32.0);
        assert!(
            (top.x - 960.0).abs() < 0.01 && (top.y - full.point(320.0, 32.0).y / 2.0).abs() < 0.01
        );
        let right = half.anchored((620.0, 445.0)).point(620.0, 445.0);
        assert!((1920.0 - right.x - (1920.0 - full.point(620.0, 445.0).x) / 2.0).abs() < 0.01);
        // The crosshair's place does not move.
        assert_eq!(left.center(), full.center());
    }

    #[test]
    fn no_insets_is_the_whole_window_as_before() {
        let plain = HudMetrics::new(2400, 1080).unwrap();
        assert_eq!(
            HudMetrics::with_insets(2400, 1080, Insets::default()),
            Some(plain)
        );
        assert_eq!(plain.area.x, 0.0);
        assert_eq!(plain.area.w, 2400.0);
    }

    #[test]
    fn a_narrow_hud_stays_in_the_middle_of_a_wide_window_and_changes_nothing_at_16_9() {
        let none = Insets::default();
        let wide = HudMetrics::within(3440, 1440, none, NARROW_ASPECT).unwrap();
        assert!((wide.area.w - 2560.0).abs() < 0.01 && (wide.area.x - 440.0).abs() < 0.01);
        assert_eq!(wide.center(), HudMetrics::new(3440, 1440).unwrap().center());
        assert_eq!(
            HudMetrics::within(1920, 1080, none, NARROW_ASPECT),
            HudMetrics::new(1920, 1080)
        );
    }

    #[test]
    fn the_hud_stays_inside_a_notch_and_a_gesture_bar() {
        // A phone in landscape: a notch on the left, rounded corners on the right, a bar at the bottom.
        let insets = Insets {
            left: 120.0,
            top: 0.0,
            right: 40.0,
            bottom: 30.0,
        };
        let m = HudMetrics::with_insets(2400, 1080, insets).unwrap();
        assert_eq!(m.area.x, 120.0, "the left edge of the HUD clears the notch");
        assert_eq!(
            m.area.x + m.area.w,
            2360.0,
            "the right edge clears the corner"
        );
        assert_eq!(m.area.y + m.area.h, 1050.0, "the bottom clears the bar");
        // The health in the bottom-left corner of the HUD canvas lies inside the safe area.
        let corner = m.point(0.0, HUD_H);
        assert_eq!((corner.x, corner.y), (120.0, 1050.0));
        // Sizes follow the smaller safe side, so nothing is stretched.
        assert_eq!(m.scale, (2240.0f32 / HUD_W).min(1050.0 / HUD_H));
    }

    #[test]
    fn a_very_wide_safe_area_is_still_capped_at_21_by_9_and_centred_in_it() {
        let insets = Insets {
            left: 100.0,
            ..Insets::default()
        };
        let m = HudMetrics::with_insets(4000, 1000, insets).unwrap();
        let capped = 1000.0 * MAX_ASPECT;
        assert!((m.area.w - capped).abs() < 0.01);
        let free = 3900.0 - capped;
        assert!((m.area.x - (100.0 + free / 2.0)).abs() < 0.01);
    }

    #[test]
    fn insets_that_leave_no_room_or_make_no_sense_do_no_harm() {
        let all = Insets {
            left: 1000.0,
            right: 1000.0,
            ..Insets::default()
        };
        assert_eq!(HudMetrics::with_insets(1920, 1080, all), None);
        let junk = Insets {
            left: f32::NAN,
            top: -50.0,
            right: f32::INFINITY,
            bottom: 0.0,
        };
        assert_eq!(
            HudMetrics::with_insets(1920, 1080, junk),
            HudMetrics::new(1920, 1080),
            "not a number, negative or infinite: no inset"
        );
    }
}
