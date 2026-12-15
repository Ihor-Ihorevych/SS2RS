//! The sniper rifle's zoom (roadmap T09-015, `CSniperWeaponEntity`, `docs/re/weapon-view.md`
//! section 6, `docs/re/hitscan-shot.md` section 2.5).
//!
//! The alternative-fire button toggles the zoom: the first press turns it on, the next turns it
//! off, and putting the weapon down turns it off too. While it is on, the main view's field of
//! view is multiplied by `lerp(1 / min factor, 1 / max factor, r)` with
//! `r = clamp(time zoomed / full zooming time, 0, 1)`: 0.5 at the press, 0.25 after 0.8 s in
//! single player (2x to 4x), and 0.5 to 1/6 over 1.0 s in deathmatch (2x to 6x). A shot fired
//! while zoomed does the sniper file's zoomed damage (300 in single player, 150 in deathmatch)
//! instead of its plain damage (75, 25): [`SniperZoom::damage_scale`] is the factor between them.
//!
//! **Numbers** come from the sniper's weapon file: `swp_fMinZoomFactor`, `swp_fMaxZoomFactor`,
//! `swp_fFullZoomingTime`, `swp_slBulletDamage` and `swp_slBulletDamageInZoomMode`
//! ([`load_zoom_params`]).
//!
//! **Presentation** (T09-015m): [`SniperZoom::zoom_factor`] is the number the scope writes,
//! [`SniperZoom::progress`] the share of the ramp, and [`SniperZoom::at_full_zoom`] the moment the
//! original starts the zoom sound (the ramp within 0.01 of its end); `ss2-ui`'s `hud::scope`
//! draws the overlay and `ss2-app` plays the sound. The first-person view is forced while zoomed by
//! [`crate::play::PlaySession::renders_in_third_person`] (T09-222). The caller hides the weapon
//! model and the crosshair while [`SniperZoom::is_zoomed`].
//!
//! Sim-safe: a plain value type that advances by the `dt` it is given.

use ss2_format_ep::{EntityParams, ParamValue};
use ss2_vfs::Vfs;

use crate::weapon_data::weapon_params_path;

/// The sniper's `WeaponIndex`.
pub const SNIPER: u16 = 13;

const CLASS: &str = "SSniperWeaponParams";

/// The sniper file's zoom members.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomParams {
    /// `swp_fMinZoomFactor`: the zoom when the button is pressed (2 in the retail files).
    pub min_factor: f32,
    /// `swp_fMaxZoomFactor`: the zoom once fully zoomed (4 single player, 6 deathmatch).
    pub max_factor: f32,
    /// `swp_fFullZoomingTime`: seconds from the first to the last (0.8, deathmatch 1.0).
    pub full_zooming_time: f32,
    /// `swp_slBulletDamage`: one bullet's damage unzoomed.
    pub damage: f32,
    /// `swp_slBulletDamageInZoomMode`: one bullet's damage while zoomed.
    pub zoom_damage: f32,
}

/// Read the zoom members of the sniper's file (single player, or `deathmatch`).
///
/// # Errors
/// The file cannot be read or parsed, or a zoom member is missing.
pub fn load_zoom_params(vfs: &dyn Vfs, deathmatch: bool) -> Result<ZoomParams, String> {
    let path = weapon_params_path(SNIPER, deathmatch).ok_or("the sniper has no parameter file")?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    let num = |name: &str| -> Result<f32, String> {
        params
            .root
            .get(CLASS, name)
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .ok_or_else(|| format!("{}: no {name}", path.as_str()))
    };
    Ok(ZoomParams {
        min_factor: num("swp_fMinZoomFactor")?,
        max_factor: num("swp_fMaxZoomFactor")?,
        full_zooming_time: num("swp_fFullZoomingTime")?,
        damage: num("swp_slBulletDamage")?,
        zoom_damage: num("swp_slBulletDamageInZoomMode")?,
    })
}

/// The zoom state of the player's sniper rifle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SniperZoom {
    params: ZoomParams,
    zoomed: bool,
    elapsed: f32,
}

impl SniperZoom {
    /// Zoomed out, with `params`.
    #[must_use]
    pub fn new(params: ZoomParams) -> Self {
        Self {
            params,
            zoomed: false,
            elapsed: 0.0,
        }
    }

    /// The alternative-fire button: zoom in when out, out when in. Returns whether the zoom is
    /// now on.
    pub fn toggle(&mut self) -> bool {
        if self.zoomed {
            self.deactivate();
        } else {
            self.zoomed = true;
            self.elapsed = 0.0;
        }
        self.zoomed
    }

    /// Zoom out (the weapon was put down, or the button was pressed again).
    pub fn deactivate(&mut self) {
        self.zoomed = false;
        self.elapsed = 0.0;
    }

    /// Whether the zoom is on.
    #[must_use]
    pub fn is_zoomed(&self) -> bool {
        self.zoomed
    }

    /// Advance the zoom ramp by `dt` seconds (ignored unless zoomed; a bad `dt` changes nothing).
    pub fn step(&mut self, dt: f32) {
        if self.zoomed && dt.is_finite() && dt > 0.0 {
            self.elapsed += dt;
        }
    }

    /// The main view's field-of-view multiplier: 1 when zoomed out, otherwise
    /// `lerp(1 / min factor, 1 / max factor, r)`.
    #[must_use]
    pub fn fov_multiplier(&self) -> f32 {
        if !self.zoomed {
            return 1.0;
        }
        let p = &self.params;
        let r = if p.full_zooming_time > 0.0 {
            (self.elapsed / p.full_zooming_time).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let (near, far) = (1.0 / p.min_factor, 1.0 / p.max_factor);
        near + (far - near) * r
    }

    /// The share of the ramp done, 0 to 1 (0 when zoomed out).
    #[must_use]
    pub fn progress(&self) -> f32 {
        if !self.zoomed {
            return 0.0;
        }
        let time = self.params.full_zooming_time;
        if time > 0.0 {
            (self.elapsed / time).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// The magnification the scope's readout shows: 1 over the field-of-view multiplier (2 at the
    /// press, 4 fully zoomed in single player, 6 in deathmatch).
    #[must_use]
    pub fn zoom_factor(&self) -> f32 {
        1.0 / self.fov_multiplier().max(f32::EPSILON)
    }

    /// The zoom is on and has run to its end (within 0.01 of it, as the original tests): the
    /// original starts the zoom sound on the step this turns true and stops it when it turns
    /// false.
    #[must_use]
    pub fn at_full_zoom(&self) -> bool {
        self.zoomed && (self.progress() - 1.0).abs() < 0.01
    }

    /// What to multiply the sniper's bullet damage by right now: the zoomed damage over the plain
    /// damage while zoomed (4 in single player, 6 in deathmatch), otherwise 1.
    #[must_use]
    pub fn damage_scale(&self) -> f32 {
        if self.zoomed && self.params.damage > 0.0 {
            self.params.zoom_damage / self.params.damage
        } else {
            1.0
        }
    }
}

#[cfg(test)]
#[path = "sniper_zoom_tests.rs"]
mod tests;
