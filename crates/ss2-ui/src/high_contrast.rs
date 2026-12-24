//! The high-contrast accessibility option (T10-010b), as a last pass over what was drawn: letters as bright as the contrast
//! asks with a black edge, backgrounds behind them darker, bars solid. Without the option nothing runs, so the default
//! look is untouched.

use crate::accessibility::{AccessibilitySettings, ensure_contrast, relative_luminance};
use crate::draw::{Color, DrawList};
use crate::hud::{HudCmd, HudFrame, HudImage};
use crate::menu_skin::MenuImage;
use crate::theme;

/// Below this luminance a colour is a shadow or a box, not a letter.
const DARK: f32 = 0.05;
/// How much of the menus' blue picture is left behind their text.
const BACKGROUND_DIM: f32 = 0.35;
/// The focused row of the placeholder look.
const FOCUS: Color = Color([1.0, 0.85, 0.0, 1.0]);

fn contrast() -> f32 {
    AccessibilitySettings {
        high_contrast: true,
        ..AccessibilitySettings::default()
    }
    .text_contrast()
}

fn rgb(c: Color) -> [f32; 3] {
    [c.0[0], c.0[1], c.0[2]]
}

/// A letter's colour: a shadow goes to plain black, anything else is raised until it stands out against black. The
/// opacity stays, so fading lines still fade.
fn letter(c: Color) -> Color {
    let [r, g, b] = if relative_luminance(rgb(c)) < DARK {
        [0.0; 3]
    } else {
        ensure_contrast(rgb(c), [0.0; 3], contrast())
    };
    Color([r, g, b, c.0[3]])
}

fn is_font(image: HudImage) -> bool {
    matches!(
        image,
        HudImage::NumberFont
            | HudImage::MessageFont
            | HudImage::Menu(MenuImage::ZurichFont | MenuImage::VerdanaFont)
    )
}

fn is_letter(cmd: &HudCmd) -> bool {
    match cmd {
        HudCmd::Image { image, .. } => is_font(*image),
        HudCmd::Text { .. } => true,
        _ => false,
    }
}

/// The black edge of one bright letter, `None` for a shadow (it is one already).
fn edges(cmd: &HudCmd) -> Option<[HudCmd; 2]> {
    let (color, size) = match cmd {
        HudCmd::Image { rect, tint, .. } => (*tint, rect.h),
        HudCmd::Text { px, color, .. } => (*color, *px),
        _ => return None,
    };
    if relative_luminance(rgb(color)) < DARK {
        return None;
    }
    let off = (size / 16.0).max(1.0);
    let black = Color([0.0, 0.0, 0.0, color.0[3]]);
    Some([-off, off].map(|d| {
        let mut edge = cmd.clone();
        match &mut edge {
            HudCmd::Image { rect, tint, .. } => {
                rect.x += d;
                rect.y += d;
                *tint = black;
            }
            HudCmd::Text { pos, color, .. } => {
                pos.x += d;
                pos.y += d;
                *color = black;
            }
            _ => {}
        }
        edge
    }))
}

/// A box, a picture behind text or a bar, made to stand out.
fn solid(cmd: &mut HudCmd) {
    match cmd {
        HudCmd::Quad { color, .. } => {
            // Twice as solid: a fading box still fades.
            if relative_luminance(rgb(*color)) < DARK {
                color.0[3] = (color.0[3] * 2.0).min(1.0);
            }
        }
        HudCmd::Image { image, tint, .. } => match image {
            HudImage::Menu(MenuImage::Background) => {
                for c in &mut tint.0[..3] {
                    *c *= BACKGROUND_DIM;
                }
            }
            HudImage::BarFillTile
            | HudImage::BarFillCorner
            | HudImage::BarFillBoxCorner
            | HudImage::BarFillTile2
            | HudImage::BarFillCorner2
                if tint.0[3] > 0.0 =>
            {
                tint.0[3] = 1.0;
            }
            _ => {}
        },
        _ => {}
    }
}

/// The pass over a frame of the HUD or of the menus in the original's look.
pub fn frame(out: &mut HudFrame) {
    let mut cmds = std::mem::take(&mut out.cmds).into_iter().peekable();
    let mut run: Vec<HudCmd> = Vec::new();
    while let Some(mut cmd) = cmds.next() {
        if !is_letter(&cmd) {
            solid(&mut cmd);
            out.cmds.push(cmd);
            continue;
        }
        // The edges of a whole run of letters go under all of them, so no edge lies over its neighbour.
        run.push(cmd);
        while let Some(next) = cmds.next_if(is_letter) {
            run.push(next);
        }
        for cmd in &run {
            out.cmds.extend(edges(cmd).into_iter().flatten());
        }
        for mut cmd in run.drain(..) {
            match &mut cmd {
                HudCmd::Image { tint, .. } => *tint = letter(*tint),
                HudCmd::Text { color, .. } => *color = letter(*color),
                _ => {}
            }
            out.cmds.push(cmd);
        }
    }
}

/// The pass over a screen in the placeholder look (no game data): dark boxes go black, the focused one yellow, and
/// every text stands out against the box it lies on.
pub fn list(list: &mut DrawList) {
    for quad in &mut list.quads {
        if quad.color == theme::FOCUSED {
            quad.color = FOCUS;
        } else if relative_luminance(rgb(quad.color)) < 0.18 && quad.color.0[3] > 0.0 {
            quad.color = Color([0.0, 0.0, 0.0, (quad.color.0[3] * 2.0).min(1.0)]);
        }
    }
    for run in list.texts.iter_mut().chain(&mut list.titles) {
        let y = run.pos.y + run.size / 2.0;
        // The last box drawn under the text's middle; the window behind is dark.
        let under = list
            .quads
            .iter()
            .rev()
            .find(|q| {
                let r = q.rect;
                run.pos.x >= r.x && run.pos.x <= r.x + r.w && y >= r.y && y <= r.y + r.h
            })
            .map_or([0.0; 3], |q| rgb(q.color));
        let on = |c: Color| {
            let [r, g, b] = ensure_contrast(rgb(c), under, contrast());
            Color([r, g, b, c.0[3]])
        };
        run.color = on(run.color);
        for span in &mut run.spans {
            span.color = on(span.color);
        }
    }
}

#[cfg(test)]
#[path = "high_contrast_tests.rs"]
mod tests;
