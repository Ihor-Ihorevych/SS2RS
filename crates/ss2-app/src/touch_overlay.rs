//! The touch controls on the screen (T03-009): the shapes of [`ss2_platform::touch_controls::TouchControls::overlay`] as a
//! [`HudFrame`] in window pixels, which the HUD turns into canvas units with the rest of its commands.
//!
//! Every control is its own picture ([`crate::touch_art`]). One whose picture could not be made is drawn plainly: a button is a
//! dark translucent disc with a light rim and its word, the stick a larger disc with a light thumb in it. A disc is a stack of horizontal strips (the renderer draws rectangles and text, no circles): about one strip every
//! two and a half pixels of radius, which is smooth enough for a thumb-sized control.
//!
//! The settings file `touch.toml` and the environment ([`TouchPrefs`]) say whether the controls are on at all, and how big,
//! how opaque and which hand.

use ss2_platform::touch::Point;
use ss2_platform::touch_controls::{Shape, ShapeKind, TouchLayout, TouchSettings};
use ss2_platform::touch_edit::PanelButton;
use ss2_render::ImageHandle;
use ss2_ui::hud::{HAlign, HudCmd, HudFrame, HudImage};
use ss2_ui::{Color, Rect, Vec2};

/// What to do on the screen on which the controls are arranged, in English (`ss2_ui::own_text::say` puts it into the language in force).
pub(crate) const EDIT_HINT: &str = "Drag to move. Tap one, then - or + to resize.";

/// The fewest and most strips of a disc.
const STRIPS: (usize, usize) = (8, 64);

/// A filled disc as strips.
fn disc(out: &mut HudFrame, center: Point, radius: f32, color: Color) {
    if radius.is_nan() || radius <= 0.5 || color.0[3] <= 0.0 {
        return;
    }
    let count = ((radius / 2.5).ceil() as usize).clamp(STRIPS.0, STRIPS.1);
    let step = 2.0 * radius / count as f32;
    for i in 0..count {
        // The strip's middle, measured from the centre.
        let y = -radius + (i as f32 + 0.5) * step;
        let half = (radius * radius - y * y).max(0.0).sqrt();
        out.cmds.push(HudCmd::Quad {
            rect: Rect {
                x: center.x - half,
                y: center.y + y - step / 2.0,
                w: 2.0 * half,
                h: step,
            },
            color,
        });
    }
}

fn white(alpha: f32) -> Color {
    Color([1.0, 1.0, 1.0, alpha.clamp(0.0, 1.0)])
}

fn dark(alpha: f32) -> Color {
    Color([0.0, 0.0, 0.0, alpha.clamp(0.0, 1.0)])
}

/// The picture of `shape`, laid on whole pixels so that each of its texels is one of the screen's.
fn picture(shape: &Shape) -> HudCmd {
    let size = crate::touch_art::pixels(shape.radius) as f32;
    HudCmd::Image {
        image: crate::touch_art::image_of(shape.kind),
        rect: Rect {
            x: (shape.center.x - size / 2.0).round(),
            y: (shape.center.y - size / 2.0).round(),
            w: size,
            h: size,
        },
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: white(shape.alpha),
    }
}

/// Put `shapes` into `out` (which is cleared first), back to front: the pictures `image_of` has, plain discs for the rest.
pub(crate) fn fill(
    shapes: &[Shape],
    image_of: &dyn Fn(HudImage) -> Option<ImageHandle>,
    out: &mut HudFrame,
) {
    out.clear();
    for shape in shapes {
        if image_of(crate::touch_art::image_of(shape.kind)).is_some() {
            out.cmds.push(picture(shape));
            continue;
        }
        let (center, radius, a) = (shape.center, shape.radius, shape.alpha);
        let label = match shape.kind {
            ShapeKind::Button { button, .. } => button.label(),
            _ => "ZOOM",
        };
        match shape.kind {
            ShapeKind::StickBase { .. } => {
                disc(out, center, radius, white(a * 0.55));
                disc(out, center, radius * 0.94, dark(a * 0.75));
            }
            ShapeKind::StickThumb { .. } => disc(out, center, radius, white(a * 0.8)),
            ShapeKind::Button { held, .. } | ShapeKind::Scope { held } => {
                disc(out, center, radius, white(a * 0.8));
                if held {
                    disc(out, center, radius * 0.9, white(a * 0.55));
                } else {
                    disc(out, center, radius * 0.9, dark(a * 0.8));
                }
                out.cmds.push(HudCmd::Text {
                    pos: Vec2 {
                        x: center.x,
                        y: center.y - radius * 0.28,
                    },
                    text: label.into(),
                    px: (radius * 0.56).max(10.0),
                    color: white((a * 1.4).min(1.0)),
                    align: HAlign::Center,
                });
            }
        }
    }
}

