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

use super::{GameplayWorld, player_entity_id};
use crate::free_body::MaterialDamage;
use crate::projectile::{DamageHit, DamageTarget, DamageType};

/// The friction of `HardWood.mat`, the floor of `2_3_Branchester` where the walker's two ground
/// accelerations were measured in the original (T01-432, `docs/re/player-movement-constants.md`).
const MEASURED_FLOOR_FRICTION: f32 = 0.447_21;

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

    /// What the player's walk on the ground is multiplied by on the floor of material `material`
    /// (`None`: not on the ground, or nothing found under the feet), T04-146: the floor's friction
    /// over [`MEASURED_FLOOR_FRICTION`], which is the original's `floor_grip` of this floor over
    /// that of the measured one, and never more than 1: a rougher floor moves as the measured one
    /// does. 1 with no floor or in a level whose surfaces were not read.
    pub(crate) fn player_floor_grip(&self, material: Option<PhysMaterialId>) -> f32 {
        match material {
            Some(m) if !self.surfaces.is_empty() => {
                (self.surfaces.get(m).friction / MEASURED_FLOOR_FRICTION).min(1.0)
            }
            _ => 1.0,
        }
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
            if due(self.material_last.get(&entity).copied(), now, &damage) {
                self.material_last.insert(entity, now);
                hurt.push((slot, damage.amount, DamageType::Unset));
            }
        }
        let mut killed = 0;
        // Nothing on the level's floors slows or hurts a character: its floor is not looked at.
        if !self.surfaces.acts_on_puppets() {
            return (hurt, killed);
        }
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let material = ground(puppet.position);
            let speed = material.map_or(1.0, |m| self.surfaces.speed(m, false));
            // Only one that stands on its floor: not a flier and not one in the air.
            if speed != 1.0 && puppet.walks_on_ground() && !puppet.ground.is_falling() {
                self.material_slow.insert(puppet.entity, speed);
            }
            let Some(damage) = material
                .and_then(|m| self.surfaces.damage(m))
                .filter(|d| !d.players_only)
            else {
                continue;
            };
            let last = self.material_last.get(&puppet.entity).copied();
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
        (hurt, killed)
    }
}

#[cfg(test)]
#[path = "entities_material_tests.rs"]
mod tests;
