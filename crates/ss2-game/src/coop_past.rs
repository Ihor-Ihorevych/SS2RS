//! Where the bodies were at a past tick of the host (T08-042, T08-144): what a guest's shot is judged against.

use ss2_physics::query::DynamicCollider;

use crate::entities::{GameplayWorld, StandsOn};

/// The characters and the things lying about, of one tick. The doors and the lifts are not among them: a guest's machine
/// shows those where they will be when the host plays its input, which is where the host has them when it judges the
/// shot, and a body that stands on one is drawn on it there (T08-197).
#[derive(Debug, Default)]
pub struct Past {
    bodies: Vec<DynamicCollider>,
    standing: Vec<StandsOn>,
}

impl Past {
    /// Of the colliders of the `bodies`, and of which of them stand on something that moves.
    pub(crate) const fn new(bodies: Vec<DynamicCollider>, standing: Vec<StandsOn>) -> Self {
        Self { bodies, standing }
    }

    /// Where they were.
    #[cfg(test)]
    pub(crate) fn bodies(&self) -> &[DynamicCollider] {
        &self.bodies
    }

    /// Where a guest saw them: who stood on a lift or a door has gone with it since.
    pub(crate) fn seen(&self, world: &GameplayWorld) -> Vec<DynamicCollider> {
        let mut seen = self.bodies.clone();
        for body in &self.standing {
            let by = world.carried_since(body);
            if by != ss2_core::math::Vec3::ZERO {
                let its = seen.iter_mut().filter(|c| c.id == body.collider());
                its.for_each(|c| c.position += by);
            }
        }
        seen
    }
}
