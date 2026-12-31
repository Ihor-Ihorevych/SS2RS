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
    COOP_ONLY_ROWS, GameSettings, GameplaySettings, QUALITY_PRESET_ROW, UNUSED_ROWS,
    build_screen_with_all_rows, options_hub, options_text_has_quality, options_text_has_row,
};
use ss2_game::settings::{LANGUAGE_ROW, language_words};
use ss2_platform::touch_controls::TouchSettings;
use ss2_platform_api::{MonitorInfo, resolution_list, select_monitor};
use ss2_render_api::{Camera, Projection};
use ss2_ui::l10n::StringTable;
use ss2_ui::options_panel::OptionsPanel;

use crate::controls::KeyMap;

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

/// The most frames a second a phone starts with (T03-129): what the render scale aims at there (`gpu_scale`). Without a limit a
/// phone whose screen shows 120 pictures a second got 70 or so, each of them for one or for two of the screen's, which looks
/// uneven and only warms the phone.
const PHONE_MAX_FPS: u32 = 60;

/// A line of a phone's options file: its frame limit was written by a version that starts with [`PHONE_MAX_FPS`]. Before,
/// "no limit" was what every phone started with, and it was written down with the first change of any option.
const PHONE_LIMIT_KNOWN: &str = "# max_fps is this player's own choice";

/// The frame limit of a phone's player whose options file is `text`: `limit`, the file's, if they chose it, else a phone's.
fn phone_limit(text: &str, limit: u32) -> u32 {
    if limit == 0 && !text.contains(PHONE_LIMIT_KNOWN) {
        PHONE_MAX_FPS
    } else {
        limit
    }
}

/// The settings file's values with the options file's over them. A missing or unreadable options file is the same as an empty one: this never fails.
pub(crate) fn load(core: &Settings, options_path: Option<&Path>) -> Loaded {
    let text = options_path
        .and_then(|path| {
            let bytes = ss2_core::replace::read_or_set_aside(path)?;
            let text = ss2_core::text::decode_text(&bytes);
            // Each line stands alone, so only a file that is no text is given up as a whole: a power cut can leave zeros.
            if text.contains('\0') {
                ss2_core::replace::set_aside(path, &"it is not a text");
                return None;
            }
            Some(text)
        })
        .unwrap_or_default();
    let mut game = GameSettings::from_core(core).with_options_text(&text);
    if cfg!(target_os = "android") {
        game.video.max_fps = phone_limit(&text, game.video.max_fps);
    }
    Loaded {
        game,
        quality_chosen: options_text_has_quality(&text),
        resolution_chosen: options_text_has_row(&text, "resolution"),
        mouse_chosen: options_text_has_row(&text, "mouse_sensitivity"),
        display_chosen: ["gamma", "brightness", "contrast"]
            .iter()
            .any(|id| options_text_has_row(&text, id)),
    }
}

/// Write the options file (to a temporary sibling first, then renamed, so a crash cannot leave half a file, and a failure leaves the
/// file that was there).
///
/// # Errors
/// The reason, with the path, if the folder or file cannot be written.
pub(crate) fn save(path: &Path, game: &GameSettings) -> Result<(), String> {
    write_text(path, game.options_text())
}

/// [`save`] for what the files may hold now: not a display under its countdown, not the command line (T10-193, `crate::on_disk`).
pub(crate) fn save_kept(
    path: &Path,
    game: &GameSettings,
    kept: &mut crate::on_disk::OnDisk,
) -> Result<(), String> {
    write_text(path, kept.options_text(game))
}

fn write_text(path: &Path, mut text: String) -> Result<(), String> {
    if cfg!(target_os = "android") {
        text = format!("{PHONE_LIMIT_KNOWN}\n{text}");
    }
    crate::write_trouble::write_replacing(path, text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// [`save`], and the player is told (once, `crate::write_trouble`) when it could not be written; the log keeps the reason.
pub(crate) fn save_telling(path: &Path, game: &GameSettings) {
    crate::write_trouble::report(crate::write_trouble::Kind::Settings, path, save(path, game));
}

/// [`save_kept`], told as [`save_telling`] does.
pub(crate) fn save_kept_telling(
    path: &Path,
    game: &GameSettings,
    kept: &mut crate::on_disk::OnDisk,
) {
    crate::write_trouble::report(
        crate::write_trouble::Kind::Settings,
        path,
        save_kept(path, game, kept),
    );
}

/// The resolutions to offer: those of the monitor the window is on (`here`, its place in `monitors`) or else of the primary one, or a short list of common ones when
/// the window layer reports none. The list of a monitor is what it can show: another screen offers other sizes (T10-193).
pub(crate) fn resolutions(monitors: &[MonitorInfo], here: Option<usize>) -> Vec<(u32, u32)> {
    let list = here
        .filter(|&i| i < monitors.len())
        .or_else(|| select_monitor(monitors, None))
        .map(|i| resolution_list(&monitors[i], MIN_RESOLUTION))
        .unwrap_or_default();
    if list.is_empty() {
        FALLBACK_RESOLUTIONS.to_vec()
    } else {
        list
    }
}

/// The size of a window to ask for when the options file holds `saved`: the same, but no larger than the primary monitor, so that a size chosen on a bigger
/// screen (a laptop taken off its dock) does not open a window whose edges are off this one (T10-168). The screen offers only what the monitor has, so
/// only a file can hold more. Without a monitor `saved` stays.
pub(crate) fn fit_saved_size(saved: (u32, u32), monitors: &[MonitorInfo]) -> (u32, u32) {
    let Some(&(width, height)) = select_monitor(monitors, None)
        .map(|i| &monitors[i].size)
        .filter(|size| size.0 > 0 && size.1 > 0)
    else {
        return saved;
    };
    (saved.0.min(width), saved.1.min(height))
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
    can_test: bool,
    strings: &StringTable,
    net: &NetShown<'_>,
) -> Option<OptionsPanel> {
    let hidden = hidden_rows(cfg!(target_os = "android"), net.hosting);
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
            screen.set_default("max_fps", &PHONE_MAX_FPS.to_string());
        }
        Ok(screen)
    }) {
        Ok(mut screen) => match options_hub(&screen) {
            Ok(mut hub) => {
                // T10-142: the captions through the install's text tables (the retail install has none, so they read as written).
                labels::localize(&mut screen, Some(&mut hub), &|t| {
                    strings.translate(t).into_owned()
                });
                let mut panel = OptionsPanel::new(screen).with_hub(hub);
                // T03-105: the page with the touch controls' rows opens the screen they are arranged on.
                if touch.is_some() {
                    panel = panel.with_host_button(
                        crate::touch_options::FIRST_ROW,
                        crate::touch_options::ARRANGE,
                    );
                }
                // The Video page's "Auto detect quality" button chooses the preset the machine's test gave (T10-142).
                Some(if can_test {
                    panel.with_auto_detect(QUALITY_PRESET_ROW)
                } else {
                    panel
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

/// The rows of the game's window: a phone has none, its screen is always filled whole (T03-112).
const WINDOW_ROWS: [&str; 2] = ["window_mode", "resolution"];

/// The rows left off the pages: those nothing reads (T10-168), the co-op rules (friendly fire, per-player scaling) unless
/// this player is `hosting`, and on a `phone` those of the window.
fn hidden_rows(phone: bool, hosting: bool) -> Vec<&'static str> {
    let mut hidden = UNUSED_ROWS.to_vec();
    if !hosting {
        hidden.extend(COOP_ONLY_ROWS);
    }
    if phone {
        hidden.extend(WINDOW_ROWS);
    }
    hidden
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
