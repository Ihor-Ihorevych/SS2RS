//! The player's crosshair (T10-040): whether it is drawn, which picture, how large and in which colour, as the original's options say.
//!
//! **Where the choice comes from:** `hud_bShowCrosshair` of the install's `Sam2.ini`, and the picture, colour and size rows of the active profile's options
//! (`controls::Imported`). Without a profile the options screen's own defaults apply: picture 0, white, size 0.75 (its slider starts at 75).
//! What the player chose on our own settings screen (`CrosshairSettings`, kept in `options.toml`) goes over the profile, one value at a time
//! ([`CrosshairChoice::chosen`]); a value never chosen there stays the profile's.
//!
//! **How the original draws it** (`CPlayerPuppetEntity::RenderView`): a square picture at the centre of the view, tinted with the chosen colour, or with
//! the health colour of the living puppet under it; the square's half side is the size times 30 pixels, at least 10, in the pixels of the view (so it is
//! the same few pixels at any resolution). It is not drawn while the player is dead or carries a thing, while the weapon hides it (the zoomed sniper) or
//! when `hud_bShowCrosshair` is off. **In a ride** (T10-218, `CPuppetEntity::RenderView`) the ride draws a sight of its own ([`RideSight`]), whatever the
//! player chose for his. **Chosen:** the pixels are those of a 768 pixel high view, scaled to the window's height, so a large window does not get
//! a crosshair a few pixels wide.

use ss2_format_ep::ParamValue;
use ss2_format_rsc::ResourceDatabase;
use ss2_game::auto_aim::AutoAimAngle;
use ss2_game::difficulty::GLOBAL_PARAMS_PATH;
use ss2_game::settings::{CROSSHAIR_PICTURES, CROSSHAIR_SIZE_RANGE, CrosshairSettings};
use ss2_ui::Color;
use ss2_vfs::{Vfs, VfsPath};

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
const PICTURES: u8 = CROSSHAIR_PICTURES;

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

/// The number of the ride's sight among the crosshair pictures: after those of the player's choice.
pub(crate) const RIDE_SIGHT: u8 = PICTURES;
/// The distance the size is read at when nothing is under the sight, metres.
const NOTHING_AHEAD: f32 = 10_000.0;

/// The sight of a ride (T10-218): `ggp_ptxCrosshair` and `ggp_ghCrosshairSize` of `GlobalGameParameters.rsc`. Its side is the
/// graph's value at the distance of what is under it, in the same pixels as the player's crosshair, and its colour is white or
/// the health colour of the living puppet under it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RideSight {
    /// The picture's file; empty when the parameters name none (the player's default picture is drawn then).
    pub(crate) picture: String,
    /// A number over distance, as the file's other graph holders are.
    side: AutoAimAngle,
}

impl RideSight {
    fn read(vfs: &dyn Vfs) -> Result<Self, String> {
        let path = VfsPath::new(GLOBAL_PARAMS_PATH).map_err(|e| e.to_string())?;
        let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
        let db = ResourceDatabase::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let side = db
            .root
            .find("ggp_ghCrosshairSize")
            .and_then(ParamValue::as_object)
            .and_then(AutoAimAngle::from_object)
            .ok_or("no usable `ggp_ghCrosshairSize`")?;
        let picture = db
            .root
            .find("ggp_ptxCrosshair")
            .and_then(ParamValue::as_file)
            .unwrap_or_default()
            .to_owned();
        Ok(Self { picture, side })
    }

    /// The sight of the game's (or a mod's) parameter file.
    pub(crate) fn load(vfs: &dyn Vfs) -> Option<Self> {
        Self::read(vfs)
            .inspect_err(|e| tracing::warn!("the sight of a ride: {GLOBAL_PARAMS_PATH}: {e}"))
            .ok()
    }

    /// The picture's side as a share of the window's height with something `distance` metres away under it.
    pub(crate) fn size_share(&self, distance: Option<f32>) -> f32 {
        let half = (self.side.degrees(distance.unwrap_or(NOTHING_AHEAD)) * 0.5) as i32;
        2.0 * half as f32 / REFERENCE_HEIGHT
    }
}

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
    /// Which entry of the colour box the tint is.
    color_index: u8,
}

impl Default for CrosshairChoice {
    fn default() -> Self {
        Self {
            show: true,
            index: 0,
            size: DEFAULT_SIZE,
            color: color_of(0),
            color_index: 0,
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
            choice.color_index = c.color;
            choice.size = c.size.max(0.0);
        }
        choice
    }

    /// This choice with the values the player chose on the settings screen over it (a value not chosen stays as it is).
    pub(crate) fn chosen(mut self, settings: &CrosshairSettings) -> Self {
        if let Some(picture) = settings.picture.filter(|p| *p < PICTURES) {
            self.index = picture;
        }
        if let Some(color) = settings.color {
            self.color = color_of(color);
            self.color_index = color;
        }
        if let Some(size) = settings.size {
            self.size = size.max(0.0);
        }
        self
    }

