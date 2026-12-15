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
//! **Stand-in:** the volumes are those of the puppet's standing pose, not of the pose it lies in.

use super::queries;
use super::{Corpse, GameplayWorld, KILL_ACCUMULATED_DAMAGE, PuppetExplosion};
use crate::combat_fx::{DeathBurst, MAX_QUEUED};
use crate::enemy_attacks::DeathExplosion;
use crate::projectile::{DamageHit, DamageTarget, TargetId};
use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
use ss2_sim::EntityId;

/// What a corpse that can still burst keeps of its puppet.
#[derive(Clone, Debug, PartialEq)]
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
