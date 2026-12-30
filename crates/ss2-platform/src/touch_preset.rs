//! Ready-made layouts of the touch controls (T03-073): a compact one for small hands and small phones, a large one for big hands
//! and tablets.
//!
//! A preset is no setting of its own. Choosing one only fills a [`TouchLayout`], the same places and sizes the player would have made by
//! dragging and pinching, so that every control can be moved or resized from there, `touch.toml` holds nothing new and an older game
//! reads the file as it reads any arranged layout. The usual layout is no preset: it is the empty [`TouchLayout`] (what RESET
//! puts back).
//!
//! Both are the usual layout grown or shrunk about the corners its controls are measured from, so that what did not overlap does not
//! overlap and what is next to a corner stays there. The layout is made for the screen it is chosen on (the controls' places are shares
//! of the safe rectangle, which this knows, and which an arranged layout keeps on any other screen). A preset is as large as the screen
//! lets it be: when the wanted size would put a control off the screen or over another, it is a step smaller, until it fits.
//! The left-handed setting mirrors it with the rest.
//!
//! **The HUD.** The HUD keeps its health and armour in the lower left corner, the ammunition in the lower right one and the crosshair in
//! the middle of the window, in the left-handed layout too. A preset lifts a control that would lie over one of them ([`hud_zones`]) until
//! it is clear of it. **Stand-in:** the zones are a wide guess at what `ss2_ui::hud` draws there at its full size and widest, kept in
//! step with it by a test in `ss2-app` that draws the HUD and asks that all of it lies in them.

use crate::touch::Point;
use crate::touch_controls::{
    MAX_PART_SIZE, MIN_PART_SIZE, TouchButton, TouchControls, TouchLayout, TouchPart, TouchSettings,
};

/// A ready-made layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPreset {
    /// Everything closer to its corner and a little smaller: for small hands and small phones.
    Compact,
    /// Everything farther from its corner and bigger: for big hands, big phones and tablets.
    Large,
}

impl TouchPreset {
    /// Every preset.
    pub const ALL: [TouchPreset; 2] = [TouchPreset::Compact, TouchPreset::Large];

    /// The size it asks for: the factor on the distance of every control from its corner and on its size.
    fn wanted(self) -> f32 {
        match self {
            TouchPreset::Compact => 0.85,
            TouchPreset::Large => 1.25,
        }
    }

    /// The factor it goes down to when the screen has no room for the wanted one (the usual layout fits, so for a large one
    /// that is the end).
    fn least(self) -> f32 {
        match self {
            TouchPreset::Compact => MIN_PART_SIZE,
            TouchPreset::Large => 1.0,
        }
    }
}

/// A rectangle of the window, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Right edge.
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
}

impl Zone {
    /// How far the circle at `centre` of `radius` is from the zone; below 0 when they overlap.
    pub fn gap(&self, centre: Point, radius: f32) -> f32 {
        let near = Point::new(
            centre.x.clamp(self.left, self.right),
            centre.y.clamp(self.top, self.bottom),
        );
        centre.distance(near) - radius
    }
}

/// The HUD canvas the original lays its elements out on (`ss2_ui::hud::HudMetrics`): 640 by 480 units, stretched over the safe
/// rectangle at most 21:9 wide and centred in it.
const HUD_CANVAS: (f32, f32) = (640.0, 480.0);
const HUD_MAX_ASPECT: f32 = 21.0 / 9.0;
/// Where the health and the armour (the lower left corner), and the ammunition (the lower right one) are, in canvas units: left, top, right,
/// bottom. A little more than they cover, for fonts of other sizes.
const HEALTH_ARMOUR: (f32, f32, f32, f32) = (0.0, 392.0, 160.0, 484.0);
const AMMUNITION: (f32, f32, f32, f32) = (535.0, 418.0, 644.0, 484.0);
/// The crosshair's side as a share of the window's height (`ss2_ui::hud::DEFAULT_CROSSHAIR_SIZE` is 0.065), and what a bigger one
/// the player chose (up to 0.09) and the box round the picture add.
const CROSSHAIR_HALF: f32 = 0.0455;
/// How far a lifted control stays from a zone, in pixels.
const CLEARANCE: f32 = 4.0;

