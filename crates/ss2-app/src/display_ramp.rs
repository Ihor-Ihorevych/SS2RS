//! The display gamma ramp the app runs with (T04-107, RFC 0013 amendment 37).
//!
//! The original keeps `gfx_fGamma`, `gfx_fBrightness`, `gfx_fContrast`, the three colour biases and `gfx_iLevels` in the install's `Sam2.ini`; its video options
//! write the first three. Here the player's choices are the settings screen's gamma, brightness and contrast rows ([`DisplaySettings`], saved in `options.toml`),
//! the install supplies the biases and the level count, and, until the player has chosen a row, the three values too.

use ss2_game::settings::DisplaySettings;
use ss2_render::GammaRamp;
use ss2_vfs::Vfs;
use ss2_world::load::ini_number;

use crate::level_session::OPTIONS_FILE;

/// What the install's `Sam2.ini` holds of the ramp; a missing file or line is the engine's shipped value (the identity).
pub(crate) fn from_install(vfs: &dyn Vfs) -> GammaRamp {
    let text = ss2_vfs::VfsPath::new(OPTIONS_FILE)
        .ok()
        .and_then(|path| vfs.read(&path).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    from_text(&text)
}

/// [`from_install`] for the text of the options file.
fn from_text(text: &str) -> GammaRamp {
    let shipped = GammaRamp::default();
    let number = |name: &str, otherwise: f32| {
        ini_number(text, name)
            .filter(|v| v.is_finite())
            .unwrap_or(otherwise)
    };
    GammaRamp {
        gamma: number("gfx_fGamma", shipped.gamma),
        brightness: number("gfx_fBrightness", shipped.brightness),
        contrast: number("gfx_fContrast", shipped.contrast),
        bias: [
            number("gfx_fRedBias", shipped.bias[0]),
            number("gfx_fGreenBias", shipped.bias[1]),
            number("gfx_fBlueBias", shipped.bias[2]),
        ],
        levels: ini_number(text, "gfx_iLevels")
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map_or(shipped.levels, |v| v as u32),
    }
    .clamped()
}

/// The slider values of an install's ramp, for the settings screen to start from while the player has not chosen.
pub(crate) fn display_of(ramp: &GammaRamp) -> DisplaySettings {
    DisplaySettings::from_install(ramp.gamma, ramp.brightness, ramp.contrast)
}

/// The ramp to draw with: the install's biases and levels, and the player's gamma, brightness and contrast. The renderer holds the values to the
/// original's ranges.
pub(crate) fn ramp(install: &GammaRamp, display: &DisplaySettings) -> GammaRamp {
    GammaRamp {
        gamma: display.gamma,
        brightness: display.brightness,
        contrast: display.contrast,
        ..*install
    }
}

/// A diagnostic for pictures made without the options screen: `SS2_GAMMA`, `SS2_BRIGHTNESS` and `SS2_CONTRAST` replace the value of the ramp.
pub(crate) fn with_env_override(mut ramp: GammaRamp) -> GammaRamp {
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
    };
    if let Some(v) = number("SS2_GAMMA") {
        ramp.gamma = v;
    }
    if let Some(v) = number("SS2_BRIGHTNESS") {
        ramp.brightness = v;
    }
    if let Some(v) = number("SS2_CONTRAST") {
        ramp.contrast = v;
    }
    ramp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_options_file_is_the_identity() {
        let text = "gfx_fBrightness = 0;\ngfx_fContrast = 1;\ngfx_fGamma = 1;\ngfx_fRedBias = 1;\ngfx_fGreenBias = 1;\ngfx_fBlueBias = 1;\ngfx_iLevels = 256;\n";
        assert!(from_text(text).is_identity());
        assert!(from_text("").is_identity());
        assert!(from_text("gfx_fGamma = nonsense;").is_identity());
    }

    #[test]
    fn a_changed_options_file_is_read_and_held_to_the_originals_ranges() {
        let r = from_text(
            "gfx_fGamma = 1.2;\ngfx_fBrightness = 5;\ngfx_fRedBias = 0.5;\ngfx_iLevels = 64;\n",
        );
        assert_eq!(r.gamma, 1.2);
        assert_eq!(r.brightness, 0.9);
        assert_eq!(r.bias, [0.5, 1.0, 1.0]);
        assert_eq!(r.levels, 64);
        assert_eq!(from_text("gfx_iLevels = 1;").levels, 2);
    }

    #[test]
    fn the_players_sliders_replace_the_three_values_and_keep_the_installs_biases() {
        let install = from_text("gfx_fRedBias = 0.5;\ngfx_iLevels = 128;\n");
        let mine = DisplaySettings {
            gamma: 1.2,
            brightness: -0.1,
            contrast: 0.8,
        };
        let r = ramp(&install, &mine);
        assert_eq!((r.gamma, r.brightness, r.contrast), (1.2, -0.1, 0.8));
        assert_eq!((r.bias, r.levels), (install.bias, 128));
        assert!(ramp(&GammaRamp::default(), &DisplaySettings::default()).is_identity());
        // The install's own gamma is where the sliders start.
        assert_eq!(
            display_of(&from_text("gfx_fGamma = 2;\ngfx_fContrast = 1;")).gamma,
            1.5
        );
    }
}
