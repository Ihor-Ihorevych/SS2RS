//! The world markers of the navigation beacons and mission objectives (T09-092,
//! `docs/re/secrets-objectives-beacons.md` sections 3.3 and 4): what the Use key, the original's "show way points"
//! key, brings up on the HUD.

use ss2_core::math::Vec3;

/// How long the markers stay at full strength after the Use key, seconds (`ggp_fBeaconAndObjStayTime`).
const STAY: f32 = 4.0;
/// How long they then take to go, seconds (`ggp_fBeaconAndObjFadeOutTime`).
const FADE_OUT: f32 = 3.0;
/// Nearer than this to the camera a marker is not shown, metres (`ggp_fBeaconAndObjFadeOutHotSpot`).
const HIDDEN_WITHIN: f32 = 20.0;
/// From this distance it is at full strength (`ggp_fBeaconAndObjFadeOutFallOff`).
const FULL_FROM: f32 = 40.0;

/// What a marker stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WayMarkerKind {
    /// The beacon the level's script made current.
    Beacon,
    /// An open mission objective that the level shows on the scanner.
    Objective,
}

/// One place to mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WayMarker {
    /// Where it is in the world.
    pub position: Vec3,
    /// What it is.
    pub kind: WayMarkerKind,
}

/// The markers' strength, 0 to 1, `since_use` seconds after the Use key was pressed.
#[must_use]
pub fn use_strength(since_use: f32) -> f32 {
    if since_use < STAY {
        1.0
    } else {
        ((STAY + FADE_OUT - since_use) / FADE_OUT).clamp(0.0, 1.0)
    }
}

/// The strength of a marker `distance` metres from the camera, 0 to 1.
#[must_use]
pub fn distance_strength(distance: f32) -> f32 {
    ((distance - HIDDEN_WITHIN) / (FULL_FROM - HIDDEN_WITHIN)).clamp(0.0, 1.0)
}

/// The once a second pulse of the marker's picture, 0 to 1, `since_use` seconds after the Use key.
#[must_use]
pub fn pulse(since_use: f32) -> f32 {
    ((since_use * std::f32::consts::TAU).sin() + 1.0) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_markers_stay_four_seconds_and_fade_over_three() {
        assert_eq!(use_strength(0.0), 1.0);
        assert_eq!(use_strength(3.9), 1.0);
        assert!((use_strength(5.5) - 0.5).abs() < 1.0e-6);
        assert_eq!(use_strength(7.0), 0.0);
        assert_eq!(use_strength(f32::INFINITY), 0.0);
    }

    #[test]
    fn a_near_marker_is_hidden_and_a_far_one_full() {
        assert_eq!(distance_strength(20.0), 0.0);
        assert!((distance_strength(30.0) - 0.5).abs() < 1.0e-6);
        assert_eq!(distance_strength(200.0), 1.0);
    }
}
