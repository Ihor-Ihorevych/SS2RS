//! The touch damage of physical materials (roadmap T09-056, `docs/re/puppet-damage.md` section
//! 6.2, `ApplyMaterialDamage`). A child of `entities`.
//!
//! Once a step, whoever stands on a material that carries damage (`lava` 50 a second,
//! `swampdeadly` 5 every half second) takes it, once a material period per entity, the first time
//! at once. The blow is directed down (the negated floor normal) and has no dealer. A material
//! with the players-only flag hurts only the players. **Stand-ins**: the original's damage type
//! for it was not traced, so the blow is [`DamageType::Unset`] (a fresh record's own); the
//! contact is "the ground under the feet", a ray down from the feet, where the original reads
//! the material of the hull contact it touched last step.
//!
//! The same material also scales the speed of what stands on it (`sm_fMovementSpeedMultiplier`,
//! [`crate::free_body::MaterialSpeed`]): a player's walk ([`GameplayWorld::player_floor_speed`])
//! and, for a material that is not for players only, a puppet's (noted here, read by the next
//! step's movement).

use ss2_core::math::Vec3;
use ss2_physics::query::PhysMaterialId;
use ss2_sim::EntityId;

use super::{GameplayWorld, player_entity_id};
use crate::free_body::MaterialDamage;
use crate::projectile::{DamageHit, DamageTarget, DamageType};

/// Whether a clock stamped `last` (none: never) lets `damage` tick at `now`.
fn due(last: Option<f64>, now: f64, damage: &MaterialDamage) -> bool {
    last.is_none_or(|l| now - l >= f64::from(damage.period) - 1e-6)
}

impl GameplayWorld {
    /// The factor the floor of material `material` (`None`: not on the ground) puts on a player's
    /// speed (`GetCurrentVelocityMultiplier`).
    pub(crate) fn player_floor_speed(&self, material: Option<PhysMaterialId>) -> f32 {
        material.map_or(1.0, |m| self.surfaces.speed(m, true))
    }

    /// Run the touch damage of materials for `dt` seconds. `players` are the seats and their
    /// feet; `ground` answers the material under a point. The puppets are hurt here (the caller
    /// settles the dead); what each player took comes back with its slot, with how many puppets
    /// died.
    pub fn step_material_damage(
        &mut self,
        players: &[(u32, Vec3)],
        dt: f32,
        ground: &dyn Fn(Vec3) -> Option<PhysMaterialId>,
    ) -> (Vec<(u32, f32, DamageType)>, usize) {
        let mut hurt = Vec::new();
        let mut touched: Vec<EntityId> = Vec::new();
        self.material_slow.clear();
        if self.surfaces.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return (hurt, 0);
        }
        self.material_clock += f64::from(dt);
        let now = self.material_clock;
        for &(slot, feet) in players {
            let entity = player_entity_id(slot);
            let Some(damage) = ground(feet).and_then(|m| self.surfaces.damage(m)) else {
                continue;
            };
            touched.push(entity);
            if due(self.material_last.get(&entity).copied(), now, &damage) {
                self.material_last.insert(entity, now);
                hurt.push((slot, damage.amount, DamageType::Unset));
            }
        }
        let mut killed = 0;
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let material = ground(puppet.position);
            let speed = material.map_or(1.0, |m| self.surfaces.speed(m, false));
            if speed != 1.0 {
                self.material_slow.insert(puppet.entity, speed);
            }
            let Some(damage) = material
                .and_then(|m| self.surfaces.damage(m))
                .filter(|d| !d.players_only)
            else {
                continue;
            };
            let last = self.material_last.get(&puppet.entity).copied();
            touched.push(puppet.entity);
            if !due(last, now, &damage) {
                continue;
            }
            self.material_last.insert(puppet.entity, now);
            let hit = DamageHit {
                impulse: None,
                amount: damage.amount,
                damage_type: DamageType::Unset,
                dealer: puppet.target_id(),
                direction: Vec3::NEG_Y,
                point: puppet.position,
            };
            killed += usize::from(puppet.receive_damage(hit));
        }
        // An entity off the material forgets its clock (it ticks at once on its next touch).
        self.material_last.retain(|id, _| touched.contains(id));
        (hurt, killed)
    }
}

#[cfg(test)]
#[path = "entities_material_tests.rs"]
mod tests;
