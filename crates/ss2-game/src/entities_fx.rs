//! What the presentation layer reads of the puppets for the effects of a fight (roadmap T04-054, [`crate::combat_fx`]):
//! which exploded as they died, what a collider belongs to, and which burn. And what a model that broke leaves behind
//! (T09-160): the note of it for the presentation and the damage around it.

use super::target_of;
use super::{EffectEvent, GameplayWorld, PuppetExplosion, PuppetRuntime};
use crate::combat_fx::{BurningPuppet, CorpseSink, DeathBurst, MAX_QUEUED, Surface};
use crate::debris::ModelBreak;
use crate::enemy_attacks::DeathExplosion;
use crate::projectile::{DamageTarget, TargetId};
use crate::props::RangeDamage;
use crate::puppet_tools::ToolCreator;
use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, PhysMaterialId};
use ss2_sim::EntityId;
use std::collections::BTreeSet;

/// Note that `puppet` exploded as it died ([`GameplayWorld::take_death_bursts`]).
pub(super) fn note_death_burst(bursts: &mut Vec<DeathBurst>, puppet: &PuppetRuntime) {
    let Some(params_path) = puppet.model_params().map(str::to_owned) else {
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
        impulse: puppet.death.map_or(0.0, |d| d.impulse),
        up_ratio: puppet.death.map_or(0.0, |d| d.up_ratio),
        hotspot: puppet.death.map_or(0.0, |d| d.hotspot),
        falloff: puppet.death.map_or(0.0, |d| d.falloff),
    });
}

/// The disappear effect's size over the diagonal of the body's box (`StartCorpseSinkingEffect`).
const SINK_EFFECT_PER_DIAGONAL: f32 = 4.0 / 13.0;

/// Note the corpses whose sinking starts within the `dt` seconds about to pass.
pub(super) fn note_corpse_sinks(sinks: &mut Vec<CorpseSink>, corpses: &[super::Corpse], dt: f32) {
    for c in corpses {
        let start = c.sink_seconds + c.sink_delay;
        if c.effect && c.remaining > start && c.remaining - dt <= start {
            if sinks.len() >= MAX_QUEUED {
                sinks.remove(0);
            }
            sinks.push(CorpseSink {
                position: c.position,
                size: c
                    .effect_size
                    .unwrap_or(c.diagonal * SINK_EFFECT_PER_DIAGONAL),
            });
        }
    }
}

/// The models this level can put in the air besides the projectiles' bodies (T09-282), for the
/// presentation to load before the first of each is seen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlyingModels {
    /// Models that can break: their destruction configurations name the pieces.
    pub breaking: BTreeSet<String>,
    /// The tools that fly off the characters as pieces.
    pub pieces: BTreeSet<String>,
    /// The items that tools drop, and those that lie in the level or that its spawners make.
    pub items: BTreeSet<String>,
    /// The models a broken prop shows in place of itself (its next phase), so that a break does not read one.
    pub substitutes: BTreeSet<String>,
    /// The models of the props the level has or its spawners make (T03-109).
    pub props: BTreeSet<String>,
}

impl GameplayWorld {
    /// What can fly in this level, from the props, the breakable scenery and the characters' tools
    /// read so far (all of them once the session has resolved the level's data).
    #[must_use]
    pub fn flying_models(&self) -> FlyingModels {
        let mut out = FlyingModels {
            items: self.item_model_paths(),
            ..FlyingModels::default()
        };
        out.breaking.extend(
            self.prop_models
                .iter()
                // A model stored in the world has no file to read its pieces from.
                .filter(|(path, _)| !path.starts_with('\n'))
                .filter(|(_, d)| d.as_ref().is_some_and(|d| d.breakable))
                .map(|(path, _)| path.clone()),
        );
        // A model stored in the world has no file.
        let filed = self.prop_models.keys().filter(|p| !p.starts_with('\n'));
        out.props.extend(filed.cloned());
        out.substitutes
            .extend(
                self.prop_models
                    .values()
                    .filter_map(|d| match &d.as_ref()?.substitute {
                        crate::props::Substitute::Model(path) => Some(path.clone()),
                        _ => None,
                    }),
            );
        out.breaking.extend(
            self.scenery
                .roster
                .values()
                .flat_map(|s| &s.setup.phases)
                .filter(|p| p.breaks)
                .map(|p| p.model.clone()),
        );
        for spec in self.tools.specs.values() {
            match &spec.creator {
                ToolCreator::Debris { .. } => out.pieces.extend(spec.model.clone()),
                ToolCreator::Item { model, .. } => out.items.extend(model.clone()),
                ToolCreator::Projectile | ToolCreator::None => {}
            }
        }
        out
    }

