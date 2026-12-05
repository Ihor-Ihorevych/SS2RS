//! What the weapons that touch rather than shoot have met (the circular saw, T09-015g, and the
//! beam gun, T09-015h): the
//! original plays the event of the touched surface's material for each (`samSpawnEffectForMaterial`:
//! an effect and a sound). The effect goes to the particles with the other effects of a fight
//! ([`crate::combat_fx::CombatFx::Touch`]); the same contact is kept here for the sound.
//! Presentation only: nothing in the game reads any of it back, and the queue is bounded, so a
//! session nobody listens to does not grow.

use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, PhysMaterialId};

use crate::combat_fx::{Surface, SurfaceImpact};
use crate::entities::GameplayWorld;

/// The most contacts kept; beyond it the oldest is dropped.
pub const MAX_CONTACTS: usize = 256;

/// The material event of the circular saw.
pub const SAW_EVENT: &str = "ChainSaw";

/// The material event of the beam (the beam gun's file names it, `bwp_idHitMaterialEffect`).
pub const BEAM_EVENT: &str = "BeamHit";

/// One touch of a weapon on a surface.
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponContact {
    /// The name of the event of the surface material's schemes that it plays.
    pub event: &'static str,
    /// The surface met, where and from which way.
    pub impact: SurfaceImpact,
}

/// The surface a weapon's ray met: the static level's material, or a puppet's. `None` for any
/// other collider (a door, a mover, a prop: no material is known for them), the same rule as a
/// pellet's ([`crate::combat_fx::hitscan_impacts`]). Call it while the colliders are still those
/// the weapon saw.
#[must_use]
pub fn surface_of(
    gameplay: &GameplayWorld,
    collider: Option<ColliderId>,
    material: PhysMaterialId,
) -> Option<Surface> {
    match collider {
        None => Some(Surface::World(material)),
        Some(collider) => gameplay
            .puppet_params_of_collider(collider)
            .map(|path| Surface::Puppet(path.to_string())),
    }
}

/// What a ray met, as the weapons report it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touched {
    /// Where.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// Which way the ray ran (unit).
    pub direction: Vec3,
    /// The static level's physical material.
    pub material: PhysMaterialId,
    /// The moving collider met; `None` for the static level.
    pub collider: Option<ColliderId>,
}

/// The contact of `event` for what a ray met, if its surface is one that has a material.
#[must_use]
pub fn contact(
    gameplay: &GameplayWorld,
    event: &'static str,
    touched: Touched,
) -> Option<WeaponContact> {
    surface_of(gameplay, touched.collider, touched.material).map(|surface| WeaponContact {
        event,
        impact: SurfaceImpact {
            surface,
            point: touched.point,
            normal: touched.normal,
            direction: touched.direction,
        },
    })
}

/// Add `contact` to `queue`, dropping the oldest when it is full.
pub fn push(queue: &mut Vec<WeaponContact>, contact: WeaponContact) {
    if queue.len() >= MAX_CONTACTS {
        queue.remove(0);
    }
    queue.push(contact);
}
