//! The touch controls' rows on the options screen (T03-052): size, opacity, hand and look speed, on the Controls tab, only
//! while the touch controls are on (a phone, or `SS2_TOUCH=1`).
//!
//! The values are not part of `settings.toml` or `options.toml`: they live in `touch.toml` beside the settings file
//! ([`crate::touch_overlay::TouchPrefs`]), as before, and these rows are a way to edit that file. The screen is built with the rows
//! ([`rows`], then [`load`] the values in force); when the player changes one, [`settings_over`] reads the screen back and
//! [`file_text`] gives the new file. A value the environment gave (`SS2_TOUCH_SCALE` and the others) wins at the next start, as it
//! always did.

use ss2_platform::touch_controls::{MAX_SCALE, MIN_OPACITY, MIN_SCALE, TouchSettings};
use ss2_ui::settings_model::{RowKind, RowSpec, SettingsScreen, ValueFormat};

/// The rows' names (also the keys the screen is read back by); none is one of the settings screen's own.
const SCALE: &str = "touch_scale";
const OPACITY: &str = "touch_opacity";
const LEFT_HANDED: &str = "touch_left_handed";
const LOOK: &str = "touch_look_speed";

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
    }
    .sanitized()
}

/// The text of `touch.toml` after the player chose `settings`: the four values set in the file as it was (`existing`, so that
/// `enabled` and anything else in it stay), or in a new one.
pub(crate) fn file_text(existing: Option<&str>, settings: TouchSettings) -> String {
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
    table.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_ui::settings_model::{Step, TabSpec};

    fn screen() -> SettingsScreen {
        SettingsScreen::new(vec![TabSpec::new("Controls", rows())], 15.0).unwrap()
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
        };
        load(&mut s, now);
        s.step(SCALE, Step::Increase).unwrap();
        s.step(LEFT_HANDED, Step::Increase).unwrap();
        s.apply(0.0).unwrap();
        let after = settings_over(&s, now);
        assert!((after.scale - 1.3).abs() < 1e-4, "{after:?}");
        assert!(after.left_handed);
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
        };
        let text = file_text(Some("enabled = true\nmystery = 3\n"), chosen);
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
        // A new file, and a broken one, are written afresh.
        assert!(file_text(None, chosen).contains("left_handed = true"));
        assert!(file_text(Some("this is [not toml"), chosen).contains("scale"));
    }
}
