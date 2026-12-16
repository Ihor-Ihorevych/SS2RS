//! What a ride the player drives runs into takes its kick (T09-238: the rolling ball of
//! `1_4_approachingcity` hurt nobody). A child of `entities`.
//!
//! **What the original does** (`CPuppetEntity::OnHullTouched`, read in the decompiled game code):
//! whenever the hull of a kicker (`ka_bIsKicker`) touches another body, the share of its declared
//! nominal speed that goes along the contact's normal is the kick's speed ratio. Under
//! `ka_fMinKickVelocityRatio` nothing happens; from there the damage is drawn between
//! `ka_slMinKickDamage` and `ka_slMaxKickDamage`, rising with the ratio up to
//! `ka_fMaxKickVelocityRatio` ([`Kick::damage_at`]). A character is kicked when exactly one of the
//! two is evil, or always with `ka_bKickAllPuppets`, at most once in `ka_fMinKickPeriod`; anything
//! else (a prop, a breakable model) at most once in `ka_fMinKickPeriodNonPuppets`, its damage
//! times `ka_fEnvDamageMultiplier`. The kicked body is thrown off by `ka_fKickImpulse`, swung out
//! by `ka_fLaunchAngleH` and raised by `ka_fLaunchAngleV` ([`Kick::push`]). The damage is of the
//! kicking kind. The rolling ball's declared nominal speed is `rbpp_fMaxLinearVelocity`; a ridden
//! dinosaur's is its record's running speed.
//!
//! **Here** a driven ride kicks what is within [`REACH`] of its hull: the characters by their
//! capsule, the props and the breakable scenery by their nearest blast point. Its side is its
//! driver's, the player's: it kicks the evil characters (all of them with `ka_bKickAllPuppets`),
//! never its own riders. With `ka_bAllowTrampling` it also kicks a character it lands on. A character that lives through the kick and walks is thrown on the arc
//! of a launched spawnee (`GameplayWorld::launch_puppet`).
//!
//! **Stand-ins, labelled:** the touch is measured to the capsule and the blast points, not to the
//! collision shapes; the speed is the ride's speed before or after its step, whichever runs more
//! into the thing (the walker the ride moves as stops at a body, which the original's physics
//! would have pushed); trampling (T09-244) counts a character whose head is no higher than half a
//! metre over the ride's underside as under it, and kicks it by the speed of the fall; the
//! impulse becomes a speed by the factor of the melee blows, not by the victim's mass.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use std::collections::BTreeSet;

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::{Alignment, GameplayWorld};
use crate::enemy_bullets::PlayerBody;
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};

/// A touch counts when the gap between the ride's hull and the thing is no more than this,
/// metres: the walker the ride moves as stops a little short of a body.
pub const REACH: f32 = 0.2;

/// What one driven ride's kicks did this tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RideKicks {
    /// The characters the kicks killed, for the kill score.
    pub killed: Vec<TargetId>,
    /// How many things were kicked.
    pub kicked: usize,
}

