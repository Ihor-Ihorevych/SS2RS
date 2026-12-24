//! The health bar over a mini-boss (T09-817): the original adds a bar entity over a puppet a script
//! marked (`macMarkAsMiniBoss`), an object in the world over the top of its body
//! (`docs/re/puppet-record-members.md` 3.3). The boss bar on the HUD is another thing and stays.

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::GameplayWorld;

/// One mini-boss's bar where it stands in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MiniBossBar {
    /// Whose.
    pub entity: EntityId,
    /// The middle of the bar.
    pub centre: Vec3,
    /// Its width, metres; the height is a tenth of it.
    pub width: f32,
    /// Seen from farther than this it is not drawn, metres.
    pub cull: f32,
    /// The health left, 0 to 1.
    pub ratio: f32,
}

impl MiniBossBar {
    /// Whether a viewer at `eye` is near enough to see it.
    #[must_use]
    pub fn in_range(&self, eye: Vec3) -> bool {
        (self.centre.distance(eye) - self.width * 0.5).max(0.0) <= self.cull
    }
}

impl GameplayWorld {
    /// The bars of the living mini-bosses that are in the world.
    #[must_use]
    pub fn mini_boss_bars(&self) -> Vec<MiniBossBar> {
        self.puppets
            .values()
            .filter(|p| p.script.mini_boss && p.present() && p.alive && p.max_health > 0.0)
            .map(|p| {
                let bar = p.body.map(|b| b.health_bar).unwrap_or_default();
                // Over the top of its body, along its own up.
                let up = p.model_transform.to_scale_rotation_translation().1 * Vec3::Y;
                MiniBossBar {
                    entity: p.entity,
                    centre: p.position + up * (p.hull.top + bar.offset),
                    width: bar.width,
                    cull: bar.cull,
                    ratio: (p.health / p.max_health).clamp(0.0, 1.0),
                }
            })
            .collect()
    }
}