/// What the HUD covers that a touch control must stay off, for a window of `width` by `height` pixels and what the system covers of it
/// (left, top, right, bottom): the health and armour, the ammunition and the crosshair.
pub fn hud_zones(width: u32, height: u32, insets: (f32, f32, f32, f32)) -> Vec<Zone> {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let (l, t, r, b) = (
        insets.0.max(0.0),
        insets.1.max(0.0),
        insets.2.max(0.0),
        insets.3.max(0.0),
    );
    let (mut left, mut top, mut right, mut bottom) = (l, t, w - r, h - b);
    if right - left < 1.0 || bottom - top < 1.0 {
        (left, top, right, bottom) = (0.0, 0.0, w, h);
    }
    let (safe_w, safe_h) = (right - left, bottom - top);
    let area_w = safe_w.min(safe_h * HUD_MAX_ASPECT);
    let area_x = left + (safe_w - area_w) / 2.0;
    let at = |(x0, y0, x1, y1): (f32, f32, f32, f32)| Zone {
        left: area_x + x0 / HUD_CANVAS.0 * area_w,
        top: top + y0 / HUD_CANVAS.1 * safe_h,
        right: area_x + x1 / HUD_CANVAS.0 * area_w,
        bottom: top + y1 / HUD_CANVAS.1 * safe_h,
    };
    let half = CROSSHAIR_HALF * h;
    vec![
        at(HEALTH_ARMOUR),
        at(AMMUNITION),
        Zone {
            left: w / 2.0 - half,
            top: h / 2.0 - half,
            right: w / 2.0 + half,
            bottom: h / 2.0 + half,
        },
    ]
}

/// How much smaller a preset gets, one try after the other, while it does not fit.
const TRY_STEP: f32 = 0.05;
/// Two places nearer than this, in shares of the screen, are the same one (`touch.toml` keeps ten-thousandths).
const SAME_PLACE: f32 = 0.0006;
/// A hair of room between two controls, in pixels, that rounding of the saved places cannot take away.
const AIR: f32 = 0.5;

impl TouchControls {
    /// The layout of `preset` for the window these controls have: every control (also those a game does not always show) given
    /// its place and size. The player's own layout and the controls' mode do not matter; the overall size and the hand do. On a
    /// screen where not even the least size fits (the biggest overall size on a small one), the usual layout is what comes.
    pub fn preset_layout(&self, preset: TouchPreset) -> TouchLayout {
        let mut factor = preset.wanted();
        loop {
            let layout = self.scaled_layout(factor);
            if self.fits(&layout) {
                return layout;
            }
            if factor <= preset.least() + 0.001 {
                return TouchLayout::default();
            }
            factor = (factor - TRY_STEP).max(preset.least());
        }
    }

    /// The player's layout after they changed the overall size or the hand to those of `settings` (T03-153). A ready-made layout is
    /// made for the size and the hand it was chosen with: kept as it is, its buttons would grow over one another, or lie over the
    /// HUD on the other side. So every control that still stands where a preset put it goes where that preset puts it now; what the
    /// player moved stays, and so does a size of their own. A layout that is no preset's stays as it is.
    pub fn layout_for(&self, settings: TouchSettings) -> TouchLayout {
        let settings = settings.sanitized();
        let (now, mine) = (self.settings(), self.layout());
        if (settings.scale, settings.left_handed) == (now.scale, now.left_handed) {
            return mine.clone();
        }
        let near = |a: f32, b: f32| (a - b).abs() <= SAME_PLACE;
        let stands = |made: &TouchLayout, part: TouchPart| matches!((mine.get(part), made.get(part)), (Some(a), Some(b)) if near(a.0, b.0) && near(a.1, b.1));
        let from = TouchPreset::ALL
            .map(|preset| {
                let made = self.preset_layout(preset);
                let count = TouchPart::all().filter(|p| stands(&made, *p)).count();
                (count, preset, made)
            })
            .into_iter()
            .max_by_key(|(count, ..)| *count);
        let Some((1.., preset, made)) = from else {
            return mine.clone();
        };
        let (window, insets) = self.screen();
        let mut after = TouchControls::new(settings, window.0 as u32, window.1 as u32);
        after.set_screen(window.0 as u32, window.1 as u32, insets);
        let anew = after.preset_layout(preset);
        let mut layout = TouchLayout::default();
        for part in TouchPart::all() {
            let follows = stands(&made, part);
            let place = if follows { &anew } else { mine };
            if let Some(at) = place.get(part) {
                layout.put(part, at);
            }
            let same_size = (mine.factor(part) - made.factor(part)).abs() < 0.005;
            let size = if follows && same_size { &anew } else { mine };
            layout.put_size(part, size.factor(part));
        }
        layout
    }