    /// A model of the entity `entity` broke: note it for the presentation ([`Self::take_model_breaks`]) and, when
    /// its data has range damage, leave an explosion for the session ([`Self::take_death_explosions`]).
    pub(super) fn note_model_break(
        &mut self,
        entity: EntityId,
        collider: ColliderId,
        broke: ModelBreak,
        range: Option<RangeDamage>,
    ) {
        // A co-op client deals no damage, so nothing would ever take the blast off the queue.
        if let Some(r) = range
            && !self.replica_mode
        {
            self.pending_explosions.push(PuppetExplosion {
                entity,
                // The dealer is never hurt by its own blast: the model's later phase stands.
                dealer: TargetId(entity.to_u64() + 1),
                by_thing: true,
                collider,
                position: broke.position,
                explosion: DeathExplosion {
                    threshold: 0,
                    ignore_bullets: false,
                    damage: r.damage,
                    falloff: r.falloff.max(r.hot_spot),
                    hotspot: r.hot_spot,
                    impulse: r.impulse,
                    up_ratio: r.up_ratio,
                },
            });
        }
        if self.model_breaks.len() >= MAX_QUEUED {
            self.model_breaks.remove(0);
        }
        self.model_breaks.push(broke);
    }

    /// A piece of debris broke (T09-201, `ExplodeAndDie`): its model's destruction configuration plays where it
    /// lay, its particles and debris through [`Self::take_model_breaks`] and its sounds as a
    /// [`crate::world_sounds::WorldSound::Broke`]. Presentation only.
    pub fn note_debris_break(&mut self, broke: ModelBreak) {
        self.sounds.push(crate::world_sounds::WorldSound::Broke {
            model: broke.model.clone(),
            position: broke.position,
        });
        self.model_breaks.push(broke);
    }

    /// The models that broke since the last call, oldest first (presentation only).
    pub fn take_model_breaks(&mut self) -> Vec<ModelBreak> {
        std::mem::take(&mut self.model_breaks)
    }

    /// The puppets that exploded as they died since the last call, oldest first (presentation only; the damage of
    /// the explosion is [`Self::take_death_explosions`]').
    pub fn take_death_bursts(&mut self) -> Vec<DeathBurst> {
        std::mem::take(&mut self.death_bursts)
    }

    /// How fast the puppet `entity` that exploded as it died was moving (T09-829: what flies from it moves on);
    /// zero for one not known.
    #[must_use]
    pub fn death_velocity(&self, entity: EntityId) -> Vec3 {
        self.death_velocities
            .iter()
            .rev()
            .find(|(id, _)| *id == entity)
            .map_or(Vec3::ZERO, |(_, velocity)| *velocity)
    }

    /// Remember how fast `entity` moved as it exploded ([`Self::death_velocity`]).
    pub(crate) fn note_death_velocity(&mut self, entity: EntityId, velocity: Vec3) {
        if self.death_velocities.len() >= MAX_QUEUED {
            self.death_velocities.pop_front();
        }
        self.death_velocities.push_back((entity, velocity));
    }

    /// The corpses that started to sink since the last call, for the presentation.
    pub fn take_corpse_sinks(&mut self) -> Vec<CorpseSink> {
        std::mem::take(&mut self.corpse_sinks)
    }

    /// Queue a one-shot effect for the presentation ([`Self::take_effect_events`]): a weapon's
    /// (T09-015h, the beam's miss effect). Bounded like the other presentation queues, the
    /// oldest dropped, so a session nobody watches does not grow.
    /// `seat` is the player whose own machine shows it by itself, `None` when no client does (T08-093).
    pub fn queue_effect(&mut self, event: EffectEvent, seat: Option<u8>) {
        if let Some(tap) = &mut self.tap_effects
            && tap.len() < MAX_QUEUED
        {
            tap.push((event.clone(), seat));
        }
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
            .and_then(|p| p.model_params())
    }

