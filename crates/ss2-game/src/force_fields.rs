//! Force fields, the wind and updraught volumes (roadmap T09-346; `docs/re/wld-physics.md`,
//! `CForceFieldHull`).
//!
//! A `CForceFieldEntity` (38 in 7 retail worlds: `1_2_approachingvillage` has 2, `1_1_jungle`
//! none) owns a box-shaped hull with four numbers: a force in newtons (2,000 to 100,000), a
//! speed (20 to 500 m/s), a direction in the field's own frame and a drag (0.5 or 0.85 per
//! second). Whatever dynamic body has its own hull touching the box, each physics step:
//!
//! * is pushed along the direction by `(1 - ratio) * force` newtons, where `ratio` is the part
//!   of the speed it has already reached along the direction (its velocity along the direction
//!   over the field's speed, held between 0 and 1): a body at rest is pushed with the full force,
//!   one that has reached the speed is not pushed any more, and one that moves against the field
//!   is pushed with the full force and no more;
//! * loses speed to drag: its velocity is multiplied by `exp(-drag * step)` (never more than
//!   1);
//! * and its spin is multiplied by 0.99.
//!
//! Which bodies (T09-380). The 38 fields' own category is the empty one (all 38 checked in the
//! worlds, not `detector`), which the characters collide with and which has no pair of its own
//! that excludes props: the player, the free props (as their own bodies, over their mass) and
//! the puppets in the air are pushed. A walking puppet is not swept along, as the player is not:
//! the river's 20 m/s^2 is under the walker's ground friction (57) and acceleration (47), and
//! the original drives its legs with a motor stronger than the push. **Stand-ins**: items,
//! grenades, debris and corpses are not pushed (their pairing with the empty category is not
//! read), and a puppet lifted off the floor by an updraught is not started on a flight.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::{Mat4, Quat, Vec3};

use crate::triggers::{AreaShape, TriggerArea};

/// The factor a body's spin keeps each step it is in a field.
pub const SPIN_KEPT: f32 = 0.99;

/// One force field.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ForceField {
    /// The box's lowest corner, in the field's own frame.
    pub lo: Vec3,
    /// The box's highest corner.
    pub hi: Vec3,
    /// The force at rest, newtons.
    pub force: f32,
    /// The speed along the direction at which the push has faded out, m/s.
    pub speed: f32,
    /// The direction in the field's own frame, with its stored length.
    pub direction: Vec3,
    /// The drag, per second (0.5 or 0.85 in the data).
    pub drag: f32,
}

impl Default for ForceField {
    fn default() -> Self {
        Self {
            lo: Vec3::ZERO,
            hi: Vec3::ZERO,
            force: 0.0,
            speed: 1.0,
            direction: Vec3::Y,
            drag: 0.0,
        }
    }
}

impl ForceField {
    /// The field's volume as a trigger area, for a field standing at `placement` (model to
    /// world); `None` for a box with no volume.
    #[must_use]
    pub fn area(&self, placement: Mat4) -> Option<TriggerArea> {
        let half = (self.hi - self.lo) * 0.5;
        if !(half.is_finite() && half.cmpgt(Vec3::ZERO).all()) {
            return None;
        }
        let (_, rotation, _) = placement.to_scale_rotation_translation();
        let rotation = if rotation.is_finite() {
            rotation.normalize()
        } else {
            Quat::IDENTITY
        };
        let centre = placement.transform_point3((self.lo + self.hi) * 0.5);
        let mut area = TriggerArea::new(centre, half.length());
        area.shape = AreaShape::Box {
            half_extents: half,
            rotation,
        };
        Some(area)
    }

    /// The push's unit direction in the world for a field turned by `placement`; `None` when the
    /// stored direction has no length.
    #[must_use]
    pub fn world_direction(&self, placement: Mat4) -> Option<Vec3> {
        placement
            .transform_vector3(self.direction.try_normalize()?)
            .try_normalize()
    }

    /// The force (newtons) on a body that moves at `velocity` when the field pushes along the
    /// world direction `direction` (module docs).
    #[must_use]
    pub fn push(&self, direction: Vec3, velocity: Vec3) -> Vec3 {
        let ratio = if self.speed > 0.0 {
            (velocity.dot(direction) / self.speed).clamp(0.0, 1.0)
        } else {
            1.0
        };
        direction * ((1.0 - ratio) * self.force)
    }

    /// What is left of a velocity after `dt` seconds in the field.
    #[must_use]
    pub fn drag_factor(&self, dt: f32) -> f32 {
        (-self.drag * dt).exp().clamp(0.0, 1.0)
    }

    /// The velocity of a body of `mass` kilograms that moved at `velocity` after `dt` seconds in
    /// the field that pushes along the world `direction`: the push's acceleration, then the drag.
    #[must_use]
    pub fn step_velocity(&self, direction: Vec3, velocity: Vec3, mass: f32, dt: f32) -> Vec3 {
        let pushed = velocity + self.push(direction, velocity) * (dt / mass.max(1.0e-3));
        pushed * self.drag_factor(dt)
    }
}

#[cfg(test)]
#[path = "force_fields_tests.rs"]
mod tests;
