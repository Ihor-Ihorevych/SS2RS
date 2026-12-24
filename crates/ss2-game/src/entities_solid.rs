//! The characters as the walking player meets them ([`crate::solid_bodies`], T09-205): who is
//! solid, with what shapes, and the shoving of the light ones.

use ss2_core::math::{Vec2, Vec3};
use ss2_physics::query::{Shape, SpatialQuery};
use ss2_sim::EntityId;

use super::{BarrierBody, GameplayWorld, KnockOutState, PuppetRuntime, place_puppet};
use crate::solid_bodies::{HEAVY_MASS, PLAYER_MASS, Part, Solid, WIDEST_PART, push_share};

/// Bodies further than this from the player, past their own reach, are not looked at, metres.
const NEAR: f32 = 20.0;
/// The braking of a puppet whose movement record is not read (**stand-in**: the Kleer's).
const STAND_IN_DECELERATION: f32 = 40.0;

impl GameplayWorld {
    /// The characters in the way of a player at `feet`: every living, shown one with hulls that
    /// is not knocked down and not a ride he sits in, whatever it is.
    #[must_use]
    pub fn player_solids(&self, feet: Vec3) -> Vec<Solid> {
        self.puppets
            .values()
            .filter(|p| p.present() && !p.solids.is_empty())
            .filter(|p| !self.ridden_by_player(p.entity))
            .filter(|p| !matches!(p.ko, KnockOutState::Down { .. }))
            .filter(|p| {
                let reach = NEAR + p.hull.reach;
                (p.position - feet).length_squared() < reach * reach
            })
            .filter_map(solid_of)
            .collect()
    }

    /// Shove puppet `id` by `by` in a step of `dt` seconds: only as far as the level, the barrier
    /// fields and the floor let it. Returns how far it went.
    pub fn shove_puppet<S: SpatialQuery>(
        &mut self,
        physics: &S,
        id: u64,
        by: Vec3,
        dt: f32,
    ) -> Vec3 {
        // T08-071 part 8: a replica shoves only a body whose pose its predicted step guessed (carried
        // past the newest snapshot). A pose that came from a snapshot is the host's already shoved one
        // (the host's walker limits against the shifted body too); shoving it again on top of that
        // moved the body a shove's length away every tick of a contact.
        if self.replica_mode && !self.replica_shovable.contains(&EntityId::from_u64(id)) {
            return Vec3::ZERO;
        }
        let barriers = self.barrier_set();
        let owned = self.owned_part_ids();
        let env = crate::ground::GroundEnv {
            physics,
            nav: self.nav.as_ref(),
            gravity: self.gravity,
            platforms: self.has_mover_parts(),
            doors: &[],
            owned: &owned,
        };
        let Some(puppet) = self.puppets.get_mut(&EntityId::from_u64(id)) else {
            return Vec3::ZERO;
        };
        if !puppet.walks_on_ground() || puppet.ground.is_falling() {
            return Vec3::ZERO;
        }
        let from = puppet.position;
        let hull = puppet.hull;
        let mut to = from + Vec3::new(by.x, 0.0, by.z);
        if !barriers.is_empty() {
            let body = BarrierBody::puppet_sized(
                self.barriers.mode_of(puppet.entity),
                hull.radius,
                hull.top,
            );
            to = barriers.constrain(from, to, &body);
        }
        let limits = puppet.nav.settings.ground_limits(puppet.motion.as_ref());
        let walls = crate::ground::Walls {
            hull: &hull,
            statics: true,
        };
        let landed = puppet
            .ground
            .resolve_with(&env, &limits, Some(walls), from, to, dt);
        place_puppet(&mut self.model, puppet, landed, 0.0);
        puppet.position - from
    }
}

/// `puppet` as an obstacle; `None` when none of its parts is one.
pub(crate) fn solid_of(puppet: &PuppetRuntime) -> Option<Solid> {
    let parts: Vec<Part> = puppet
        .upright_volumes()
        .into_iter()
        .filter_map(|(centre, shape)| part_of(centre, shape))
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mass = puppet.mass.unwrap_or(PLAYER_MASS);
    let deceleration = puppet
        .motion
        .as_ref()
        .and_then(|m| m.environment(puppet.medium()))
        .map_or(STAND_IN_DECELERATION, |e| e.deceleration);
    // Only what walks can be shoved; a flier, a turret or a boss on its path stays.
    let share = if puppet.walks_on_ground() && !puppet.script.boss && !puppet.ground.is_falling() {
        push_share(mass, deceleration)
    } else {
        0.0
    };
    Some(Solid {
        id: puppet.entity.to_u64(),
        parts,
        share,
        heavy: puppet.script.boss || mass >= HEAVY_MASS,
    })
}

fn part_of(centre: Vec3, shape: Shape) -> Option<Part> {
    let (half, radius, half_height) = match shape {
        Shape::Sphere { radius } => (Vec2::ZERO, radius, 0.0),
        Shape::Capsule {
            half_height,
            radius,
        } => (Vec2::ZERO, radius, half_height),
        Shape::Box { half_extents } => (
            Vec2::new(half_extents.x, half_extents.z),
            0.0,
            half_extents.y,
        ),
        // Not made by `upright_volumes`.
        Shape::TurnedBox { .. } | Shape::Cylinder { .. } | Shape::TurnedCapsule { .. } => {
            return None;
        }
    };
    (half.max_element() + radius <= WIDEST_PART).then_some(Part {
        centre,
        half,
        radius,
        half_height,
    })
}

#[cfg(test)]
#[path = "entities_solid_tests.rs"]
mod tests;
