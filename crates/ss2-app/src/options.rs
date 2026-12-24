//! The options screen's side of the app (roadmap T04-052): where the settings the settings file has no room for are kept, the screen built from the
//! settings in force, and the small pure functions that put a setting to work (the mouse, the field of view).
//!
//! The screen itself is `ss2_ui::options_panel`; its rows and how they read back are `ss2_game::settings`. What `App` does with a changed value is in
//! `App::options_applied` (`crate::app`).

use std::path::{Path, PathBuf};

use ss2_core::math::Vec2;
use ss2_core::settings::Settings;
use ss2_game::player_view::{MAIN_FOV_X_AT_4_3_DEG, main_view_fov_y, main_view_fov_y_for};
use ss2_game::settings::labels;
use ss2_game::settings::{
    COOP_ONLY_ROWS, GameSettings, GameplaySettings, QUALITY_PRESET_ROW, build_screen_with_all_rows,
    options_hub, options_text_has_quality, options_text_has_row,
};
use ss2_game::settings::{LANGUAGE_ROW, language_words};
use ss2_platform::touch_controls::TouchSettings;
use ss2_platform_api::{MonitorInfo, resolution_list, select_monitor};
use ss2_render_api::quality::QualityTier;
use ss2_render_api::{Camera, Projection};
use ss2_ui::l10n::StringTable;
use ss2_ui::options_panel::OptionsPanel;

use crate::controls::KeyMap;

/// The rows of the settings screen the app cannot put to work yet, so it does not show them: how the UI meets a wide window and the UI size (the screens
/// take their metrics from `ScreenMetrics::for_window` with the default settings and the renderer draws with its own `Canvas::fit`, so a changed value would be
/// laid out one way and drawn another until the renderer's canvas comes from `ScreenMetrics`, T10-057). They keep the value the options file has.
pub(crate) const HIDDEN_ROWS: [&str; 2] = ["aspect", "ui_scale"];

/// How long a changed window mode or resolution is shown before it is put back unless the player keeps it (the model's own number is a guess too).
pub(crate) const CONFIRM_SECS: f32 = 15.0;

/// The smallest resolution the screen offers.
const MIN_RESOLUTION: (u32, u32) = (800, 600);

/// What the screen offers when the window layer reports no monitor.
const FALLBACK_RESOLUTIONS: [(u32, u32); 6] = [
    (1280, 720),
    (1366, 768),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// The file beside the settings file that keeps what `settings.toml` has no room for (`GameSettings::options_text`).
pub(crate) fn options_file(settings_path: &Path) -> PathBuf {
    settings_path.with_file_name("options.toml")
}

/// The settings in force at start, and which of them the player had chosen before: without a quality the app starts from the tier its adapter suggests,
/// without a resolution the window keeps the size it opens with.
#[derive(Debug, PartialEq)]
pub(crate) struct Loaded {
    pub(crate) game: GameSettings,
    pub(crate) quality_chosen: bool,
    pub(crate) resolution_chosen: bool,
    /// Whether the options file holds the mouse sensitivity (without it the app starts from the original's `Sam2.ini`).
    pub(crate) mouse_chosen: bool,
    /// Whether the options file holds any of the gamma, brightness and contrast rows (without them the app starts from the original's `Sam2.ini`, T04-107).
    pub(crate) display_chosen: bool,
}

/// The settings file's values with the options file's over them. A missing or unreadable options file is the same as an empty one: this never fails.
pub(crate) fn load(core: &Settings, options_path: Option<&Path>) -> Loaded {
    let text = options_path
        .and_then(|path| match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!("cannot read {}: {e}; using defaults", path.display());
                None
            }
        })
        .unwrap_or_default();
    Loaded {
        game: GameSettings::from_core(core).with_options_text(&text),
        quality_chosen: options_text_has_quality(&text),
        resolution_chosen: options_text_has_row(&text, "resolution"),
        mouse_chosen: options_text_has_row(&text, "mouse_sensitivity"),
        display_chosen: ["gamma", "brightness", "contrast"]
            .iter()
            .any(|id| options_text_has_row(&text, id)),
    }
}

/// Write the options file (to a temporary sibling first, then renamed, so a crash cannot leave half a file).
///
/// # Errors
/// The reason, with the path, if the folder or file cannot be written.
pub(crate) fn save(path: &Path, game: &GameSettings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, game.options_text())
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot write {}: {e}", path.display())
    })
}

/// The resolutions to offer: those of the primary monitor, or a short list of common ones when the window layer reports none.
pub(crate) fn resolutions(monitors: &[MonitorInfo]) -> Vec<(u32, u32)> {
    let list = select_monitor(monitors, None)
        .map(|i| resolution_list(&monitors[i], MIN_RESOLUTION))
        .unwrap_or_default();
    if list.is_empty() {
        FALLBACK_RESOLUTIONS.to_vec()
    } else {
        list
    }
}