/// Put the buttons of the screen on which the controls are arranged (T03-105) over what is in `out`, and `hint` (what to do there) above
/// them: on one line that is made smaller where it would be wider than the band it is on.
pub(crate) fn edit_panel(panel: &[PanelButton], hint: &str, out: &mut HudFrame) {
    let Some(first) = panel.first() else {
        return;
    };
    let middle = |out: &mut HudFrame, text: &str, x: f32, y: f32, px: f32, alpha: f32| {
        out.cmds.push(HudCmd::Text {
            pos: Vec2 { x, y },
            text: text.to_owned().into(),
            px,
            color: white(alpha),
            align: HAlign::Center,
        });
    };
    let row = panel.iter().map(|b| b.at.x + b.size.0 / 2.0).sum::<f32>() / panel.len() as f32;
    let height = first.size.1;
    // On a band of its own: the scene behind may be a bright sky.
    let left = panel.iter().map(|b| b.at.x).fold(f32::MAX, f32::min);
    let band = (row - left) * 2.0;
    // A letter is about 0.56 of its size wide.
    let size = (height * 0.42)
        .min(band / (hint.chars().count().max(1) as f32 * 0.56))
        .max(10.0);
    out.cmds.push(HudCmd::Quad {
        rect: Rect {
            x: left,
            y: first.at.y - size * 2.2,
            w: band,
            h: size * 1.7,
        },
        color: dark(0.75),
    });
    middle(out, hint, row, first.at.y - size * 1.9, size, 1.0);
    for button in panel {
        let (w, h) = button.size;
        let rim = (h * 0.05).max(1.0);
        // The size buttons are faint while they do nothing.
        let faint = if button.enabled { 1.0 } else { 0.35 };
        let face = Rect {
            x: button.at.x,
            y: button.at.y,
            w,
            h,
        };
        out.cmds.push(HudCmd::Quad {
            rect: face,
            color: white(if button.held { 1.0 } else { 0.7 } * faint),
        });
        out.cmds.push(HudCmd::Quad {
            rect: Rect {
                x: face.x + rim,
                y: face.y + rim,
                w: w - 2.0 * rim,
                h: h - 2.0 * rim,
            },
            color: if button.held && button.enabled {
                Color([0.85, 0.45, 0.1, 1.0])
            } else {
                Color([0.12, 0.08, 0.16, faint.max(0.6)])
            },
        });
        let px = (h * 0.5).max(10.0);
        middle(
            out,
            button.button.label(),
            face.x + w / 2.0,
            face.y + (h - px) / 2.0,
            px,
            faint,
        );
    }
}

/// What the player (or a developer) asked of the touch controls.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TouchPrefs {
    /// The controls are on: always on Android, elsewhere only when asked for (`SS2_TOUCH=1` or `touch.toml`'s `enabled`).
    pub(crate) enabled: bool,
    /// Size, opacity, hand and look speed.
    pub(crate) settings: TouchSettings,
    /// Where the player has put the controls (T03-105).
    pub(crate) layout: TouchLayout,
}

