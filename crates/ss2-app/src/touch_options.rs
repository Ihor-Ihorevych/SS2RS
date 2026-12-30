//! The touch controls' rows on the options screen (T03-052): size, opacity, hand, look speed and the tick under a pressed button
//! (T03-073), on the Controls tab, only while the touch controls are on (a phone, or `SS2_TOUCH=1`).
//!
//! The values are not part of `settings.toml` or `options.toml`: they live in `touch.toml` beside the settings file
//! ([`crate::touch_overlay::TouchPrefs`]), as before, and these rows are a way to edit that file. The screen is built with the rows
//! ([`rows`], then [`load`] the values in force); when the player changes one, [`settings_over`] reads the screen back and
//! [`file_text`] gives the new file. A value the environment gave (`SS2_TOUCH_SCALE` and the others) wins at the next start, as it
//! always did.

use ss2_platform::touch_controls::{
    MAX_SCALE, MIN_OPACITY, MIN_SCALE, TouchControls, TouchLayout, TouchPart, TouchSettings,
};
use ss2_ui::settings_model::{RowKind, RowSpec, SettingsScreen, ValueFormat};

/// What the player arranged and what the size and hand rows made of it (T03-153). A ready-made layout is made anew for another size or
/// hand ([`TouchControls::layout_for`]), always from the layout the player arranged and never from one that was made of it: a slider that
/// passes a size with no room for the ready-made layout, and comes back, ends with what was there before.
#[derive(Clone, Debug, Default)]
pub(crate) struct Arranged {
    /// The settings and the layout the player arranged with them, and the one that was made of it last.
    of: Option<(TouchSettings, TouchLayout, TouchLayout)>,
}

impl Arranged {
    /// The layout for `new`, where `layout` is the one in force with the settings `old`, on a window of `size` with `insets`.
    pub(crate) fn follow(
        &mut self,
        old: TouchSettings,
        new: TouchSettings,
        layout: &TouchLayout,
        size: (u32, u32),
        insets: (f32, f32, f32, f32),
    ) -> TouchLayout {
        let (settings, arranged) = match self.of.take() {
            Some((settings, arranged, made)) if made == *layout => (settings, arranged),
            _ => (old, layout.clone()),
        };
        let mut controls = TouchControls::new(settings, size.0, size.1);
        controls.set_screen(size.0, size.1, insets);
        controls.set_layout(&arranged);
        let made = controls.layout_for(new);
        self.of = Some((settings, arranged, made.clone()));
        made
    }
}

/// The rows' names (also the keys the screen is read back by); none is one of the settings screen's own.
const SCALE: &str = "touch_scale";
/// The first of them, by which the page they are on is known.
pub(crate) const FIRST_ROW: &str = SCALE;
/// The button of that page that opens the screen on which the controls are dragged about (T03-105).
pub(crate) const ARRANGE: &str = "MOVE AND RESIZE BUTTONS";
/// The table of the file that says where the player has put the controls: `fire = [0.9, 0.7]`, the centre in shares of the width and
/// the height of the screen's usable part.
const LAYOUT: &str = "layout";
/// The table that says how big the player has made each control (T03-151): `fire = 1.3`, a factor on top of `scale`. A file without it
/// (and an older game reading one with it, which looks at the keys it knows) has every control of the usual size.
const SIZES: &str = "sizes";
const OPACITY: &str = "touch_opacity";
const LEFT_HANDED: &str = "touch_left_handed";
const LOOK: &str = "touch_look_speed";
const HAPTICS: &str = "touch_haptics";

