//! What the weapons that touch rather than shoot have met (the circular saw, T09-015g), kept for
//! the presentation: the original plays the event of the touched surface's material for each, an
//! effect and a sound ([`ContactKind::event`]). Presentation only: nothing in the game reads
//! these back, and the queue is bounded, so a session nobody watches does not grow.

use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, PhysMaterialId};

use crate::circular_saw::SawRayHit;
use crate::projectile::TargetId;

/// The most contacts kept; beyond it the oldest is dropped.
pub const MAX_CONTACTS: usize = 256;

/// Which weapon touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactKind {
    /// The circular saw's middle ray.
    Saw,
}

impl ContactKind {
    /// The name of the event of a material's particle and sound schemes that it plays.
    #[must_use]
    pub const fn event(self) -> &'static str {
        match self {
            Self::Saw => "ChainSaw",
        }
    }
}

/// One touch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponContact {
    /// Which weapon.
    pub kind: ContactKind,
    /// Where.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// Which way the weapon's ray ran (unit).
    pub direction: Vec3,
    /// The static level's physical material (0 for a moving collider or none known).
    pub material: PhysMaterialId,
    /// The moving collider touched; `None` for the static level.
    pub collider: Option<ColliderId>,
    /// The damageable thing touched, if it was one.
    pub target: Option<TargetId>,
}

impl WeaponContact {
    /// The contact of a saw ray.
    #[must_use]
    pub fn of_saw(hit: &SawRayHit) -> Self {
        Self {
            kind: ContactKind::Saw,
            point: hit.point,
            normal: hit.normal,
            direction: hit.direction,
            material: hit.material,
            collider: hit.collider,
            target: hit.target,
        }
    }
}

/// Add `contact` to `queue`, dropping the oldest when it is full.
pub fn push(queue: &mut Vec<WeaponContact>, contact: WeaponContact) {
    if queue.len() >= MAX_CONTACTS {
        queue.remove(0);
    }
    queue.push(contact);
}
