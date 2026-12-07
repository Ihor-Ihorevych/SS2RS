//! What the player's view rests on (T09-191): the health the crosshair is coloured by and the
//! marker the original puts on an enemy it may aim at.

use ss2_core::math::Vec3;
use ss2_physics::query::ColliderId;
use ss2_sim::EntityId;

use super::{Alignment, GameplayWorld};
use crate::projectile::DamageTarget;

/// The living puppet under the crosshair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimedPuppet {
    /// Which.
    pub entity: EntityId,
    /// Its health over its full health.
    pub health_ratio: f32,
    /// The original marks it: evil, vulnerable and its parameter file allows auto-aim.
    pub marked: bool,
    /// The centre of its box.
    pub centre: Vec3,
    /// The length of the box's diagonal, metres.
    pub diagonal: f32,
}

impl GameplayWorld {
    /// The living puppet whose collider is `collider`.
    #[must_use]
    pub fn aimed_puppet(&self, collider: ColliderId) -> Option<AimedPuppet> {
        let puppet = self
            .puppets
            .values()
            .find(|p| p.present() && p.collider_id() == collider)?;
        if puppet.health <= 0.0 || puppet.max_health <= 0.0 {
            return None;
        }
        let allowed = puppet
            .params_path
            .as_ref()
            .is_none_or(|p| !self.no_auto_aim.contains(p));
        let hull = puppet.hull;
        let height = hull.top - hull.bottom;
        let width = 2.0 * hull.radius;
        Some(AimedPuppet {
            entity: puppet.entity,
            health_ratio: puppet.health / puppet.max_health,
            marked: allowed && puppet.alignment == Alignment::Evil && !puppet.invulnerable,
            centre: puppet.position + Vec3::Y * (hull.bottom + hull.top) * 0.5,
            diagonal: Vec3::new(width, height, width).length(),
        })
    }
}

#[cfg(test)]
mod tests {
    use ss2_sim::{Record, RecordValue};

    use super::*;

    #[test]
    fn the_puppet_under_the_view_gives_its_health_and_only_an_evil_one_is_marked() {
        let mut world = GameplayWorld::new();
        let record = Record::new(1, "SLeggedCharacterEntity")
            .member("CEntityProperties", "4", RecordValue::Text("Foe".into()))
            .member("CEntity", "1", RecordValue::Int(1))
            .member("SPuppetEntity", "en_slHealth", RecordValue::Int(10))
            .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(40));
        let id = world.spawn_records(&[record]).entities[0].1.unwrap();
        let collider = world.puppet(id).unwrap().collider_id();
        world.puppet_mut(id).unwrap().alignment = Alignment::Evil;
        let puppet = world.puppet_mut(id).unwrap();
        (puppet.health, puppet.max_health) = (10.0, 40.0);
        let aimed = world.aimed_puppet(collider).unwrap();
        assert_eq!((aimed.entity, aimed.health_ratio), (id, 0.25));
        assert!(aimed.marked && aimed.diagonal > 0.0);
        world.puppet_mut(id).unwrap().alignment = Alignment::Good;
        assert!(!world.aimed_puppet(collider).unwrap().marked);
        world.puppet_mut(id).unwrap().alive = false;
        assert_eq!(world.aimed_puppet(collider), None);
    }
}
