//! Shooting projectiles out of the air (roadmap T09-785).
//!
//! A projectile whose parameter file gives it hit points and says it is a solid thing, not magic
//! (rockets, bombs, footballs, the witches' balls, the big fireballs: 23 files of the game), wears
//! down by what the player's shots deal it and bursts where it is once nothing is left. The burst
//! is its ordinary one, with its blast.
//!
//! Projectiles are in no collision world: nothing else in the game may bump into them. So the
//! shots that can meet one are given the world *and* the projectiles (`WithMissiles`) and, next
//! to the other targets, one [`Missile`] each, which only adds up what it was dealt;
//! [`crate::projectile::ProjectileWorld::wound`] takes that back to the projectiles.
//!
//! **What reaches one here:** the player's bullets, beam and saw, the ray bullets of what the
//! player drives, and the blasts of the player's side. **Not here:** the enemies' own shots and
//! blasts. A projectile that flies into another is the projectiles' own rule (T09-786, [`crate::projectile`]). The player's auto-aim may also choose an
//! enemy's solid projectile under the view ray ([`crate::auto_aim`], T09-240). Its body is a ball as wide as the model's collision body.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{
    ColliderId, DynamicCollider, Hit, Overlap, PhysMaterialId, QueryError, QueryFilter, QueryWorld,
    Shape, SpatialQuery,
};
use ss2_physics::spatial::Layers;

use crate::projectile::{DamageHit, DamageTarget, ProjectileId, TargetId};

/// What it takes to shoot a class of projectile down; the default one cannot be.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShotDown {
    /// `gpp_slHealth` of a solid projectile; 0 for one that ignores damage.
    pub health: f32,
    /// The radius of a solid projectile's body, metres; 0 for one that is not solid (magic, or
    /// made without a parameter file).
    pub radius: f32,
    /// The hull its flight is swept as (T09-814), of a solid or a magic projectile alike.
    pub hull: FlightHull,
}

/// The hull of a projectile's mechanism, at stretch 1 (T09-814). The default is unknown: the
/// flight is then the ball of [`crate::projectile::PROBE_RADIUS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FlightHull {
    /// The radius of the ball or of the capsule, metres; 0 when unknown.
    pub radius: f32,
    /// Half the straight part of a capsule that lies across the flight, metres; 0 for a ball.
    pub half_height: f32,
    /// The length axis of that capsule, in model space (-Z is ahead).
    pub axis: Vec3,
    /// Its centre from the projectile's origin, in model space.
    pub centre: Vec3,
    /// The model's stretch at fire power 0 and 1 (`bp_fStretch`, `bp_fStretchMax`): the original
    /// makes the mechanism at it. 0 or less counts as 1.
    pub stretch: (f32, f32),
}

impl FlightHull {
    /// The hull of a projectile fired with `power` (0 to 1): its stretch applied.
    #[must_use]
    pub fn at(&self, power: f32) -> Self {
        let (zero, one) = self.stretch;
        let stretch = zero + (one - zero) * power;
        let stretch = if stretch.is_finite() && stretch > 0.0 {
            stretch
        } else {
            1.0
        };
        Self {
            radius: self.radius * stretch,
            half_height: self.half_height * stretch,
            centre: self.centre * stretch,
            stretch: (1.0, 1.0),
            ..*self
        }
    }
}

/// Keeps the ids of projectiles apart from those of entities.
const MISSILE_BIT: u64 = 1 << 63;

/// One projectile as a target of one shot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Missile {
    pub(crate) id: ProjectileId,
    pub(crate) at: Vec3,
    pub(crate) radius: f32,
    /// What it was dealt so far.
    pub(crate) dealt: f32,
}

impl DamageTarget for Missile {
    fn target_id(&self) -> TargetId {
        TargetId(MISSILE_BIT | self.id.0)
    }
    fn collider_id(&self) -> ColliderId {
        ColliderId(MISSILE_BIT | self.id.0)
    }
    fn position(&self) -> Vec3 {
        self.at
    }
    fn is_enemy_of_player(&self) -> bool {
        false
    }
    /// Never fatal to the caller: a projectile is no kill and no score.
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        self.dealt += hit.amount.max(0.0).trunc();
        false
    }
}

/// The colliders of `missiles`, for the shots that may meet them.
pub(crate) fn colliders(missiles: &[Missile]) -> impl Iterator<Item = DynamicCollider> + '_ {
    missiles.iter().map(|m| DynamicCollider {
        id: m.collider_id(),
        layers: Layers::ALL,
        shape: Shape::Sphere { radius: m.radius },
        position: m.at,
        material: PhysMaterialId(0),
    })
}

/// A world with the projectiles that can be shot down in it.
pub(crate) struct WithMissiles<'a> {
    world: &'a dyn SpatialQuery,
    missiles: QueryWorld,
}

impl<'a> WithMissiles<'a> {
    pub(crate) fn new(world: &'a dyn SpatialQuery, missiles: &[Missile]) -> Self {
        let mut own = QueryWorld::new();
        own.set_dynamic(colliders(missiles).collect());
        Self {
            world,
            missiles: own,
        }
    }
}

fn nearer(a: Option<Hit>, b: Option<Hit>) -> Option<Hit> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.distance < a.distance { b } else { a }),
        (a, b) => a.or(b),
    }
}

impl SpatialQuery for WithMissiles<'_> {
    fn raycast(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter) -> Option<Hit> {
        nearer(
            self.world.raycast(ray, max_distance, filter),
            self.missiles.raycast(ray, max_distance, filter),
        )
    }

    fn raycast_all(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter, out: &mut Vec<Hit>) {
        let from = out.len();
        self.world.raycast_all(ray, max_distance, filter, out);
        self.missiles.raycast_all(ray, max_distance, filter, out);
        out[from..].sort_by(|a, b| a.distance.total_cmp(&b.distance));
    }

    fn shapecast(
        &self,
        shape: &Shape,
        from: Vec3,
        delta: Vec3,
        filter: &QueryFilter,
    ) -> Result<Option<Hit>, QueryError> {
        Ok(nearer(
            self.world.shapecast(shape, from, delta, filter)?,
            self.missiles.shapecast(shape, from, delta, filter)?,
        ))
    }

    fn overlap(
        &self,
        shape: &Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<Overlap>,
    ) -> Result<(), QueryError> {
        self.world.overlap(shape, at, filter, out)?;
        self.missiles.overlap(shape, at, filter, out)
    }
}