/// What the Network page and the co-op rules need to know besides the settings: the co-op preferences in force and whether a co-op game is being hosted.
pub(crate) struct NetShown<'a> {
    pub(crate) prefs: &'a crate::coop_lan::CoopPrefs,
    /// Whether the `net_graph` overlay is on now (the console may have switched it).
    pub(crate) net_graph: bool,
    /// Whether the player is hosting a co-op game (the rows that matter only to a host show).
    pub(crate) hosting: bool,
    /// The languages there is something for (`crate::strings::folders`), for the Game page's row.
    pub(crate) languages: &'a [String],
}

/// The options screen showing `game`; `None` (and a warning) if it cannot be built, which leaves the menu on its built-in rows.
/// `touch` is the touch controls' settings in force when they are on (a phone, or `SS2_TOUCH=1`): the Controls tab then has their rows
/// (T03-052); `None` leaves them out.
#[allow(clippy::too_many_arguments)] // what the screen shows is many independent things the caller holds
pub(crate) fn panel(
    game: &GameSettings,
    resolutions: &[(u32, u32)],
    keys: &KeyMap,
    key_defaults: &KeyMap,
    touch: Option<TouchSettings>,
    detected: Option<QualityTier>,
    strings: &StringTable,
    net: &NetShown<'_>,
) -> Option<OptionsPanel> {
    // The co-op rules (friendly fire, per-player scaling) show only while hosting; the others always.
    let mut hidden: Vec<&str> = HIDDEN_ROWS.to_vec();
    if !net.hosting {
        hidden.extend(COOP_ONLY_ROWS);
    }
    let built = build_screen_with_all_rows(
        game,
        resolutions,
        CONFIRM_SECS,
        &hidden,
        key_defaults.rows(),
        touch
            .map(|_| crate::touch_options::rows())
            .unwrap_or_default(),
        crate::net_options::rows(),
    );
    match built.and_then(|mut screen| {
        for info in &crate::controls::ACTIONS {
            screen.load(&crate::controls::row_id(info.id), &keys.row_text(info.id))?;
            screen.load(
                &crate::controls::pad_row_id(info.id),
                &keys.pad_row_text(info.id),
            )?;
        }
        if let Some(touch) = touch {
            crate::touch_options::load(&mut screen, touch);
        }
        crate::net_options::load(&mut screen, net.prefs, net.net_graph);
        screen.set_choices(LANGUAGE_ROW, language_words(net.languages, &game.language));
        // A phone starts below the full render scale, and choosing a quality preset there keeps to it.
        if cfg!(target_os = "android") {
            screen.cap_presets("render_scale", crate::app::PHONE_RENDER_SCALE);
        }
        Ok(screen)
    }) {
        Ok(mut screen) => match options_hub(&screen) {
            Ok(mut hub) => {
                // T10-142: the captions through the install's text tables (the retail install has none, so they read as written).
                labels::localize(&mut screen, Some(&mut hub), &|t| {
                    strings.translate(t).into_owned()
                });
                let panel = OptionsPanel::new(screen).with_hub(hub);
                // The Video page's "Auto detect quality" button chooses the preset the machine's test gave (T10-142).
                Some(match detected {
                    Some(tier) => panel.with_auto_detect(QUALITY_PRESET_ROW, tier.name()),
                    None => panel,
                })
            }
            Err(e) => {
                tracing::warn!("cannot build the options hub: {e}");
                labels::localize(&mut screen, None, &|t| strings.translate(t).into_owned());
                Some(OptionsPanel::new(screen))
            }
        },
        Err(e) => {
            tracing::warn!("cannot build the options screen: {e}");
            None
        }
    }
}

/// The look of a frame (mouse pixels, `y` positive looks down) after the mouse settings: scaled by the sensitivity, `y` flipped when inverted.
pub(crate) fn scaled_look(look: Vec2, gameplay: &GameplaySettings) -> Vec2 {
    let s = gameplay.mouse_sensitivity;
    Vec2::new(
        look.x * s,
        look.y * if gameplay.invert_mouse { -s } else { s },
    )
}

/// `camera` with the player's field of view (`fov_x_at_4_3_deg`, the settings screen's row) in place of the game's own: the vertical field of view is scaled by
/// what the chosen horizontal one gives at `aspect` relative to the default one, so a zoom (which multiplies it) keeps working. The default changes nothing.
pub(crate) fn with_fov(mut camera: Camera, aspect: f32, fov_x_at_4_3_deg: f32) -> Camera {
    if fov_x_at_4_3_deg == MAIN_FOV_X_AT_4_3_DEG {
        return camera;
    }
    if let Projection::Perspective { fov_y, .. } = &mut camera.projection {
        *fov_y *= main_view_fov_y_for(fov_x_at_4_3_deg, aspect) / main_view_fov_y(aspect);
    }
    camera
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
