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

use crate::geometry::{Rect, Vec2};

/// The width of the original's HUD canvas.
pub const HUD_W: f32 = 640.0;
/// The height of the original's HUD canvas.
pub const HUD_H: f32 = 480.0;

/// The widest region the HUD spreads over, as width over height (21:9).
const MAX_ASPECT: f32 = 21.0 / 9.0;

/// How the 640 x 480 HUD canvas lies in a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudMetrics {
    /// The window size in pixels.
    pub window: (f32, f32),
    /// The region the HUD canvas is stretched over, in window pixels.
    pub area: Rect,
    /// Pixels per canvas unit for sizes (the same on both axes).
    pub scale: f32,
}

impl HudMetrics {
    /// The metrics for a window of `width` by `height` pixels; `None` for a window with no area.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let (w, h) = (width as f32, height as f32);
        let area_w = w.min(h * MAX_ASPECT);
        let area = Rect {
            x: (w - area_w) / 2.0,
            y: 0.0,
            w: area_w,
            h,
        };
        Some(Self {
            window: (w, h),
            area,
            scale: (area.w / HUD_W).min(area.h / HUD_H),
        })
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