    /// What the settings screen's rows show for this choice: every value filled in (a size the screen cannot offer is brought into its range).
    pub(crate) fn shown(&self) -> CrosshairSettings {
        CrosshairSettings {
            picture: Some(self.index),
            color: Some(self.color_index),
            size: Some(
                self.size
                    .clamp(CROSSHAIR_SIZE_RANGE.0, CROSSHAIR_SIZE_RANGE.1),
            ),
        }
    }

    /// The picture's side as a share of the window's height.
    pub(crate) fn size_share(&self) -> f32 {
        let half = ((self.size * HALF_SIDE_PER_SIZE) as i32).max(MIN_HALF_SIDE);
        2.0 * half as f32 / REFERENCE_HEIGHT
    }
}

/// The settings the screen read back (`read`, built over [`CrosshairChoice::shown`]) with every value still equal to what the profile's choice showed
/// put back to not chosen, unless it was chosen before (`before`): only a real pick overrides the profile.
pub(crate) fn keep_unchosen(
    before: &CrosshairSettings,
    read: &CrosshairSettings,
    profile: &CrosshairChoice,
) -> CrosshairSettings {
    let shown = profile.shown();
    CrosshairSettings {
        picture: if before.picture.is_none() && read.picture == shown.picture {
            None
        } else {
            read.picture
        },
        color: if before.color.is_none() && read.color == shown.color {
            None
        } else {
            read.color
        },
        size: if before.size.is_none()
            && read
                .size
                .zip(shown.size)
                .is_some_and(|(a, b)| (a - b).abs() < 1e-4)
        {
            None
        } else {
            read.size
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::ProfileCrosshair;

    fn profile_choice() -> CrosshairChoice {
        CrosshairChoice::from_imported(&Imported {
            crosshair: Some(ProfileCrosshair {
                texture: 7,
                color: 2,
                size: 1.0,
            }),
            ..Imported::default()
        })
    }

    #[test]
    fn a_chosen_value_overrides_the_profile_one_at_a_time() {
        let c = profile_choice().chosen(&CrosshairSettings {
            picture: Some(3),
            color: None,
            size: Some(0.5),
        });
        assert_eq!(c.index, 3);
        assert_eq!(
            c.color,
            Color([0.0, 1.0, 0.0, 1.0]),
            "the colour stays the profile's"
        );
        assert!((c.size_share() - 30.0 / 768.0).abs() < 1e-6);
        assert_eq!(
            profile_choice().chosen(&CrosshairSettings::default()),
            profile_choice()
        );
    }

    #[test]
    fn the_rows_show_the_profile_and_only_a_real_pick_is_kept() {
        let profile = profile_choice();
        let shown = profile.shown();
        assert_eq!(
            (shown.picture, shown.color, shown.size),
            (Some(7), Some(2), Some(1.0))
        );
        // Nothing touched: everything goes back to not chosen.
        let none = CrosshairSettings::default();
        assert_eq!(keep_unchosen(&none, &shown, &profile), none);
        // The colour is picked (even the default white, which differs from the profile's green); the rest is not.
        let picked = CrosshairSettings {
            color: Some(0),
            ..shown
        };
        assert_eq!(
            keep_unchosen(&none, &picked, &profile),
            CrosshairSettings {
                color: Some(0),
                ..none
            }
        );
        // A value chosen before stays chosen, even when it now spells the profile's.
        let before = CrosshairSettings {
            picture: Some(7),
            ..none
        };
        assert_eq!(keep_unchosen(&before, &shown, &profile).picture, Some(7));
    }

    #[test]
    fn a_profile_size_the_screen_cannot_offer_is_shown_inside_its_range() {
        let wild = CrosshairChoice::from_imported(&Imported {
            crosshair: Some(ProfileCrosshair {
                texture: 0,
                color: 0,
                size: 9.0,
            }),
            ..Imported::default()
        });
        assert_eq!(wild.shown().size, Some(CROSSHAIR_SIZE_RANGE.1));
    }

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

    /// T10-218: the sight of a ride is the one the game's parameters name, and smaller the farther what is under it is.
    #[test]
    fn the_rides_sight_is_read_from_the_game() {
        let dir = ss2_testkit::require_game_data!();
        let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
        let sight = RideSight::load(game.vfs()).expect("the sight");
        assert!(sight.picture.to_ascii_lowercase().ends_with(".tex"));
        let sizes =
            [Some(1.0), Some(10.0), Some(50.0), Some(200.0), None].map(|d| sight.size_share(d));
        println!("{sight:?}: {sizes:?}");
        assert!(sizes.is_sorted_by(|a, b| a >= b), "{sizes:?}");
        assert!(sizes[4] > 0.0);
    }

    /// The side of the sight in the view's pixels, and what a file without a graph gives.
    #[test]
    fn the_rides_sight_is_half_the_graph_to_each_side() {
        let sight = RideSight {
            picture: String::new(),
            side: AutoAimAngle::retail(),
        };
        // 5 pixels at the eye: two whole ones to each side.
        assert_eq!(sight.size_share(Some(0.0)), 4.0 / REFERENCE_HEIGHT);
        assert_eq!(sight.size_share(None), 0.0);
    }
}
