//! The ready-made layouts of the touch controls against the HUD (T03-073): no button of a preset may lie over the health, the armour,
//! the ammunition or the crosshair, on a phone, a small screen and a 4:3 tablet, with the insets the system gives.
//!
//! The HUD is drawn as the game draws it (`Hud::draw_in` with the metrics of the window less the insets) with a full state, and the
//! rectangles it covers are what the buttons must stay off. Its pictures and fonts are made up, of the proportions the original's have
//! (a 256 texel icon, digits about 130 texels high at the 0.2 the numbers are drawn with).

use ss2_platform::touch::Point;
use ss2_platform::touch_controls::{ShapeKind, TouchControls, TouchSettings};
use ss2_platform::touch_preset::{TouchPreset, hud_zones};
use ss2_ui::Rect;
use ss2_ui::hud::{
    AmmoIcon, AmmoShown, BitmapFont, GlyphRect, Hud, HudCmd, HudFrame, HudImage, HudMetrics,
    HudResources, HudState, Insets,
};

type Insets4 = (f32, f32, f32, f32);

/// The screens: a phone with a notch and a gesture bar, the brief's three, and a phone as the emulator has it.
const SCREENS: [(u32, u32, Insets4); 5] = [
    (2400, 1080, (0.0, 0.0, 0.0, 0.0)),
    (2400, 1080, (120.0, 0.0, 60.0, 40.0)),
    (1280, 720, (0.0, 0.0, 0.0, 0.0)),
    (2048, 1536, (0.0, 0.0, 0.0, 0.0)),
    (1920, 1080, (0.0, 0.0, 0.0, 0.0)),
];

/// A font of digits as tall as the original's: 90 by 130 texels, a pen move of 100.
fn digits() -> BitmapFont {
    let mut glyphs = vec![GlyphRect {
        x: 0,
        y: 0,
        w: 1,
        h: 1,
        x_offset: 0,
        advance: 100,
    }];
    let mut table = vec![0u32; 128];
    for code in 32..127u32 {
        glyphs.push(GlyphRect {
            x: (code % 16) * 16,
            y: (code / 16) * 16,
            w: if code == 32 { 0 } else { 90 },
            h: 130,
            x_offset: 0,
            advance: 100,
        });
        table[code as usize] = glyphs.len() as u32 - 1;
    }
    BitmapFont::new(HudImage::NumberFont, (2048, 2048), glyphs, table, 130).expect("a font")
}

fn size_of(image: HudImage) -> Option<(u32, u32)> {
    Some(match image {
        HudImage::Health | HudImage::Armor | HudImage::Lives | HudImage::Ammo(_) => (256, 256),
        HudImage::Crosshair(_) => (128, 128),
        _ => (8, 32),
    })
}

/// What the HUD covers with the health, the armour, the ammunition and the crosshair, on a window with these insets.
fn hud_rects(width: u32, height: u32, (l, t, r, b): Insets4) -> Vec<Rect> {
    let m = HudMetrics::with_insets(
        width,
        height,
        Insets {
            left: l,
            top: t,
            right: r,
            bottom: b,
        },
    )
    .expect("a window");
    let state = HudState {
        health: 100.0,
        armor: 100.0,
        ammo: Some(AmmoShown {
            icon: AmmoIcon::Rockets,
            count: Some(120),
        }),
        crosshair: Some(ss2_ui::hud::CrosshairShown {
            index: 0,
            size: ss2_ui::hud::DEFAULT_CROSSHAIR_SIZE,
            color: ss2_ui::Color([1.0; 4]),
        }),
        ..HudState::default()
    };
    let font = digits();
    let res = HudResources {
        numbers: Some(&font),
        messages: Some(&font),
        image_size: &size_of,
    };
    let mut out = HudFrame::default();
    Hud::new().draw_in(&m, &state, &res, &mut out);
    out.cmds
        .iter()
        .filter_map(|cmd| match cmd {
            HudCmd::Image { rect, .. } | HudCmd::Quad { rect, .. } => Some(*rect),
            HudCmd::Text { pos, px, text, .. } => Some(Rect {
                x: pos.x,
                y: pos.y,
                w: px * 0.56 * text.chars().count() as f32,
                h: *px,
            }),
            _ => None,
        })
        .collect()
}