/// The range of the look speed row (the file may hold up to what [`TouchSettings::sanitized`] allows; the row stops short of it).
const LOOK_RANGE: (f32, f32) = (0.1, 2.0);

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The rows, at the default values.
pub(crate) fn rows() -> Vec<RowSpec> {
    let d = TouchSettings::default();
    vec![
        RowSpec::new(
            SCALE,
            "Touch controls size",
            RowKind::Range {
                min: MIN_SCALE,
                max: MAX_SCALE,
                step: 0.1,
            },
            &d.scale.to_string(),
        )
        .format(ValueFormat::Percent),
        RowSpec::new(
            OPACITY,
            "Touch controls opacity",
            RowKind::Range {
                min: MIN_OPACITY,
                max: 1.0,
                step: 0.05,
            },
            &d.opacity.to_string(),
        )
        .format(ValueFormat::Percent),
        RowSpec::new(
            LEFT_HANDED,
            "Left-handed layout",
            RowKind::Toggle,
            on_off(d.left_handed),
        ),
        RowSpec::new(
            LOOK,
            "Touch look speed",
            RowKind::Range {
                min: LOOK_RANGE.0,
                max: LOOK_RANGE.1,
                step: 0.1,
            },
            &d.look_gain.to_string(),
        )
        .format(ValueFormat::Percent),
        // Last, so that the rows before it keep their places.
        RowSpec::new(
            HAPTICS,
            "Touch button vibration",
            RowKind::Toggle,
            on_off(d.haptics),
        )
        .hint("A short tick when you press a button. Off if your phone's touch vibration is off."),
    ]
}

/// `value` as a row takes it: inside the row's range (the file may hold more).
fn in_row(value: f32, lo: f32, hi: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        lo
    }
}

/// Put the values in force into the rows of `screen` (a screen built with [`rows`]; one without them is left alone).
pub(crate) fn load(screen: &mut SettingsScreen, now: TouchSettings) {
    let values = [
        (SCALE, in_row(now.scale, MIN_SCALE, MAX_SCALE).to_string()),
        (OPACITY, in_row(now.opacity, MIN_OPACITY, 1.0).to_string()),
        (LEFT_HANDED, on_off(now.left_handed).to_owned()),
        (
            LOOK,
            in_row(now.look_gain, LOOK_RANGE.0, LOOK_RANGE.1).to_string(),
        ),
        (HAPTICS, on_off(now.haptics).to_owned()),
    ];
    for (id, text) in values {
        if screen.row(id).is_some()
            && let Err(e) = screen.load(id, &text)
        {
            tracing::warn!("touch row {id}: {e}");
        }
    }
}

/// `base` with what the applied rows of `screen` say. A value the row cannot show (the file held a look speed past the row's end) stays
/// as it is until the player moves that row; a screen without the rows gives `base` back.
pub(crate) fn settings_over(screen: &SettingsScreen, base: TouchSettings) -> TouchSettings {
    let number = |id: &str, shown: f32, keep: f32| -> f32 {
        let Some(text) = screen.applied(id) else {
            return keep;
        };
        match text.trim().parse::<f32>() {
            // The row still shows what it was loaded with: nothing was chosen, keep the exact value.
            Ok(v) if (v - shown).abs() < 1e-4 => keep,
            Ok(v) => v,
            Err(_) => keep,
        }
    };
    TouchSettings {
        scale: number(SCALE, in_row(base.scale, MIN_SCALE, MAX_SCALE), base.scale),
        opacity: number(
            OPACITY,
            in_row(base.opacity, MIN_OPACITY, 1.0),
            base.opacity,
        ),
        left_handed: screen
            .applied(LEFT_HANDED)
            .map_or(base.left_handed, |t| t.trim() == "on"),
        look_gain: number(
            LOOK,
            in_row(base.look_gain, LOOK_RANGE.0, LOOK_RANGE.1),
            base.look_gain,
        ),
        haptics: screen
            .applied(HAPTICS)
            .map_or(base.haptics, |t| t.trim() == "on"),
    }
    .sanitized()
}

/// A number of a file, whether it was written as a float or as an integer.
fn number_of(v: &toml::Value) -> Option<f32> {
    v.as_float()
        .or_else(|| v.as_integer().map(|i| i as f64))
        .map(|v| v as f32)
}