    /// The usual layout with every distance from the corner and every size `factor` times as big, and the controls that would lie over the
    /// HUD lifted clear of it: each corner's controls together by as much as the one that needs it most, so that what was apart stays so.
    fn scaled_layout(&self, factor: f32) -> TouchLayout {
        let factor = factor.clamp(MIN_PART_SIZE, MAX_PART_SIZE);
        let (left, top, right, bottom) = self.safe_edges();
        let (width, height) = ((right - left).max(1.0), (bottom - top).max(1.0));
        let (window, insets) = self.screen();
        let zones = hud_zones(window.0 as u32, window.1 as u32, insets);
        let left_handed = self.settings().left_handed;
        // Where each control goes, its radius, and the corner it is measured from.
        let placed: Vec<(TouchPart, Point, f32, Point)> = TouchPart::all()
            .map(|part| {
                let (centre, radius, corner) = self.usual_place(part);
                let at = Point::new(
                    corner.x + (centre.x - corner.x) * factor,
                    corner.y + (centre.y - corner.y) * factor,
                );
                (part, at, radius * factor, corner)
            })
            .collect();
        // How far up it must go to be clear of the HUD (the HUD is not mirrored with the layout: the control is looked for where it
        // will be); and, per corner, the most any of its controls must.
        let lift_of = |at: Point, radius: f32| {
            let seen = if left_handed {
                left + right - at.x
            } else {
                at.x
            };
            let mut lift = 0.0;
            while at.y - lift > top + radius
                && zones
                    .iter()
                    .any(|z| z.gap(Point::new(seen, at.y - lift), radius) < CLEARANCE)
            {
                lift += 2.0;
            }
            lift
        };
        let lifts: Vec<f32> = placed
            .iter()
            .map(|(_, at, radius, _)| lift_of(*at, *radius))
            .collect();
        let mut layout = TouchLayout::default();
        for (i, (part, at, _, corner)) in placed.iter().enumerate() {
            let lift = placed
                .iter()
                .zip(&lifts)
                .filter(|((_, _, _, other), _)| other == corner)
                .map(|(_, lift)| *lift)
                .fold(lifts[i], f32::max);
            let y = at.y - lift;
            let mut across = (at.x - left) / width;
            // The pair of arrows and the combo button along the top keep their sides in a left-handed layout until they are put
            // somewhere; put somewhere, they are mirrored with the rest. So these are stored the other way round there, and
            // stand where the usual layout has them.
            let top_middle = matches!(
                part,
                TouchPart::Button(
                    TouchButton::PreviousWeapon | TouchButton::NextWeapon | TouchButton::Combo
                )
            );
            if top_middle && left_handed {
                across = 1.0 - across;
            }
            layout.put(*part, (across, (y - top) / height));
            layout.put_size(*part, factor);
        }
        layout
    }