/// How far a circle is from a rectangle: 0 or less when they overlap.
fn gap(centre: Point, radius: f32, rect: &Rect) -> f32 {
    let near = Point::new(
        centre.x.clamp(rect.x, rect.x + rect.w),
        centre.y.clamp(rect.y, rect.y + rect.h),
    );
    centre.distance(near) - radius
}

fn controls(settings: TouchSettings, (w, h, insets): (u32, u32, Insets4)) -> TouchControls {
    let mut c = TouchControls::new(settings, w, h);
    c.set_screen(w, h, insets);
    // Every button there is: a co-op game with combo weapons and a second gun.
    c.set_team(true);
    c.set_scores(true);
    c.set_combo(Some(true));
    c
}

/// What the zones say the HUD covers (`ss2_platform::touch_preset::hud_zones`) holds all of what the HUD draws there: the day the HUD
/// moves its health, its ammunition or its crosshair, this fails and the zones are put right.
#[test]
fn the_zones_the_presets_keep_clear_hold_all_the_health_the_ammunition_and_the_crosshair_the_hud_draws()
 {
    for (w, h, insets) in SCREENS {
        let zones = hud_zones(w, h, insets);
        let inside = |rect: &Rect| {
            zones.iter().any(|z| {
                rect.x >= z.left - 0.5
                    && rect.y >= z.top - 0.5
                    && rect.x + rect.w <= z.right + 0.5
                    && rect.y + rect.h <= z.bottom + 0.5
            })
        };
        let rects = hud_rects(w, h, insets);
        assert!(rects.len() > 20, "the HUD was drawn: {}", rects.len());
        for rect in &rects {
            assert!(
                inside(rect),
                "{w}x{h} {insets:?}: {rect:?} is outside the zones {zones:?}"
            );
        }
    }
}

/// T03-073: no control of a ready-made layout lies over the health, the armour, the ammunition or the crosshair, with either hand, on the
/// brief's three screens, a phone with a notch and a bar, and 16:9; nor is one off the screen or on another.
#[test]
fn no_control_of_a_ready_made_layout_lies_over_the_health_the_ammunition_or_the_crosshair() {
    for left_handed in [false, true] {
        for (w, h, insets) in SCREENS {
            let rects = hud_rects(w, h, insets);
            for preset in TouchPreset::ALL {
                let settings = TouchSettings {
                    left_handed,
                    ..TouchSettings::default()
                };
                let mut c = controls(settings, (w, h, insets));
                let layout = c.preset_layout(preset);
                c.set_layout(&layout);
                let what = format!("{preset:?} {w}x{h} {insets:?} left-handed {left_handed}");
                let shapes = c.overlay();
                // All of them are there: 16 buttons, the stick's base and its thumb.
                assert_eq!(shapes.len(), 18, "{what}");
                let (left, top, right, bottom) =
                    (insets.0, insets.1, w as f32 - insets.2, h as f32 - insets.3);
                for (i, a) in shapes.iter().enumerate() {
                    let (at, r) = (a.center, a.radius);
                    assert!(
                        at.x - r >= left - 1.0
                            && at.x + r <= right + 1.0
                            && at.y - r >= top - 1.0
                            && at.y + r <= bottom + 1.0,
                        "{:?} is off the screen: {what}",
                        a.kind
                    );
                    for rect in &rects {
                        assert!(
                            gap(at, r, rect) > 0.0,
                            "{:?} is over the HUD {rect:?}: {what}",
                            a.kind
                        );
                    }
                    // The thumb lies in the stick's base on purpose.
                    for b in &shapes[i + 1..] {
                        let nested = matches!(
                            (a.kind, b.kind),
                            (ShapeKind::StickBase { .. }, ShapeKind::StickThumb { .. })
                        );
                        assert!(
                            nested || at.distance(b.center) >= r + b.radius,
                            "{:?} and {:?} overlap: {what}",
                            a.kind,
                            b.kind
                        );
                    }
                }
            }
        }
    }
}