    /// The model file of the prop, door or mover part whose collider is `collider`; `None` for
    /// any other collider.
    #[must_use]
    pub fn model_of_collider(&self, collider: ColliderId) -> Option<&str> {
        if let Some(prop) = self
            .props
            .values()
            .find(|p| DamageTarget::collider_id(*p) == collider)
        {
            return prop.model_path.as_deref();
        }
        if let Some((_, placement)) = self
            .door_placements
            .iter()
            .find(|(id, _)| id.to_u64() == collider.0)
        {
            return placement.model_path.as_deref();
        }
        self.mover_part_model(collider)
    }

    /// Every model [`Self::model_of_collider`] can name as the level stands, once: a loading screen reads what a hit on
    /// each sounds and looks like (T03-109).
    #[must_use]
    pub fn surface_models(&self) -> BTreeSet<String> {
        let props = self.props.values().filter_map(|p| p.model_path.as_deref());
        let doors = self.door_placements.values();
        let doors = doors.filter_map(|d| d.model_path.as_deref());
        let all = props.chain(doors).chain(self.mover_part_models());
        all.map(str::to_owned).collect()
    }

    /// What a hit on `collider` (`None`: the static level, whose triangle has the physical material
    /// `material`) meets: the level's material, a puppet's, or the model of a prop, a door or a
    /// mover's part. `None` for a collider with no surface known (T07-009).
    #[must_use]
    pub fn surface_of_collider(
        &self,
        collider: Option<ColliderId>,
        material: PhysMaterialId,
    ) -> Option<Surface> {
        let Some(collider) = collider else {
            return Some(Surface::World(material));
        };
        if let Some(path) = self.puppet_params_of_collider(collider) {
            return Some(Surface::Puppet(path.to_string()));
        }
        self.model_of_collider(collider)
            .map(|model| Surface::Model(model.to_string()))
    }

    /// The entity of the puppet `target`.
    #[must_use]
    pub fn puppet_of_target(&self, target: TargetId) -> Option<EntityId> {
        self.puppets
            .values()
            .find(|p| DamageTarget::target_id(*p) == target)
            .map(|p| p.entity)
    }

    /// Where the living puppet `target` stands and whether it can be set on fire by `dealer`
    /// (T09-015l: the flamer's `OnHullTouched` asks the puppet `ReceivesDamageFrom` first, so a
    /// character on the shooter's side, such as a Simba, does not burn). `None` for no such
    /// living puppet.
    #[must_use]
    pub fn burn_facts(&self, target: TargetId, dealer: TargetId) -> Option<(Vec3, bool)> {
        let puppet = self
            .puppets
            .values()
            .find(|p| p.present() && DamageTarget::target_id(*p) == target)?;
        Some((puppet.position, puppet.takes_damage_from(dealer)))
    }

    /// How far into water the living puppet `target` stands, 0 to 1 (T09-015l, the flame entity
    /// puts itself out above 0.3): `0` when dry or when there is no such puppet.
    #[must_use]
    pub fn target_wading(&self, target: TargetId) -> f32 {
        self.puppet_of_target(target)
            .and_then(|entity| self.puppet_wading(entity))
            .map_or(0.0, |w| w.ratio)
    }

    /// What the bodies that lie in the level were as targets when they lived.
    #[must_use]
    pub(crate) fn body_targets(&self) -> std::collections::BTreeSet<TargetId> {
        self.corpses().map(|c| target_of(c.entity)).collect()
    }

    /// The fire on the body that `entity` left (T09-942); `None` when it left none.
    pub(super) fn burning_body(&self, entity: EntityId, flames: usize) -> Option<BurningPuppet> {
        let body = self.corpses().find(|c| c.entity == entity)?;
        Some(BurningPuppet {
            entity,
            params_path: body.params_path.clone(),
            transform: body.world_from_model(),
            stretch: body.stretch,
            flames,
        })
    }

    /// The puppets among `burning` (each with its number of flames), and the bodies of the dead.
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
                    .find(|p| p.present() && DamageTarget::target_id(*p) == target);
                let Some(puppet) = puppet else {
                    let body = self.corpses().find(|c| target_of(c.entity) == target)?;
                    return self.burning_body(body.entity, flames);
                };
                Some(BurningPuppet {
                    entity: puppet.entity,
                    params_path: puppet.model_params().map(str::to_owned),
                    transform: puppet.world_from_model(),
                    stretch: puppet.puppet_stretch(),
                    flames,
                })
            })
            .collect()
    }
}
