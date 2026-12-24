//! A body that lies and is shot (T09-303): the corpse of a puppet whose death record explodes, but
//! that did not burst as it died (the damage it had taken was under its threshold). The original's
//! puppet entity lives on after its death, and `OnReceiveDamage` keeps adding the damage of every
//! hit to the damage taken; the hit that brings it to the threshold bursts the body, exactly as
//! if it had died of it (`docs/re/puppet-record-members.md` section 5.1).
//!
//! Here the corpse is a [`CorpseBody`] on the [`Corpse`]: the hit volumes the puppet had when it
//! died (a collider for shots and blasts, [`GameplayWorld::colliders`]), the death record, and the
//! damage so far. A hit that completes the threshold marks it; [`GameplayWorld::burst_corpses`]
//! then removes the body and leaves the same burst and blast an exploding death does.
//!
//! The tools it still holds that its files say are thrown when the owner dies fly off with the
//! burst (T09-309).
//!
//! **Pose:** the body lies where its death clip put it, so the volumes are one flat box along the
//! ground, from the feet the way the killing hit pushed it (the way it falls; its facing without a
//! push), as long as the puppet stood tall and as thick as its hull is wide. A shot at head or
//! chest height of a standing figure passes over the body and reaches what stands behind it.
//! **Stand-in:** the box is the axis-aligned box round that segment, not the clip's own bones.

use super::queries;
use super::{Corpse, GameplayWorld, KILL_ACCUMULATED_DAMAGE, PuppetExplosion};
use super::{PuppetRuntime, puppet_forward};
use crate::combat_fx::{DeathBurst, MAX_QUEUED};
use crate::enemy_attacks::DeathExplosion;
use crate::hull::Hull;
use crate::projectile::{DamageHit, DamageTarget, TargetId};
use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
use ss2_sim::EntityId;

/// What a corpse that can still burst keeps of its puppet.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct CorpseBody {
    pub(super) entity: EntityId,
    pub(super) target_id: TargetId,
    pub(super) collider_id: ColliderId,
    /// The puppet's hit volumes at its death, in the world.
    pub(super) volumes: Vec<(Vec3, Shape)>,
    pub(super) death: DeathExplosion,
    /// The damage taken so far that counts towards the threshold.
    pub(super) accumulated: i32,
    /// A hit has taken the body past the threshold: it bursts at the next look.
    pub(super) burst: bool,
}

impl CorpseBody {
    /// Add a hit of `amount` of `damage_type`; whether the body now bursts.
    fn add(&mut self, amount: f32, damage_type: crate::projectile::DamageType) -> bool {
        if self.burst {
            return false;
        }
        if amount > 0.0 && self.death.counts(damage_type) {
            self.accumulated = if amount >= queries::INSTAKILL_DAMAGE {
                KILL_ACCUMULATED_DAMAGE
            } else {
                self.accumulated.saturating_add(amount as i32)
            };
        }
        self.burst = amount > 0.0 && self.accumulated >= self.death.threshold;
        self.burst
    }
}

impl DamageTarget for Corpse {
    fn target_id(&self) -> TargetId {
        self.body.as_ref().map_or(TargetId(0), |b| b.target_id)
    }

    fn collider_id(&self) -> ColliderId {
        self.body.as_ref().map_or(ColliderId(0), |b| b.collider_id)
    }

    fn position(&self) -> Vec3 {
        self.position
    }

    fn aim_point(&self) -> Vec3 {
        self.position + Vec3::Y * self.sink_depth
    }

    fn blast_points(&self) -> [Vec3; 3] {
        [
            self.position,
            self.position + Vec3::Y * self.sink_depth,
            self.position + Vec3::Y * (self.sink_depth * 2.0),
        ]
    }

    fn is_enemy_of_player(&self) -> bool {
        false
    }

    /// Never fatal (it is dead already): the hit only counts towards the burst.
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        if let Some(body) = &mut self.body {
            body.add(hit.amount, hit.damage_type);
        }
        false
    }
}

/// The hit volume of a body lying on the ground: `hull` is its standing hull at its stretch,
/// `feet` where it stood and `fall` the way it falls (horizontal; need not be a unit vector).
pub(super) fn lying_volumes(feet: Vec3, hull: &Hull, fall: Vec3) -> Vec<(Vec3, Shape)> {
    let tall = (hull.top - hull.bottom).max(0.0);
    let length = tall.max(hull.radius * 2.0);
    // As thick as the body is wide, but never more than it was tall.
    let half_thick = hull.radius.min(tall * 0.5).max(0.05);
    let along = Vec3::new(fall.x, 0.0, fall.z)
        .try_normalize()
        .unwrap_or(Vec3::NEG_Z);
    let centre = feet + along * (length * 0.5) + Vec3::Y * (hull.bottom.max(0.0) + half_thick);
    let reach = |axis: f32| axis.abs() * length * 0.5 + hull.radius;
    vec![(
        centre,
        Shape::Box {
            half_extents: Vec3::new(reach(along.x), half_thick, reach(along.z)),
        },
    )]
}