    /// Whether, with `layout`, every control is whole on the screen and none touches another (the stick at rest is one of them).
    fn fits(&self, layout: &TouchLayout) -> bool {
        let (window, insets) = self.screen();
        let mut sample = TouchControls::new(self.settings(), window.0 as u32, window.1 as u32);
        sample.set_screen(window.0 as u32, window.1 as u32, insets);
        sample.set_layout(layout);
        let (left, top, right, bottom) = sample.safe_edges();
        let places: Vec<_> = TouchPart::all()
            .filter_map(|part| sample.place_of(part))
            .collect();
        places.iter().enumerate().all(|(i, (centre, radius))| {
            let whole = centre.x - radius >= left - AIR
                && centre.x + radius <= right + AIR
                && centre.y - radius >= top - AIR
                && centre.y + radius <= bottom + AIR;
            whole
                && places[i + 1..]
                    .iter()
                    .all(|(other, size)| centre.distance(*other) >= radius + size + AIR)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::touch::Point;

    /// The screens of the brief: a phone, a small one, a tablet; and a phone with a notch.
    type Screen = (u32, u32, (f32, f32, f32, f32));
    const SCREENS: [Screen; 4] = [
        (2400, 1080, (0.0, 0.0, 0.0, 0.0)),
        (1280, 720, (0.0, 0.0, 0.0, 0.0)),
        (2048, 1536, (0.0, 0.0, 0.0, 0.0)),
        (2400, 1080, (120.0, 0.0, 60.0, 40.0)),
    ];

    fn controls(settings: TouchSettings, (w, h, insets): Screen) -> TouchControls {
        let mut c = TouchControls::new(settings, w, h);
        c.set_screen(w, h, insets);
        c
    }

    fn places(c: &TouchControls) -> Vec<(TouchPart, Point, f32)> {
        TouchPart::all()
            .map(|part| {
                let (at, radius) = c.place_of(part).unwrap();
                (part, at, radius)
            })
            .collect()
    }

    #[test]
    fn a_preset_puts_every_control_whole_on_the_screen_and_none_on_another() {
        for preset in TouchPreset::ALL {
            for left_handed in [false, true] {
                for scale in [0.6, 1.0, 1.4] {
                    for screen in SCREENS {
                        let settings = TouchSettings {
                            scale,
                            left_handed,
                            ..TouchSettings::default()
                        };
                        let mut c = controls(settings, screen);
                        // A screen the usual layout itself does not fit (the biggest size on a tablet puts the stick over a button)
                        // is not one a preset can mend; at the usual size every screen here fits.
                        if !c.fits(&TouchLayout::default()) {
                            assert!(scale > 1.0, "{screen:?} scale {scale}");
                            continue;
                        }
                        let layout = c.preset_layout(preset);
                        // At the usual size every one of these screens has room for the wanted layout: it is not the usual one that came.
                        if scale <= 1.0 {
                            assert!(!layout.is_empty(), "{preset:?} {screen:?} scale {scale}");
                        }
                        c.set_layout(&layout);
                        let (left, top, right, bottom) = c.safe_edges();
                        let all = places(&c);
                        let what =
                            format!("{preset:?} {screen:?} scale {scale} left {left_handed}");
                        for (i, (part, at, radius)) in all.iter().enumerate() {
                            assert!(
                                at.x - radius >= left - 1.0
                                    && at.x + radius <= right + 1.0
                                    && at.y - radius >= top - 1.0
                                    && at.y + radius <= bottom + 1.0,
                                "{part:?} is off the screen: {what}"
                            );
                            for (other, o_at, o_radius) in &all[i + 1..] {
                                assert!(
                                    at.distance(*o_at) >= radius + o_radius,
                                    "{part:?} and {other:?} overlap: {what}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_compact_layout_is_smaller_and_nearer_the_corners_and_a_large_one_bigger_and_farther() {
        let c = controls(TouchSettings::default(), SCREENS[0]);
        let usual = places(&c);
        let compact = {
            let mut c = controls(TouchSettings::default(), SCREENS[0]);
            c.set_layout(&c.preset_layout(TouchPreset::Compact));
            places(&c)
        };
        let large = {
            let mut c = controls(TouchSettings::default(), SCREENS[0]);
            c.set_layout(&c.preset_layout(TouchPreset::Large));
            places(&c)
        };
        let fire = |all: &[(TouchPart, Point, f32)]| {
            *all.iter()
                .find(|p| p.0 == TouchPart::Button(TouchButton::Fire))
                .unwrap()
        };
        // Nearer the right edge, as far as the thumb's corner goes (a control may be lifted clear of the HUD, so the height says nothing).
        let from_edge = |all: &[(TouchPart, Point, f32)]| 2400.0 - fire(all).1.x;
        assert!(fire(&compact).2 < fire(&usual).2 && fire(&usual).2 < fire(&large).2);
        assert!(from_edge(&compact) < from_edge(&usual) && from_edge(&usual) < from_edge(&large));
        // Every control is bigger in the large one, smaller in the compact one.
        for ((_, _, small), ((_, _, normal), (_, _, big))) in
            compact.iter().zip(usual.iter().zip(large.iter()))
        {
            assert!(small < normal && normal < big);
        }
    }

    #[test]
    fn a_preset_is_a_plain_layout_that_the_file_and_older_games_know() {
        let c = controls(TouchSettings::default(), SCREENS[0]);
        for preset in TouchPreset::ALL {
            let layout = c.preset_layout(preset);
            // Every control has a place and a size, nothing else is kept; both are inside what a file may hold.
            assert_eq!(layout.iter().count(), TouchPart::all().count());
            assert_eq!(layout.sizes().count(), TouchPart::all().count());
            for (_, (x, y)) in layout.iter() {
                assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
            }
            for (_, size) in layout.sizes() {
                assert!((MIN_PART_SIZE..=MAX_PART_SIZE).contains(&size));
            }
        }
    }

    #[test]
    fn the_arrows_and_the_combo_button_keep_their_sides_in_a_left_handed_layout() {
        let right = controls(TouchSettings::default(), SCREENS[0]);
        let left = controls(
            TouchSettings {
                left_handed: true,
                ..TouchSettings::default()
            },
            SCREENS[0],
        );
        for preset in TouchPreset::ALL {
            let (mut a, mut b) = (right.preset_layout(preset), left.preset_layout(preset));
            let (mut r, mut l) = (
                controls(TouchSettings::default(), SCREENS[0]),
                controls(
                    TouchSettings {
                        left_handed: true,
                        ..TouchSettings::default()
                    },
                    SCREENS[0],
                ),
            );
            r.set_layout(&std::mem::take(&mut a));
            l.set_layout(&std::mem::take(&mut b));
            let at = |c: &TouchControls, button| c.place_of(TouchPart::Button(button)).unwrap().0;
            for button in [TouchButton::PreviousWeapon, TouchButton::NextWeapon] {
                assert!(
                    (at(&r, button).x - at(&l, button).x).abs() < 1.0,
                    "{button:?}"
                );
            }
            // The rest is the mirror image.
            let fire = (at(&r, TouchButton::Fire).x, at(&l, TouchButton::Fire).x);
            assert!((fire.0 + fire.1 - 2400.0).abs() < 1.0);
        }
    }

    fn with(scale: f32, left_handed: bool) -> TouchSettings {
        TouchSettings {
            scale,
            left_handed,
            ..TouchSettings::default()
        }
    }

    /// T03-153: the places of a ready-made layout were kept when the player then changed the overall size or the hand, and the buttons
    /// grew over one another or lay over the health.
    #[test]
    fn a_ready_made_layout_is_made_anew_for_another_size_or_hand() {
        for preset in TouchPreset::ALL {
            for screen in SCREENS {
                for (scale, left_handed) in [(1.4, false), (0.6, false), (1.0, true), (1.2, true)] {
                    let mut c = controls(with(1.0, false), screen);
                    c.set_layout(&c.preset_layout(preset));
                    let layout = c.layout_for(with(scale, left_handed));
                    let wanted = controls(with(scale, left_handed), screen).preset_layout(preset);
                    let what = format!("{preset:?} {screen:?} {scale} left {left_handed}");
                    assert_eq!(layout, wanted, "{what}");
                }
            }
        }
    }

    /// What the player moved or sized by hand stays as they made it, also when it was read back from the file, which rounds.
    #[test]
    fn what_the_player_put_somewhere_by_hand_stays_there_at_another_size() {
        let mut c = controls(with(1.0, false), SCREENS[0]);
        let fire = TouchPart::Button(TouchButton::Fire);
        let jump = TouchPart::Button(TouchButton::Jump);
        let mut mine = TouchLayout::default();
        let made = c.preset_layout(TouchPreset::Large);
        for (part, (x, y)) in made.iter() {
            mine.put(
                part,
                (
                    (x * 10_000.0).round() / 10_000.0,
                    (y * 10_000.0).round() / 10_000.0,
                ),
            );
            mine.put_size(part, made.factor(part));
        }
        mine.put(fire, (0.6, 0.5));
        mine.put_size(jump, 0.7);
        c.set_layout(&mine);
        let new = c.layout_for(with(0.8, false));
        let wanted = controls(with(0.8, false), SCREENS[0]).preset_layout(TouchPreset::Large);
        assert_eq!(new.get(fire), Some((0.6, 0.5)));
        assert_eq!(new.get(jump), wanted.get(jump));
        assert_eq!(new.size_of(jump), Some(0.7));
        assert_eq!(new.get(TouchPart::Stick), wanted.get(TouchPart::Stick));

        // An arrangement that is all their own, and the usual one, are left alone.
        let mut own = TouchLayout::default();
        own.put(fire, (0.6, 0.5));
        for layout in [own, TouchLayout::default()] {
            c.set_layout(&layout);
            assert_eq!(c.layout_for(with(1.4, true)), layout);
        }
    }

    #[test]
    fn a_preset_the_screen_has_no_room_for_gets_smaller_until_it_fits() {
        // The window is so small that the large layout does not fit: it falls back toward the usual one, which does.
        let c = controls(
            TouchSettings {
                scale: 1.4,
                ..TouchSettings::default()
            },
            (1600, 1200, (0.0, 0.0, 0.0, 0.0)),
        );
        let layout = c.preset_layout(TouchPreset::Large);
        let biggest = layout.sizes().map(|(_, size)| size).fold(0.0_f32, f32::max);
        assert!(biggest < 1.25, "it was not made smaller: {biggest}");
        assert!(biggest >= 1.0 || layout.sizes().count() == 0);
    }
}
