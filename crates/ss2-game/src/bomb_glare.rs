//! The white-out of the Serious Bomb (roadmap T09-015k): for `ggp_fSeriousBombGlarePeriod`
//! seconds after the bomb goes off the whole view is covered by a colour taken from the
//! gradient `ggp_grSeriousBombGlare` of `GlobalGameParameters.rsc`, read at the share of the period
//! that has passed.
//!
//! Read in the decompiled original (`CPlayerPuppetEntity::RenderOverlayFadings`,
//! `CWorldInfoEntity::OnSeriousBombExploded`) and written here as our own code. The retail
//! values: a period of 1 s, three keys, white at 0 and at 0.397 (alpha 1), white at 1 with alpha 0;
//! so the screen stays white for 0.4 s and then clears over the remaining 0.6 s.

use ss2_format_ep::ParamValue;
use ss2_format_rsc::ResourceDatabase;
use ss2_vfs::{Vfs, VfsPath};

const GLOBAL_PARAMS: &str = "Content/SeriousSam2/Databases/GlobalGameParameters.rsc";

/// How the glare looks and how long it lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriousBombGlare {
    /// `ggp_fSeriousBombGlarePeriod`, seconds; the glare is off when it is not above 0.
    pub period: f32,
    /// `ggp_grSeriousBombGlare`: `(position, 0xAARRGGBB)`, positions rising from 0 to 1.
    pub keys: Vec<(f32, u32)>,
}

impl SeriousBombGlare {
    /// What the retail file holds (the fallback when the file cannot be read).
    #[must_use]
    pub fn retail() -> Self {
        Self {
            period: 1.0,
            keys: vec![
                (0.0, 0xFFFF_FFFF),
                (0.397_058_8, 0xFFFF_FFFF),
                (1.0, 0x00FF_FFFF),
            ],
        }
    }

    /// The glare of the `GlobalGameParameters.rsc` that `vfs` serves.
    ///
    /// # Errors
    /// The file is missing, does not parse or has no usable glare members.
    pub fn read(vfs: &dyn Vfs) -> Result<Self, String> {
        let path = VfsPath::new(GLOBAL_PARAMS).map_err(|e| e.to_string())?;
        let bytes = vfs
            .read(&path)
            .map_err(|e| format!("{GLOBAL_PARAMS}: {e}"))?;
        let db = ResourceDatabase::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let period = db
            .root
            .find("ggp_fSeriousBombGlarePeriod")
            .and_then(ParamValue::as_f64)
            .ok_or("no ggp_fSeriousBombGlarePeriod")? as f32;
        let gradient = db
            .root
            .find("ggp_grSeriousBombGlare")
            .and_then(ParamValue::as_object)
            .ok_or("no ggp_grSeriousBombGlare")?;
        let list = gradient
            .get("CGradient", "2")
            .and_then(ParamValue::as_list)
            .ok_or("no keys in ggp_grSeriousBombGlare")?;
        let mut keys = Vec::new();
        for key in list {
            let key = key.as_object().ok_or("a glare key is not an object")?;
            let position = key
                .get("CColorKeyFrame", "1")
                .and_then(ParamValue::as_f64)
                .ok_or("a glare key has no position")? as f32;
            let color = key
                .get("CColorKeyFrame", "2")
                .and_then(ParamValue::as_i64)
                .ok_or("a glare key has no colour")?;
            keys.push((position, color as u32));
        }
        if keys.is_empty() {
            return Err("ggp_grSeriousBombGlare has no keys".to_owned());
        }
        Ok(Self { period, keys })
    }

    /// [`Self::read`], or [`Self::retail`] with a warning when it fails.
    #[must_use]
    pub fn read_or_retail(vfs: &dyn Vfs) -> Self {
        Self::read(vfs).unwrap_or_else(|e| {
            tracing::warn!("serious bomb glare: {e}; using the retail values");
            Self::retail()
        })
    }

    /// The colour `[r, g, b, a]` (each 0 to 1) that covers the view `age` seconds after the bomb
    /// went off; `None` before it, from the end of the period on, or when there is no period.
    #[must_use]
    pub fn color_at(&self, age: f32) -> Option<[f32; 4]> {
        if !(0.0..self.period).contains(&age) {
            return None;
        }
        let share = age / self.period;
        let channels =
            |argb: u32| [16, 8, 0, 24].map(|shift| ((argb >> shift) & 0xFF) as f32 / 255.0);
        let (&(first_at, first), rest) = self.keys.split_first()?;
        if share <= first_at {
            return Some(channels(first));
        }
        let mut before = (first_at, first);
        for &(at, color) in rest {
            if share <= at {
                let span = at - before.0;
                let t = if span > 0.0 {
                    (share - before.0) / span
                } else {
                    1.0
                };
                let (a, b) = (channels(before.1), channels(color));
                return Some([0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t));
            }
            before = (at, color);
        }
        Some(channels(before.1))
    }
}

#[cfg(test)]
#[path = "bomb_glare_tests.rs"]
mod tests;