/// The volumes of the corpse the dying puppet `p` leaves ([`lying_volumes`]).
pub(super) fn corpse_volumes(p: &PuppetRuntime) -> Vec<(Vec3, Shape)> {
    let push = Vec3::new(p.death_push.x, 0.0, p.death_push.z);
    let fall = if push.length() > 1e-3 {
        push
    } else {
        puppet_forward(p)
    };
    lying_volumes(p.position, &p.hull, fall)
}

impl Corpse {
    /// Whether a hit can still burst it.
    pub(super) fn can_burst(&self) -> bool {
        self.body.as_ref().is_some_and(|b| !b.burst)
    }
}

impl GameplayWorld {
    /// The colliders of the corpses that can still burst.
    pub(super) fn corpse_colliders(&self) -> impl Iterator<Item = DynamicCollider> + '_ {
        self.corpses
            .iter()
            .filter_map(|c| c.body.as_ref().filter(|b| !b.burst))
            .flat_map(|b| {
                b.volumes.iter().map(|&(position, shape)| DynamicCollider {
                    id: b.collider_id,
                    layers: crate::hull::PUPPET_LAYER,
                    shape,
                    position,
                    material: PhysMaterialId::default(),
                })
            })
    }

    /// Burst the corpses a hit took past their threshold: the body goes, and its burst and blast
    /// are those of an exploding death ([`Self::take_death_bursts`], [`Self::take_death_explosions`]).
    pub(super) fn burst_corpses(&mut self) {
        if !self
            .corpses
            .iter()
            .any(|c| c.body.as_ref().is_some_and(|b| b.burst))
        {
            return;
        }
        let (burst, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.corpses)
            .into_iter()
            .partition(|c| c.body.as_ref().is_some_and(|b| b.burst));
        self.corpses = kept;
        for corpse in burst {
            let Some(body) = corpse.body.as_ref() else {
                continue;
            };
            // T09-829: the pieces take the speed the body has as it bursts.
            if self.death_velocities.len() >= MAX_QUEUED {
                self.death_velocities.pop_front();
            }
            let velocity = corpse.fall.as_ref().map_or(Vec3::ZERO, |f| f.velocity());
            self.death_velocities.push_back((body.entity, velocity));
            if let Some(params_path) = corpse.params_path.clone() {
                if self.death_bursts.len() >= MAX_QUEUED {
                    self.death_bursts.remove(0);
                }
                self.death_bursts.push(DeathBurst {
                    entity: body.entity,
                    params_path,
                    transform: corpse.world_from_model(),
                    stretch: corpse.stretch,
                    impulse: body.death.impulse,
                    up_ratio: body.death.up_ratio,
                    hotspot: body.death.hotspot,
                    falloff: body.death.falloff,
                });
            }
            // The tools it still holds fly off, as from a body that bursts as it dies.
            self.tools_on_corpse_burst(
                body.entity,
                (
                    corpse.world_from_model(),
                    corpse.params_path.clone(),
                    corpse.stretch,
                ),
            );
            self.pending_explosions.push(PuppetExplosion {
                entity: body.entity,
                dealer: body.target_id,
                collider: body.collider_id,
                position: corpse.position,
                explosion: body.death,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hull() -> Hull {
        Hull {
            radius: 0.4,
            bottom: 0.0,
            top: 1.8,
            reach: 0.4,
        }
    }

    #[test]
    fn a_lying_body_is_flat_and_reaches_the_way_it_fell() {
        let feet = Vec3::new(10.0, 2.0, -5.0);
        let [(centre, Shape::Box { half_extents })] = lying_volumes(feet, &hull(), Vec3::X)[..]
        else {
            panic!("one box");
        };
        // Low: nothing of it above the thickness of the body, so a shot at head height passes.
        assert!(centre.y + half_extents.y <= feet.y + 0.81);
        // Along +x, from the feet to the height it stood.
        assert!((centre.x - half_extents.x - (feet.x - 0.4)).abs() < 1e-4);
        assert!((centre.x + half_extents.x - (feet.x + 1.8 + 0.4)).abs() < 1e-4);
        assert!((half_extents.z - 0.4).abs() < 1e-4);
    }

    #[test]
    fn without_a_fall_direction_it_still_lies_down() {
        let [(_, Shape::Box { half_extents })] = lying_volumes(Vec3::ZERO, &hull(), Vec3::ZERO)[..]
        else {
            panic!("one box");
        };
        assert!(half_extents.y < 0.5);
    }
}
