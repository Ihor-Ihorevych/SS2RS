//! The player's hull: what every test of "does the player touch this" sees of the player.
//!
//! **What the data says** (high, `Models/Player/SeriousSam/Mechanisms/Player.mch`, checked by
//! `tests/item_pickups.rs`): the player's mechanism is one upright capsule 1 m across standing
//! **on the feet**, 2.2 m long in the template `Default` and 1.5 m in the template `Crouch`. The
//! original's touches (items, detector areas) are contacts between that hull and the other
//! entity's, never a test of one point of the player.
//!
//! **What the code does with it** (read in the original): a puppet's model is stretched by its
//! parameter file's `pbp_fStretch` before its mechanism is made from it, and every primitive hull
//! of that mechanism is multiplied by the stretch ([`PLAYER_STRETCH`], 0.9 for the player). The
//! player that walks the levels is therefore 0.9 m across and 1.98 m tall, 1.35 m crouched, and
//! looks from 0.9 of the stored view heights. The walker
//! ([`ss2_physics::controller::WalkConfig::PROVISIONAL`]) has the same three numbers.
//!
//! Sim-safe: plain arithmetic.

use ss2_core::math::Vec3;

/// The player's stretch (`pbp_fStretch` of its parameter file, data): what the mechanism's
/// capsules and the view heights are multiplied by.
pub const PLAYER_STRETCH: f32 = 0.9;
/// How high over the feet a puppet aims to hit the player, metres (`pbp_vShootTarget`, 1.5 in the
/// data, stretched). It is the same whatever the pose: over a crouched player's hull a shot has
/// next to nothing to hit.
pub const PLAYER_SHOOT_TARGET: f32 = 1.5 * PLAYER_STRETCH;
/// How high over the feet a puppet looks to see the player, metres (`pbp_vViewTarget`, 1.95 in the
/// data, stretched). It is the same whatever the pose: ducking behind something low hides nobody.
pub const PLAYER_VIEW_TARGET: f32 = 1.95 * PLAYER_STRETCH;
/// The hull's radius, metres (0.5 in the mechanism, stretched).
pub const PLAYER_HULL_RADIUS: f32 = 0.5 * PLAYER_STRETCH;
/// The standing hull's height above the feet, metres (2.2 in the mechanism, stretched).
pub const PLAYER_HULL_HEIGHT: f32 = 2.2 * PLAYER_STRETCH;
/// The crouched hull's height above the feet, metres (1.5 in the mechanism, stretched).
pub const PLAYER_HULL_CROUCH_HEIGHT: f32 = 1.5 * PLAYER_STRETCH;

/// The player's hull this tick: an upright capsule on the feet.
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayerHull {
    /// Where the feet are (the hull's lowest point).
    pub feet: Vec3,
    /// How tall it is: [`PLAYER_HULL_HEIGHT`], or [`PLAYER_HULL_CROUCH_HEIGHT`] while crouched.
    pub height: f32,
}

impl PlayerHull {
    /// The hull of a player standing at `feet`.
    #[must_use]
    pub const fn standing(feet: Vec3) -> Self {
        Self {
            feet,
            height: PLAYER_HULL_HEIGHT,
        }
    }

    /// The hull of a player at `feet`, crouched or standing.
    #[must_use]
    pub const fn posed(feet: Vec3, crouched: bool) -> Self {
        Self {
            feet,
            height: if crouched {
                PLAYER_HULL_CROUCH_HEIGHT
            } else {
                PLAYER_HULL_HEIGHT
            },
        }
    }

    /// The two ends of the capsule's straight part, lower first: everything within
    /// [`PLAYER_HULL_RADIUS`] of the line between them is inside the hull.
    #[must_use]
    pub fn axis(&self) -> (Vec3, Vec3) {
        let low = PLAYER_HULL_RADIUS.min(self.height * 0.5);
        let high = (self.height - PLAYER_HULL_RADIUS).max(low);
        (self.feet + Vec3::Y * low, self.feet + Vec3::Y * high)
    }

    /// How far `point` is from the capsule's axis, metres.
    #[must_use]
    pub fn axis_distance(&self, point: Vec3) -> f32 {
        let (a, b) = self.axis();
        let along = b - a;
        let length = along.length_squared();
        let t = if length > 0.0 {
            ((point - a).dot(along) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (point - (a + along * t)).length()
    }

    /// Whether the hull touches a ball of `radius` round `centre`.
    #[must_use]
    pub fn touches_sphere(&self, centre: Vec3, radius: f32) -> bool {
        centre.is_finite()
            && self.feet.is_finite()
            && self.axis_distance(centre) <= PLAYER_HULL_RADIUS + radius
    }

    /// The hull's axis-aligned bounding box: its lowest and highest corner.
    #[must_use]
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let side = Vec3::new(PLAYER_HULL_RADIUS, 0.0, PLAYER_HULL_RADIUS);
        (self.feet - side, self.feet + side + Vec3::Y * self.height)
    }

    /// The three points a blast measures its distance to: the two ends and the middle of the
    /// hull's longest axis (the original's range damage; the nearest sets the damage).
    #[must_use]
    pub fn blast_points(&self) -> [Vec3; 3] {
        [
            self.feet,
            self.feet + Vec3::Y * (self.height * 0.5),
            self.feet + Vec3::Y * self.height,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hull_stands_on_the_feet_at_the_player_s_stretch() {
        let hull = PlayerHull::standing(Vec3::new(1.0, 2.0, 3.0));
        let (low, high) = hull.bounds();
        assert!((low - Vec3::new(0.55, 2.0, 2.55)).length() < 1e-6);
        assert!((high - Vec3::new(1.45, 3.98, 3.45)).length() < 1e-6);
        let (a, b) = hull.axis();
        assert!((a.y - 2.45).abs() < 1e-6 && (b.y - 3.53).abs() < 1e-6);
        assert!((PlayerHull::posed(Vec3::ZERO, true).height - 1.35).abs() < 1e-6);
    }

    #[test]
    fn a_ball_is_touched_from_the_side_from_below_the_feet_and_over_the_head() {
        let hull = PlayerHull::standing(Vec3::ZERO);
        // Beside the body: the two radii.
        assert!(hull.touches_sphere(Vec3::new(1.44, 1.0, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(1.46, 1.0, 0.0), 1.0));
        // Under the feet and over the head, by the same margin.
        assert!(hull.touches_sphere(Vec3::new(0.0, -0.99, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(0.0, -1.01, 0.0), 1.0));
        assert!(hull.touches_sphere(Vec3::new(0.0, 2.97, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(0.0, 2.99, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(f32::NAN, 0.0, 0.0), 1.0));
    }
}
