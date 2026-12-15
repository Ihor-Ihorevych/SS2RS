//! The player's crosshair (T10-040): whether it is drawn, which picture, how large and in which colour, as the original's options say.
//!
//! **Where the choice comes from:** `hud_bShowCrosshair` of the install's `Sam2.ini`, and the picture, colour and size rows of the active profile's options
//! (`controls::Imported`). Without a profile the options screen's own defaults apply: picture 0, white, size 0.75 (its slider starts at 75).
//!
//! **How the original draws it** (`CPlayerPuppetEntity::RenderView`): a square picture at the centre of the view, tinted with the chosen colour, or with
//! the health colour of the living puppet under it; the square's half side is the size times 30 pixels, at least 10, in the pixels of the view (so it is
//! the same few pixels at any resolution). It is not drawn while the player is dead or riding, while the weapon hides it (the zoomed sniper) or when
//! `hud_bShowCrosshair` is off. **Chosen:** the pixels are those of a 768 pixel high view, scaled to the window's height, so a large window does not get
//! a crosshair a few pixels wide.

use ss2_ui::Color;

use crate::controls::Imported;

/// The options screen's slider default (75 percent).
const DEFAULT_SIZE: f32 = 0.75;
/// Pixels of half side per unit of size.
const HALF_SIDE_PER_SIZE: f32 = 30.0;
/// The smallest half side, in pixels.
const MIN_HALF_SIDE: i32 = 10;
/// The view height the original's pixel sizes are read at (**chosen**).
const REFERENCE_HEIGHT: f32 = 768.0;
/// How many pictures `PlayerCrosshairs.rsc` holds.
const PICTURES: u8 = 20;

/// The colours of the options screen's colour box, in its order.
const COLORS: [[f32; 3]; 8] = [
    [1.0, 1.0, 1.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 1.0],
    [1.0, 0.0, 1.0],
    [0.0, 0.0, 0.0],
];

/// What the player chose for the crosshair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CrosshairChoice {
    /// `hud_bShowCrosshair`.
    pub(crate) show: bool,
    /// Which picture (0 to 19).
    pub(crate) index: u8,
    /// The size as the options store it (the slider over 100).
    size: f32,
    /// The tint when nothing is under the crosshair.
    pub(crate) color: Color,
}

impl Default for CrosshairChoice {
    fn default() -> Self {
        Self {
            show: true,
            index: 0,
            size: DEFAULT_SIZE,
            color: color_of(0),
        }
    }
}

/// The colour of entry `index` of the colour box (white for one it does not have).
pub(crate) fn color_of(index: u8) -> Color {
    let [r, g, b] = COLORS.get(usize::from(index)).copied().unwrap_or(COLORS[0]);
    Color([r, g, b, 1.0])
}

impl CrosshairChoice {
    /// The choice of the original's own options (what [`controls::import_profile`](crate::controls::import_profile) found).
    pub(crate) fn from_imported(imported: &Imported) -> Self {
        let mut choice = Self {
            show: imported.show_crosshair.unwrap_or(true),
            ..Self::default()
        };
        if let Some(c) = imported.crosshair {
            if c.texture < PICTURES {
                choice.index = c.texture;
            }
            choice.color = color_of(c.color);
            choice.size = c.size.max(0.0);
        }
        choice
    }

    /// The picture's side as a share of the window's height.
    pub(crate) fn size_share(&self) -> f32 {
        let half = ((self.size * HALF_SIDE_PER_SIZE) as i32).max(MIN_HALF_SIDE);
        2.0 * half as f32 / REFERENCE_HEIGHT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::ProfileCrosshair;

    #[test]
    fn without_a_profile_the_screens_defaults_are_used() {
        let c = CrosshairChoice::from_imported(&Imported::default());
        assert!(c.show);
        assert_eq!(c.index, 0);
        assert_eq!(c.color, Color([1.0; 4]));
        // 0.75 of 30 pixels is 22 whole ones: a 44 pixel square of a 768 pixel view.
        assert!((c.size_share() - 44.0 / 768.0).abs() < 1e-6);
    }

    #[test]
    fn the_profile_picks_picture_colour_and_size() {
        let imported = Imported {
            show_crosshair: Some(false),
            crosshair: Some(ProfileCrosshair {
                texture: 7,
                color: 2,
                size: 1.0,
            }),
            ..Imported::default()
        };
        let c = CrosshairChoice::from_imported(&imported);
        assert!(!c.show);
        assert_eq!(c.index, 7);
        assert_eq!(c.color, Color([0.0, 1.0, 0.0, 1.0]));
        assert!((c.size_share() - 60.0 / 768.0).abs() < 1e-6);
    }

    #[test]
    fn a_tiny_size_keeps_the_smallest_square_and_odd_values_fall_back() {
        let imported = Imported {
            crosshair: Some(ProfileCrosshair {
                texture: 99,
                color: 200,
                size: 0.1,
            }),
            ..Imported::default()
        };
        let c = CrosshairChoice::from_imported(&imported);
        assert_eq!(c.index, 0);
        assert_eq!(c.color, Color([1.0; 4]));
        assert!((c.size_share() - 20.0 / 768.0).abs() < 1e-6);
        assert_eq!(color_of(7), Color([0.0, 0.0, 0.0, 1.0]));
    }

    /// The owner's own profiles carry the three crosshair values (data-gated: skips without an install).
    #[test]
    fn a_real_profile_file_gives_its_crosshair() {
        let dir = ss2_testkit::require_game_data!();
        let profiles = dir.join("Content/SeriousSam2/PlayerProfiles");
        let Ok(entries) = std::fs::read_dir(profiles) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(bytes) = std::fs::read(entry.path().join("Profile.dat")) else {
                continue;
            };
            if let Some(c) = crate::controls::profile_crosshair(&bytes) {
                assert!(c.texture < PICTURES && c.color < 8, "{c:?}");
                assert!(c.size > 0.0 && c.size <= 2.0, "{c:?}");
            }
        }
    }

    /// The mounted install shows the active profile, so the choice is the player's own (data-gated).
    #[test]
    fn the_mounted_install_gives_the_active_profiles_choice() {
        let dir = ss2_testkit::require_game_data!();
        let Ok(game) = crate::level_session::GameData::open(&dir) else {
            return;
        };
        let imported = crate::controls::import_profile(game.vfs());
        if dir.join("Content/SeriousSam2/PlayerProfiles").is_dir() {
            assert!(!imported.keys.is_empty(), "the profile's keys are seen");
            let choice = CrosshairChoice::from_imported(&imported);
            assert!(choice.size_share() >= 20.0 / REFERENCE_HEIGHT);
            assert!(imported.show_crosshair.is_some());
        }
    }
}