impl GameplayWorld {
    /// The kicks of `ride`, which the player drives at `velocities` (its speed before and after
    /// this tick's step) and whose declared nominal speed is `nominal`; `dealer` is who the
    /// damage is credited to (module docs).
    pub fn kick_from_ride(
        &mut self,
        ride: EntityId,
        velocities: [Vec3; 2],
        nominal: f32,
        dealer: TargetId,
    ) -> RideKicks {
        let mut out = RideKicks::default();
        let Some(kicker) = self.puppets.get(&ride).filter(|p| p.present()) else {
            return out;
        };
        let Some(kick) = kicker.body.and_then(|b| b.kick) else {
            return out;
        };
        if nominal <= 0.0 || !nominal.is_finite() {
            return out;
        }
        let hull = kicker.hull;
        let centre = kicker.position + Vec3::Y * ((hull.bottom + hull.top) * 0.5);
        let forward = super::puppet_forward(kicker);
        let ready = kicker.vigour.kick_ready();
        let ready_other = kicker.vigour.kick_ready_other();
        let ride_target = kicker.target_id();
        // The share of the nominal speed that runs into a thing `out` of the centre.
        let ratio = |out: Vec3| {
            velocities
                .iter()
                .map(|v| out.dot(Vec3::new(v.x, 0.0, v.z)) / nominal)
                .fold(f32::MIN, f32::max)
        };
        // The speed of its fall over the nominal speed (T09-244): what a kicker that allows
        // trampling lands on a thing under it with.
        let fall = velocities
            .iter()
            .map(|v| -v.y / nominal)
            .fold(f32::MIN, f32::max);
        // The lowest point of the ride's hull.
        let underside = kicker.position.y + hull.bottom;
        // The way from the centre to `at`, level; `None` straight over or under.
        let away = |at: Vec3| Vec3::new(at.x - centre.x, 0.0, at.z - centre.z).try_normalize();
        let riders: BTreeSet<EntityId> = self.riders_of(ride).into_iter().collect();
        let mut characters = BTreeSet::new();
        let mut victim = None;
        for puppet in self.puppets.values().filter(|p| p.present()) {
            characters.insert(puppet.target_id());
            if !ready
                || victim.is_some()
                || puppet.entity == ride
                || riders.contains(&puppet.entity)
                || !(kick.kick_all || puppet.alignment == Alignment::Evil)
            {
                continue;
            }
            let body = PlayerBody {
                feet: puppet.position + Vec3::Y * puppet.hull.bottom,
                radius: puppet.hull.radius,
                height: puppet.hull.top - puppet.hull.bottom,
            };
            if body.distance_to(centre) - hull.radius > REACH {
                continue;
            }
            // A thing under the ride is kicked by the speed of the fall too (trampling); its
            // body reaches no higher than half a metre over the ride's underside.
            let beneath = kick.trampling && puppet.position.y + puppet.hull.top <= underside + 0.5;
            let side = away(puppet.position);
            let Some(out) = side.or_else(|| beneath.then_some(forward)) else {
                continue;
            };
            let mut ratio = side.map_or(f32::MIN, ratio);
            if beneath {
                ratio = ratio.max(fall);
            }
            if kick.kicks_at(ratio) {
                victim = Some((puppet.entity, out, kick.damage_at(ratio)));
            }
        }
        if let Some((id, way, amount)) = victim
            && amount > 0.0
            && let Some(puppet) = self.puppets.get_mut(&id)
        {
            // Stand-in: a puppet is thrown as a body of the mass the melee blows use.
            let mass = crate::damage::KNOCKBACK_METRES_PER_IMPULSE.recip();
            let push = kick.push(way, forward, mass);
            let died = puppet.receive_damage(DamageHit {
                amount,
                damage_type: DamageType::Kicking,
                dealer,
                direction: way,
                point: centre + way * hull.radius,
            });
            out.kicked += 1;
            if died {
                out.killed.push(puppet.target_id());
            } else {
                self.launch_puppet(id, push, false);
            }
            if let Some(kicker) = self.puppets.get_mut(&ride) {
                kicker.vigour.kicked(kick.period);
            }
        }
        if !ready_other {
            return out;
        }
        let mut struck = false;
        for target in self.damage_targets_mut() {
            let id = target.target_id();
            if struck || id == ride_target || characters.contains(&id) {
                continue;
            }
            let Some(near) = target
                .blast_points_at(centre)
                .into_iter()
                .min_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)))
            else {
                continue;
            };
            if near.distance(centre) - hull.radius > REACH {
                continue;
            }
            let Some(direction) = away(near) else {
                continue;
            };
            let ratio = ratio(direction);
            if !kick.kicks_at(ratio) {
                continue;
            }
            let amount = kick.damage_at(ratio) * kick.env_multiplier;
            if amount <= 0.0 {
                continue;
            }
            target.receive_damage(DamageHit {
                amount,
                damage_type: DamageType::Kicking,
                dealer,
                direction,
                point: near,
            });
            out.kicked += 1;
            struck = true;
        }
        if struck && let Some(kicker) = self.puppets.get_mut(&ride) {
            kicker.vigour.kicked_other(kick.period_non_puppets);
        }
        out
    }
}

#[cfg(test)]
#[path = "entities_ride_kicks_tests.rs"]
mod tests;
