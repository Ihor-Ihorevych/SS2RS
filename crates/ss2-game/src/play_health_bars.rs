//! Which mini-boss bars the player sees (T09-817).

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::SpatialQuery as _;

use super::PlaySession;
use crate::entities::MiniBossBar;
use crate::free_body::solid_filter;

impl PlaySession {
    /// The mini-boss bars a viewer at `eye` sees: near enough, with no wall in the way (the bar is
    /// an object of the world, so the level hides it).
    #[must_use]
    pub fn mini_boss_bars(&self, eye: Vec3) -> Vec<MiniBossBar> {
        let mut bars = self.gameplay().mini_boss_bars();
        bars.retain(|bar| {
            let to = bar.centre - eye;
            bar.in_range(eye)
                && Ray::new(eye, to).is_none_or(|ray| {
                    self.physics
                        .raycast(&ray, to.length(), &solid_filter())
                        .is_none()
                })
        });
        bars
    }
}