impl TouchPrefs {
    /// The preferences from the text of `touch.toml` (`None`: no file) and an environment lookup (`SS2_TOUCH`,
    /// `SS2_TOUCH_SCALE`, `SS2_TOUCH_OPACITY`, `SS2_TOUCH_LEFT`, `SS2_TOUCH_LOOK`), the environment over the file. A key that is
    /// missing or of the wrong kind keeps its default; the values are clamped to their ranges.
    pub(crate) fn from(
        file: Option<&str>,
        env: &dyn Fn(&str) -> Option<String>,
        phone: bool,
    ) -> Self {
        let table = file
            .and_then(|text| text.parse::<toml::Table>().ok())
            .unwrap_or_default();
        let number = |key: &str, var: &str| -> Option<f32> {
            env(var)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .or_else(|| {
                    table.get(key).and_then(|v| {
                        v.as_float()
                            .map(|f| f as f32)
                            .or_else(|| v.as_integer().map(|i| i as f32))
                    })
                })
        };
        let flag = |key: &str, var: &str| -> Option<bool> {
            env(var)
                .map(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
                .or_else(|| table.get(key).and_then(toml::Value::as_bool))
        };
        let defaults = TouchSettings::default();
        let settings = TouchSettings {
            scale: number("scale", "SS2_TOUCH_SCALE").unwrap_or(defaults.scale),
            opacity: number("opacity", "SS2_TOUCH_OPACITY").unwrap_or(defaults.opacity),
            left_handed: flag("left_handed", "SS2_TOUCH_LEFT").unwrap_or(defaults.left_handed),
            look_gain: number("look_gain", "SS2_TOUCH_LOOK").unwrap_or(defaults.look_gain),
        }
        .sanitized();
        Self {
            enabled: flag("enabled", "SS2_TOUCH").unwrap_or(phone),
            settings,
            layout: crate::touch_options::layout_in(&table),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_platform::touch_controls::{TouchButton, TouchControls};

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn a_phone_has_touch_controls_and_a_pc_only_when_asked() {
        assert!(TouchPrefs::from(None, &no_env, true).enabled);
        assert!(!TouchPrefs::from(None, &no_env, false).enabled);
        let on = |name: &str| (name == "SS2_TOUCH").then(|| "1".to_owned());
        assert!(TouchPrefs::from(None, &on, false).enabled);
        let off = |name: &str| (name == "SS2_TOUCH").then(|| "0".to_owned());
        assert!(
            !TouchPrefs::from(None, &off, true).enabled,
            "a phone can turn them off"
        );
        assert!(TouchPrefs::from(Some("enabled = true"), &no_env, false).enabled);
    }

    #[test]
    fn the_file_sets_the_look_of_the_controls_and_the_environment_wins_over_it() {
        let file = "scale = 1.2\nopacity = 0.8\nleft_handed = true\nlook_gain = 2\n";
        let p = TouchPrefs::from(Some(file), &no_env, true);
        assert_eq!(p.settings.scale, 1.2);
        assert_eq!(p.settings.opacity, 0.8);
        assert!(p.settings.left_handed);
        assert_eq!(p.settings.look_gain, 2.0, "an integer is a number too");
        let env = |name: &str| (name == "SS2_TOUCH_SCALE").then(|| "0.8".to_owned());
        assert_eq!(TouchPrefs::from(Some(file), &env, true).settings.scale, 0.8);
    }

    #[test]
    fn a_broken_file_or_a_wild_value_changes_nothing_that_matters() {
        let defaults = TouchSettings::default();
        let p = TouchPrefs::from(Some("this is [not toml"), &no_env, true);
        assert_eq!(p.settings, defaults);
        let wild = TouchPrefs::from(Some("scale = 99.0\nopacity = \"high\""), &no_env, true);
        assert_eq!(wild.settings.scale, ss2_platform::touch_controls::MAX_SCALE);
        assert_eq!(wild.settings.opacity, defaults.opacity);
    }

    #[test]
    fn without_pictures_the_overlay_is_discs_inside_the_window_with_a_word_on_every_button() {
        let controls = TouchControls::new(TouchSettings::default(), 2400, 1080);
        let mut frame = HudFrame::default();
        fill(&controls.overlay(), &|_| None, &mut frame);
        let words: Vec<_> = frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Text { text, .. } => Some(text.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(words.len(), 11, "{words:?}");
        for word in ["FIRE", "JUMP", "II", "NET"] {
            assert!(words.iter().any(|w| w == word), "{word}");
        }
        for cmd in &frame.cmds {
            if let HudCmd::Quad { rect, .. } = cmd {
                assert!(
                    rect.x >= -0.5
                        && rect.y >= -0.5
                        && rect.x + rect.w <= 2400.5
                        && rect.y + rect.h <= 1080.5,
                    "{rect:?}"
                );
            }
        }
    }

    #[test]
    fn a_picture_lies_on_whole_pixels_around_its_control_with_its_opacity() {
        let shape = Shape {
            kind: ShapeKind::Button {
                button: TouchButton::Fire,
                held: false,
            },
            center: Point::new(200.4, 100.7),
            radius: 60.2,
            alpha: 0.75,
        };
        let HudCmd::Image { rect, tint, .. } = picture(&shape) else {
            panic!("a picture");
        };
        assert_eq!((rect.w, rect.h), (161.0, 161.0));
        assert_eq!((rect.x.fract(), rect.y.fract()), (0.0, 0.0));
        assert!((rect.x + rect.w / 2.0 - shape.center.x).abs() <= 0.5);
        assert!((rect.y + rect.h / 2.0 - shape.center.y).abs() <= 0.5);
        assert_eq!(tint, white(0.75));
    }

    #[test]
    fn a_disc_is_round() {
        let mut frame = HudFrame::default();
        disc(&mut frame, Point::new(100.0, 100.0), 40.0, white(1.0));
        let widths: Vec<f32> = frame
            .cmds
            .iter()
            .map(|c| match c {
                HudCmd::Quad { rect, .. } => rect.w,
                _ => 0.0,
            })
            .collect();
        let widest = widths.iter().copied().fold(0.0, f32::max);
        assert!(widest <= 80.0 && widest > 75.0, "{widest}");
        assert!(
            widths[0] < 40.0 && widths[widths.len() - 1] < 40.0,
            "narrow at the top and bottom"
        );
        // Nothing for a radius that is nothing or a colour that cannot be seen.
        let mut none = HudFrame::default();
        disc(&mut none, Point::new(0.0, 0.0), 0.0, white(1.0));
        disc(&mut none, Point::new(0.0, 0.0), 10.0, white(0.0));
        assert!(none.cmds.is_empty());
    }
}