/// Where the controls are, and how big, by the tables of `touch.toml` (`table`: the whole file); a name nobody has, a place that is no
/// pair of numbers and a size that is no number are passed over, a size out of range is brought into it.
pub(crate) fn layout_in(table: &toml::Table) -> TouchLayout {
    let mut layout = TouchLayout::default();
    if let Some(places) = table.get(LAYOUT).and_then(toml::Value::as_table) {
        for part in TouchPart::all() {
            if let Some([x, y]) = places
                .get(part.name())
                .and_then(toml::Value::as_array)
                .map(Vec::as_slice)
                && let (Some(x), Some(y)) = (number_of(x), number_of(y))
            {
                layout.put(part, (x, y));
            }
        }
    }
    if let Some(sizes) = table.get(SIZES).and_then(toml::Value::as_table) {
        for part in TouchPart::all() {
            if let Some(size) = sizes.get(part.name()).and_then(number_of) {
                layout.put_size(part, size);
            }
        }
    }
    layout
}

/// The text of `touch.toml` after the player chose `settings` and put the controls where, and as big as, `layout` says: the values set in the file
/// as it was (`existing`, so that `enabled` and anything else in it stay), or in a new one.
pub(crate) fn file_text(
    existing: Option<&str>,
    settings: TouchSettings,
    layout: &TouchLayout,
) -> String {
    let mut table = existing
        .and_then(|text| text.parse::<toml::Table>().ok())
        .unwrap_or_default();
    // Rounded, so that the file reads `0.7` and not `0.69999999`.
    let tidy = |v: f32| (f64::from(v) * 1000.0).round() / 1000.0;
    table.insert("scale".into(), toml::Value::Float(tidy(settings.scale)));
    table.insert("opacity".into(), toml::Value::Float(tidy(settings.opacity)));
    table.insert(
        "left_handed".into(),
        toml::Value::Boolean(settings.left_handed),
    );
    table.insert(
        "look_gain".into(),
        toml::Value::Float(tidy(settings.look_gain)),
    );
    table.insert("haptics".into(), toml::Value::Boolean(settings.haptics));
    if layout.iter().next().is_none() {
        table.remove(LAYOUT);
    } else {
        // A ten-thousandth of the screen is less than a pixel.
        let share = |v: f32| toml::Value::Float((f64::from(v) * 10_000.0).round() / 10_000.0);
        let places = layout
            .iter()
            .map(|(part, (x, y))| {
                let at = toml::Value::Array(vec![share(x), share(y)]);
                (part.name().to_owned(), at)
            })
            .collect();
        table.insert(LAYOUT.into(), toml::Value::Table(places));
    }
    if layout.sizes().next().is_none() {
        table.remove(SIZES);
    } else {
        let sizes = layout
            .sizes()
            .map(|(part, size)| (part.name().to_owned(), toml::Value::Float(tidy(size))))
            .collect();
        table.insert(SIZES.into(), toml::Value::Table(sizes));
    }
    table.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_ui::settings_model::{Step, TabSpec};

    fn screen() -> SettingsScreen {
        SettingsScreen::new(vec![TabSpec::new("Controls", rows())], 15.0).unwrap()
    }

    /// T03-153: the size slider goes through a size at which the ready-made layout has no room, and back.
    #[test]
    fn a_ready_made_layout_follows_the_size_slider_there_and_back() {
        use ss2_platform::touch_preset::TouchPreset;
        let (size, insets) = ((1600, 1200), (0.0, 0.0, 0.0, 0.0));
        let at = |scale: f32| TouchSettings {
            scale,
            ..TouchSettings::default()
        };
        let made = |scale: f32| {
            TouchControls::new(at(scale), size.0, size.1).preset_layout(TouchPreset::Large)
        };
        let mut arranged = Arranged::default();
        let (mut now, mut layout) = (at(1.0), made(1.0));
        assert!(!layout.is_empty());
        for scale in [1.1, 1.4, 1.2, 0.7, 1.0] {
            layout = arranged.follow(now, at(scale), &layout, size, insets);
            now = at(scale);
            assert_eq!(layout, made(scale), "{scale}");
        }
        // Arranged by hand in between: from there on it is that one.
        layout.put(TouchPart::Stick, (0.3, 0.5));
        let moved = arranged.follow(now, at(1.1), &layout, size, insets);
        assert_eq!(moved.get(TouchPart::Stick), Some((0.3, 0.5)));
    }

    #[test]
    fn the_rows_start_at_the_default_look_and_read_back_as_it() {
        let mut s = screen();
        let d = TouchSettings::default();
        load(&mut s, d);
        assert_eq!(settings_over(&s, d), d);
        // The default of each row is the default of the setting (so "Defaults" on the screen does what it says).
        for row in rows() {
            assert!(s.default_of(&row.id).is_some());
        }
        assert_eq!(s.default_of(SCALE), Some("1"));
        assert_eq!(s.default_of(LEFT_HANDED), Some("off"));
    }

    #[test]
    fn a_stepped_row_comes_back_as_the_new_setting_and_the_rest_is_kept() {
        let mut s = screen();
        let now = TouchSettings {
            scale: 1.2,
            opacity: 0.5,
            left_handed: false,
            look_gain: 0.7,
            haptics: true,
        };
        load(&mut s, now);
        s.step(SCALE, Step::Increase).unwrap();
        s.step(LEFT_HANDED, Step::Increase).unwrap();
        s.apply(0.0).unwrap();
        let after = settings_over(&s, now);
        assert!((after.scale - 1.3).abs() < 1e-4, "{after:?}");
        assert!(after.left_handed);
        assert!(after.haptics, "untouched");
        assert_eq!(after.opacity, 0.5);
        assert_eq!(after.look_gain, 0.7);
    }

    #[test]
    fn a_value_past_the_row_is_kept_until_the_player_touches_it() {
        let mut s = screen();
        let now = TouchSettings {
            look_gain: 4.0,
            ..TouchSettings::default()
        };
        load(&mut s, now);
        s.apply(0.0).unwrap();
        assert_eq!(settings_over(&s, now).look_gain, 4.0);
        s.step(LOOK, Step::Decrease).unwrap();
        s.apply(0.0).unwrap();
        assert!((settings_over(&s, now).look_gain - 1.9).abs() < 1e-4);
    }

    #[test]
    fn a_screen_without_the_rows_changes_nothing() {
        let plain = SettingsScreen::new(
            vec![TabSpec::new(
                "Controls",
                vec![RowSpec::new("x", "X", RowKind::Toggle, "off")],
            )],
            15.0,
        )
        .unwrap();
        let now = TouchSettings {
            scale: 0.8,
            ..TouchSettings::default()
        };
        assert_eq!(settings_over(&plain, now), now);
    }

    #[test]
    fn the_file_keeps_what_was_in_it_and_reads_back_through_the_prefs() {
        let chosen = TouchSettings {
            scale: 0.7,
            opacity: 0.65,
            left_handed: true,
            look_gain: 1.3,
            haptics: false,
        };
        let usual = TouchLayout::default();
        let text = file_text(Some("enabled = true\nmystery = 3\n"), chosen, &usual);
        assert!(
            text.contains("enabled = true") && text.contains("mystery = 3"),
            "{text}"
        );
        assert!(text.contains("scale = 0.7\n"), "{text}");
        let prefs = crate::touch_overlay::TouchPrefs::from(Some(&text), &|_| None, false);
        assert!(prefs.enabled);
        assert!((prefs.settings.scale - 0.7).abs() < 1e-4);
        assert!(prefs.settings.left_handed);
        assert!((prefs.settings.look_gain - 1.3).abs() < 1e-4);
        assert!(!prefs.settings.haptics);
        // A new file, and a broken one, are written afresh.
        assert!(file_text(None, chosen, &usual).contains("left_handed = true"));
        assert!(file_text(Some("this is [not toml"), chosen, &usual).contains("scale"));
    }

    /// T03-151.
    #[test]
    fn the_sizes_of_the_controls_are_kept_in_the_file_and_what_is_wrong_in_it_is_passed_over() {
        use crate::touch_overlay::TouchPrefs;
        use ss2_platform::touch_controls::TouchButton;
        let fire = TouchPart::Button(TouchButton::Fire);
        let jump = TouchPart::Button(TouchButton::Jump);
        let mut layout = TouchLayout::default();
        layout.put_size(fire, 1.3);
        layout.put_size(TouchPart::Stick, 0.55);
        layout.put(jump, (0.4, 0.6));
        let settings = TouchSettings::default();
        let text = file_text(Some("enabled = true\n"), settings, &layout);
        assert!(
            text.contains("[sizes]") && text.contains("fire = 1.3"),
            "{text}"
        );
        let prefs = TouchPrefs::from(Some(&text), &|_| None, false);
        assert!(prefs.enabled && prefs.settings == settings, "{text}");
        assert_eq!(prefs.layout, layout, "a size beside a place and one alone");
        // Taking the sizes away leaves the places, and the other way round, and neither leaves a table.
        let mut only_places = layout.clone();
        only_places.put_size(fire, 1.0);
        only_places.put_size(TouchPart::Stick, 1.0);
        let places = file_text(Some(&text), settings, &only_places);
        assert!(
            !places.contains("sizes") && places.contains("[layout]"),
            "{places}"
        );
        let mut only_sizes = TouchLayout::default();
        only_sizes.put_size(fire, 1.3);
        let sizes = file_text(Some(&text), settings, &only_sizes);
        assert!(
            !sizes.contains("[layout]") && sizes.contains("[sizes]"),
            "{sizes}"
        );
        assert!(!file_text(Some(&text), settings, &TouchLayout::default()).contains("sizes"));
        // The file of 0.1.3 has no such table: nothing is resized. The environment's settings do not touch the sizes.
        let old = "enabled = true\nscale = 1.2\n[layout]\nfire = [0.5, 0.5]\n";
        let prefs = TouchPrefs::from(Some(old), &|_| None, false);
        assert_eq!(prefs.layout.sizes().count(), 0);
        assert_eq!(prefs.layout.get(fire), Some((0.5, 0.5)));
        let env = |name: &str| (name == "SS2_TOUCH_SCALE").then(|| "0.8".to_owned());
        assert_eq!(TouchPrefs::from(Some(&text), &env, false).layout, layout);
        // A file edited by hand: out of range comes into range, the rest is passed over.
        let wild = "[sizes]\nfire = 9\njump = 0.01\nuse = \"big\"\ngrenade = nan\nnobody = 1.5\nstick = 1.0\nnetricsa = 1.25\n";
        let layout = TouchPrefs::from(Some(wild), &|_| None, true).layout;
        let net = TouchPart::Button(TouchButton::Netricsa);
        assert_eq!(
            layout.sizes().collect::<Vec<_>>(),
            [
                (TouchPart::Button(TouchButton::Fire), 2.0),
                (jump, 0.5),
                (net, 1.25)
            ]
        );
    }

    /// T03-105.
    #[test]
    fn the_places_of_the_controls_are_kept_in_the_file_and_what_is_wrong_in_it_is_passed_over() {
        use crate::touch_overlay::TouchPrefs;
        use ss2_platform::touch_controls::TouchButton;
        let fire = TouchPart::Button(TouchButton::Fire);
        let mut layout = TouchLayout::default();
        layout.put(fire, (0.25, 0.75));
        layout.put(TouchPart::Stick, (0.8, 0.123_456));
        let settings = TouchSettings::default();
        let text = file_text(Some("enabled = true\n"), settings, &layout);
        let prefs = TouchPrefs::from(Some(&text), &|_| None, false);
        assert!(prefs.enabled, "{text}");
        assert_eq!(prefs.settings, settings);
        assert_eq!(prefs.layout.get(fire), Some((0.25, 0.75)));
        assert_eq!(prefs.layout.get(TouchPart::Stick), Some((0.8, 0.1235)));
        // Changing a row afterwards keeps the places, and putting all back leaves no table.
        let again = file_text(Some(&text), settings, &prefs.layout);
        assert_eq!(
            TouchPrefs::from(Some(&again), &|_| None, false).layout,
            prefs.layout
        );
        let back = file_text(Some(&text), settings, &TouchLayout::default());
        assert!(
            !back.contains("layout") && back.contains("enabled = true"),
            "{back}"
        );
        // A file edited by hand.
        let wild = "[layout]\nfire = [1, 0.5]\njump = [0.5]\nuse = \"left\"\nnobody = [0.1, 0.1]\nstick = [nan, 0.5]\n";
        let layout = TouchPrefs::from(Some(wild), &|_| None, true).layout;
        assert_eq!(layout.iter().collect::<Vec<_>>(), [(fire, (1.0, 0.5))]);
    }
}
