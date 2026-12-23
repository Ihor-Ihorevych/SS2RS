//! What the player's view rests on (T09-191): the health the crosshair is coloured by and the
//! marker the original puts on an enemy it may aim at.

use ss2_core::math::Vec3;
use ss2_physics::query::ColliderId;
use ss2_sim::EntityId;

use super::{Alignment, GameplayWorld, PuppetRuntime};
use crate::auto_aim::Candidate;
use crate::projectile::{DamageTarget, TargetId};

/// The living puppet under the crosshair; [`crate::play::PlaySession::auto_aimed`] gives a
/// projectile the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimedPuppet {
    /// Which (for a projectile: the puppet that fired it).
    pub entity: EntityId,
    /// Its health over its full health.
    pub health_ratio: f32,
    /// The original marks it: evil, vulnerable and its parameter file allows auto-aim.
    pub marked: bool,
    /// The centre of its box.
    pub centre: Vec3,
    /// The length of the box's diagonal, metres.
    pub diagonal: f32,
    /// The point a shot is bent to when it is auto-aimed
    /// ([`PuppetRuntime::shoot_target`]).
    pub shoot_point: Vec3,
}

impl GameplayWorld {
    /// The living puppet whose collider is `collider`.
    #[must_use]
    pub fn aimed_puppet(&self, collider: ColliderId) -> Option<AimedPuppet> {
        let puppet = self
            .puppets
            .values()
            .find(|p| p.present() && p.collider_id() == collider)?;
        self.aimed(puppet)
    }

    /// `puppet` as the player's view sees it: its health, and whether the original may aim at it
    /// (`IsAutoAimable`: evil, vulnerable and its parameter file allows it). `None` for one
    /// without health.
    fn aimed(&self, puppet: &PuppetRuntime) -> Option<AimedPuppet> {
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
            shoot_point: puppet.shoot_target(),
        })
    }

    /// The puppets the player's auto-aim may choose from (T09-236): present, alive and marked
    /// ([`AimedPuppet::marked`]). The box of one is [`PuppetRuntime::auto_aim_box`], grown by the
    /// caller's margin; its key is the collider the line-of-sight test must find first.
    #[must_use]
    pub fn auto_aim_candidates(&self) -> Vec<Candidate<(EntityId, ColliderId)>> {
        self.puppets
            .values()
            .filter(|p| p.present())
            .filter(|p| self.aimed(p).is_some_and(|a| a.marked))
            .map(|p| {
                let (origin, rotation, min, max) = p.auto_aim_box();
                Candidate {
                    key: (p.entity, p.collider_id()),
                    point: p.shoot_target(),
                    origin,
                    rotation,
                    min,
                    max,
                }
            })
            .collect()
    }

    /// The evil puppet, dead or alive but still in the level, that shoots as `owner`: whose
    /// projectiles the player's auto-aim may choose (T09-240, `IsAimable`).
    #[must_use]
    pub fn evil_shooter(&self, owner: TargetId) -> Option<EntityId> {
        self.puppets
            .values()
            .find(|p| p.present() && p.target_id == owner && p.alignment == Alignment::Evil)
            .map(|p| p.entity)
    }

    /// The living puppet `entity` as the player's view sees it ([`Self::aimed_puppet`]).
    #[must_use]
    pub fn aimed_entity(&self, entity: EntityId) -> Option<AimedPuppet> {
        self.puppets
            .get(&entity)
            .filter(|p| p.present())
            .and_then(|p| self.aimed(p))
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
