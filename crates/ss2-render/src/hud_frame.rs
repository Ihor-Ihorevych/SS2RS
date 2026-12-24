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
                let align = match align {
                    HAlign::Left => TextAlign::Left,
                    HAlign::Center => TextAlign::Center,
                    HAlign::Right => TextAlign::Right,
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

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use ss2_ui::Color;

    use super::*;
    use crate::ui_frame::UiCommand;

    /// The HUD's plain text (an install without its bitmap fonts) keeps the alignment it was given.
    #[test]
    fn plain_hud_text_keeps_its_alignment() {
        let aligns = [HAlign::Left, HAlign::Center, HAlign::Right];
        let hud = HudFrame {
            cmds: aligns
                .map(|align| HudCmd::Text {
                    pos: Vec2 { x: 600.0, y: 10.0 },
                    text: Cow::Borrowed("100"),
                    px: 20.0,
                    color: Color([1.0; 4]),
                    align,
                })
                .into(),
            ..HudFrame::default()
        };
        let canvas = Canvas::fit(640, 480).unwrap();
        let mut out = UiFrame::new();
        push_hud_frame(&hud, &canvas, &|_| None, &mut out);
        let drawn: Vec<TextAlign> = out
            .commands()
            .iter()
            .filter_map(|c| match c {
                UiCommand::Text(t) => Some(t.align),
                _ => None,
            })
            .collect();
        assert_eq!(
            drawn,
            [TextAlign::Left, TextAlign::Center, TextAlign::Right]
        );
    }
}
