//! What the presentation layer reads of the puppets for the effects of a fight (roadmap T04-054, [`crate::combat_fx`]):
//! which exploded as they died, what a collider belongs to, and which burn. Presentation only: nothing here changes
//! the game.

use super::{EffectEvent, GameplayWorld, PuppetRuntime};
use crate::combat_fx::{BurningPuppet, DeathBurst, MAX_QUEUED};
use crate::projectile::{DamageTarget, TargetId};
use ss2_physics::query::ColliderId;
use ss2_sim::EntityId;

/// Note that `puppet` exploded as it died ([`GameplayWorld::take_death_bursts`]).
pub(super) fn note_death_burst(bursts: &mut Vec<DeathBurst>, puppet: &PuppetRuntime) {
    let Some(params_path) = puppet.params_path.clone() else {
        return;
    };
    if bursts.len() >= MAX_QUEUED {
        bursts.remove(0);
    }
    bursts.push(DeathBurst {
        entity: puppet.entity,
        params_path,
        transform: puppet.world_from_model(),
        stretch: puppet.puppet_stretch(),
    });
}

impl GameplayWorld {
    /// The puppets that exploded as they died since the last call, oldest first (presentation only; the damage of
    /// the explosion is [`Self::take_death_explosions`]').
    pub fn take_death_bursts(&mut self) -> Vec<DeathBurst> {
        std::mem::take(&mut self.death_bursts)
    }

    /// Queue a one-shot effect for the presentation ([`Self::take_effect_events`]): a weapon's
    /// (T09-015h, the beam's miss effect). Bounded like the other presentation queues, the
    /// oldest dropped, so a session nobody watches does not grow.
    pub fn queue_effect(&mut self, event: EffectEvent) {
        if self.effect_events.len() >= MAX_QUEUED {
            self.effect_events.remove(0);
        }
        self.effect_events.push(event);
    }

    /// The parameter file of the puppet whose collider is `collider`.
    #[must_use]
    pub fn puppet_params_of_collider(&self, collider: ColliderId) -> Option<&str> {
        self.puppets
            .values()
            .find(|p| DamageTarget::collider_id(*p) == collider)
            .and_then(|p| p.params_path.as_deref())
    }

    /// The entity of the puppet `target`.
    #[must_use]
    pub fn puppet_of_target(&self, target: TargetId) -> Option<EntityId> {
        self.puppets
            .values()
            .find(|p| DamageTarget::target_id(*p) == target)
            .map(|p| p.entity)
    }

    /// The living puppets among `burning` (each with its number of flames).
    #[must_use]
    pub fn burning_puppets(
        &self,
        burning: impl Iterator<Item = (TargetId, usize)>,
    ) -> Vec<BurningPuppet> {
        burning
            .filter_map(|(target, flames)| {
                let puppet = self
                    .puppets
                    .values()
                    .find(|p| p.present() && DamageTarget::target_id(*p) == target)?;
                Some(BurningPuppet {
                    entity: puppet.entity,
                    params_path: puppet.params_path.clone(),
                    transform: puppet.world_from_model(),
                    stretch: puppet.puppet_stretch(),
                    flames,
                })
            })
            .collect()
    }
}
