//! The HUD's frame in the renderer's own commands (T10-003).
//!
//! `ss2_ui::hud` draws in **window pixels** and names its pictures by role ([`HudImage`]); the renderer draws in
//! canvas units ([`Canvas`]) and names pictures by [`ImageHandle`]. [`push_hud_frame`] is the one conversion, used by
//! the app and by the golden tests alike.

use ss2_ui::hud::{HAlign, HudCmd, HudFrame, HudImage};
use ss2_ui::{Canvas, Rect, TextAlign, Vec2};

use crate::nine_slice::UvRect;
use crate::ui_frame::{Filter, ImageHandle, UiFrame};

/// Append the commands of `hud` to `out`, mapped through `canvas` (the one the renderer draws `out` with:
/// `Canvas::fit` of the target size). `image_of` gives the picture registered for a role; a command whose picture
/// it does not know is skipped. Pictures are sampled bilinearly (they are scaled).
pub fn push_hud_frame(
    hud: &HudFrame,
    canvas: &Canvas,
    image_of: &dyn Fn(HudImage) -> Option<ImageHandle>,
    out: &mut UiFrame,
) {
    let to_rect = |r: &Rect| {
        let a = canvas.to_canvas(Vec2 { x: r.x, y: r.y });
        let b = canvas.to_canvas(Vec2 {
            x: r.x + r.w,
            y: r.y + r.h,
        });
        Rect {
            x: a.x,
            y: a.y,
            w: b.x - a.x,
            h: b.y - a.y,
        }
    };
    for cmd in &hud.cmds {
        match cmd {
            HudCmd::Quad { rect, color } => {
                out.quad(to_rect(rect), *color);
            }
            HudCmd::Image {
                image,
                rect,
                uv,
                tint,
            } => {
                let Some(handle) = image_of(*image) else {
                    continue;
                };
                out.image_ex(
                    handle,
                    to_rect(rect),
                    UvRect {
                        u0: uv[0],
                        v0: uv[1],
                        u1: uv[2],
                        v1: uv[3],
                    },
                    *tint,
                    Filter::Linear,
                );
            }
            HudCmd::RotatedImage {
                image,
                rect,
                angle,
                tint,
            } => {
                let Some(handle) = image_of(*image) else {
                    continue;
                };
                out.image_rotated(
                    handle,
                    to_rect(rect),
                    UvRect::FULL,
                    *tint,
                    Filter::Linear,
                    *angle,
                );
            }
            HudCmd::Text {
                pos,
                text,
                px,
                color,
                align,
            } => {
                // The renderer anchors text at its left edge or its middle only.
                let align = match align {
                    HAlign::Center => TextAlign::Center,
                    HAlign::Left | HAlign::Right => TextAlign::Left,
                };
                out.text(
                    canvas.to_canvas(*pos),
                    text.clone(),
                    px / canvas.scale,
                    *color,
                    align,
                );
            }
        }
    }
}
