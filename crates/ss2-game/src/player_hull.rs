//! The player's hull: what every test of "does the player touch this" sees of the player.
//!
//! **What the data says** (high, `Models/Player/SeriousSam/Mechanisms/Player.mch`, checked by
//! `tests/item_pickups.rs`): the player's mechanism is one upright capsule 1 m across standing
//! **on the feet**, 2.2 m long in the template `Default` and 1.5 m in the template `Crouch`. The
//! original's touches (items, detector areas) are contacts between that hull and the other
//! entity's, never a test of one point of the player.
//!
//! The walker ([`ss2_physics::controller::WalkConfig::PROVISIONAL`]) moves the player through
//! the level with the same radius and crouched height; standing it is 0.1 m shorter (its docs say
//! why).
//!
//! Sim-safe: plain arithmetic.

use ss2_core::math::Vec3;

/// The hull's radius, metres.
pub const PLAYER_HULL_RADIUS: f32 = 0.5;
/// The standing hull's height above the feet, metres.
pub const PLAYER_HULL_HEIGHT: f32 = 2.2;
/// The crouched hull's height above the feet, metres.
pub const PLAYER_HULL_CROUCH_HEIGHT: f32 = 1.5;

/// The player's hull this tick: an upright capsule on the feet.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    fn the_hull_stands_on_the_feet_and_is_a_metre_across() {
        let hull = PlayerHull::standing(Vec3::new(1.0, 2.0, 3.0));
        let (low, high) = hull.bounds();
        assert_eq!(low, Vec3::new(0.5, 2.0, 2.5));
        assert!((high - Vec3::new(1.5, 4.2, 3.5)).length() < 1e-6);
        let (a, b) = hull.axis();
        assert!((a.y - 2.5).abs() < 1e-6 && (b.y - 3.7).abs() < 1e-6);
        assert_eq!(PlayerHull::posed(Vec3::ZERO, true).height, 1.5);
    }

    #[test]
    fn a_ball_is_touched_from_the_side_from_below_the_feet_and_over_the_head() {
        let hull = PlayerHull::standing(Vec3::ZERO);
        // Beside the body: the two radii.
        assert!(hull.touches_sphere(Vec3::new(1.49, 1.0, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(1.51, 1.0, 0.0), 1.0));
        // Under the feet and over the head, by the same margin.
        assert!(hull.touches_sphere(Vec3::new(0.0, -0.99, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(0.0, -1.01, 0.0), 1.0));
        assert!(hull.touches_sphere(Vec3::new(0.0, 3.19, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(0.0, 3.21, 0.0), 1.0));
        assert!(!hull.touches_sphere(Vec3::new(f32::NAN, 0.0, 0.0), 1.0));
    }
}
