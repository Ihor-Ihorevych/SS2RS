//! Static models that break and take damage (T09-020b: the flowers and cages of the second boss
//! arena; the behaviour of the original's `CStaticModelEntity`, `docs/re/destruction.md` and the
//! decompiled game code). Only the placements the scene sets apart from the baked level have
//! one: those a mover carries and those a script names ([`crate::entities::macro_hidden_serials`]).
//! The others take no damage yet (T09-163).
//!
//! A model's destruction is a chain of **phases**. A phase with custom data has health and takes
//! damage by the prop rule ([`crate::props`]); a phase without it breaks only when a script says
//! so (`macDestroyOnePhase`). A break puts the next model there, or removes the entity when the
//! configuration names none, and raises `Destroyed`.
//!
//! * `ReportDamage` arms one `Damaged` event; `GetLastDamage` is the amount of the last hit as it
//!   came in (before any multiplier) and `GetLastDamager` who dealt it.
//! * `macDisableKickingDamage` and `macDisableNonKickingDamage` ignore those hits altogether.
//! * `IsDestroyed`: the entity is gone, or stands as the last model of its chain.
//!
//! **Not done**: no destruction effects (debris, particles, sound), no cascading to what is
//! attached (so `macDisableKickedDestructionCascading` is accepted and changes nothing).

use ss2_core::math::Vec3;
use ss2_physics::query::ColliderId;
use ss2_render_api::Aabb;
use ss2_sim::EntityId;

use super::{GameplayWorld, player_entity_id};
use crate::macros::{ActionOutcome, MacroValue};
use crate::play::PLAYER_TARGET;
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::props::{self, Accumulator, Custom};

/// Collider ids of static models start here, apart from the entity ids and the mover parts'.
const STATIC_COLLIDER_BASE: u64 = (1 << 62) | (1 << 61);

/// What a break does to a phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Then {
    /// The model cannot break.
    #[default]
    Nothing,
    /// The next phase's model stands in its place.
    Replace,
    /// Nothing is left.
    Vanish,
}

#[derive(Clone, Debug, Default)]
struct StaticPhase {
    custom: Option<Custom>,
    then: Then,
    /// The world box of the model, for hits and blasts.
    bounds: Option<Aabb>,
}

/// One breakable static model.
#[derive(Clone, Debug)]
pub struct StaticRuntime {
    /// The static model entity.
    pub entity: EntityId,
    phases: Vec<StaticPhase>,
    phase: usize,
    gone: bool,
    accumulator: Accumulator,
    /// `ReportDamage`: the next hit raises `Damaged`.
    report: bool,
    damaged_pending: bool,
    pending_break: Option<bool>,
    last_damage: f32,
    last_damager: Option<TargetId>,
    no_kick: bool,
    only_kick: bool,
}

impl StaticRuntime {
    fn new(entity: EntityId) -> Self {
        Self {
            entity,
            phases: vec![StaticPhase::default()],
            phase: 0,
            gone: false,
            accumulator: Accumulator::FRESH,
            report: false,
            damaged_pending: false,
            pending_break: None,
            last_damage: 0.0,
            last_damager: None,
            no_kick: false,
            only_kick: false,
        }
    }

    /// Which phase of its chain stands there now, from 0.
    #[must_use]
    pub fn phase(&self) -> usize {
        self.phase
    }

    /// `IsDestroyed`: gone, or the last model of the chain (module docs).
    #[must_use]
    pub fn is_destroyed(&self) -> bool {
        self.gone || (self.phase > 0 && self.phases[self.phase].then == Then::Nothing)
    }

    /// The box of the model standing there, if the scene gave one.
    #[must_use]
    pub fn bounds(&self) -> Option<Aabb> {
        self.phases[self.phase].bounds
    }

    /// One phase, or the whole chain; whether anything broke.
    fn break_phase(&mut self, every_phase: bool) -> bool {
        let mut broke = false;
        while !self.gone {
            match self.phases[self.phase].then {
                Then::Nothing => break,
                Then::Replace => self.phase += 1,
                Then::Vanish => self.gone = true,
            }
            broke = true;
            self.accumulator = Accumulator::FRESH;
            if !every_phase {
                break;
            }
        }
        broke
    }
}

impl DamageTarget for StaticRuntime {
    fn target_id(&self) -> TargetId {
        TargetId(self.entity.to_u64() + 1)
    }

    fn collider_id(&self) -> ColliderId {
        static_collider(self.entity)
    }

    fn position(&self) -> Vec3 {
        self.bounds().map_or(Vec3::ZERO, |b| b.center())
    }

    fn blast_distance(&self, centre: Vec3) -> f32 {
        self.bounds().map_or(f32::INFINITY, |b| {
            centre.clamp(b.min, b.max).distance(centre)
        })
    }

    fn is_enemy_of_player(&self) -> bool {
        false
    }

    fn stops_beam(&self) -> bool {
        true
    }

    /// A static model is never a kill.
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        let kicking = hit.damage_type == DamageType::Kicking;
        if self.gone || (kicking && self.no_kick) || (!kicking && self.only_kick) {
            return false;
        }
        self.last_damage = hit.amount;
        self.last_damager = Some(hit.dealer);
        if self.report {
            self.report = false;
            self.damaged_pending = true;
        }
        let Some(custom) = &self.phases[self.phase].custom else {
            return false;
        };
        let applied = props::applied_damage(
            hit.amount,
            hit.damage_type,
            custom.body_type,
            hit.dealer == PLAYER_TARGET,
        );
        if self.accumulator.receive(applied, custom.health) {
            let every = props::breaks_every_phase(hit.damage_type);
            self.pending_break = Some(self.pending_break.unwrap_or(false) || every);
        }
        false
    }
}

/// The collider of a breakable static model's boxes.
pub(super) fn static_collider(entity: EntityId) -> ColliderId {
    ColliderId(STATIC_COLLIDER_BASE.wrapping_add(entity.to_u64()))
}

impl GameplayWorld {
    /// The breakable static model `id`.
    #[must_use]
    pub fn static_model(&self, id: EntityId) -> Option<&StaticRuntime> {
        self.statics.get(&id)
    }

    /// Every breakable static model of the level.
    pub fn static_models(&self) -> impl Iterator<Item = &StaticRuntime> + '_ {
        self.statics.values()
    }

    /// The breakable static model of serial `serial`, made when it is not there yet.
    fn static_of_serial(&mut self, serial: u32) -> Option<&mut StaticRuntime> {
        let id = *self.flow.static_serial.get(&serial)?;
        Some(
            self.statics
                .entry(id)
                .or_insert_with(|| StaticRuntime::new(id)),
        )
    }

    /// Say that destroying the static model of serial `serial` (`CEntity.1`) leaves nothing: the
    /// last model of its chain has a destruction configuration with no substitute model.
    pub fn set_static_break_vanishes(&mut self, serial: u32) {
        if let Some(s) = self.static_of_serial(serial)
            && let Some(last) = s.phases.last_mut()
        {
            last.then = Then::Vanish;
        }
    }

    /// Say that destroying the static model of serial `serial` puts another model in its place:
    /// movable placement `substitute` of the scene (see [`Self::register_mover_parts`], which
    /// has to come first), not drawn and not collided with until then. A second call adds the
    /// phase after that one.
    pub fn set_static_break_replaces(&mut self, serial: u32, substitute: usize) {
        let Some(&id) = self.flow.static_serial.get(&serial) else {
            return;
        };
        let next = self.statics.get(&id).map_or(1, |s| s.phases.len());
        if !self.mover_parts.set_phase(substitute, next) {
            return;
        }
        let s = self
            .statics
            .entry(id)
            .or_insert_with(|| StaticRuntime::new(id));
        if let Some(last) = s.phases.last_mut() {
            last.then = Then::Replace;
        }
        s.phases.push(StaticPhase::default());
    }

    /// The health of phase `phase` (0: the placed model) of the static model of serial `serial`,
    /// and the world box of its model there.
    pub fn set_static_phase(
        &mut self,
        serial: u32,
        phase: usize,
        custom: Option<Custom>,
        bounds: Option<Aabb>,
    ) {
        if let Some(p) = self
            .static_of_serial(serial)
            .and_then(|s| s.phases.get_mut(phase))
        {
            p.custom = custom;
            p.bounds = bounds;
        }
    }

    /// Make every break a hit asked for.
    pub(super) fn process_static_breaks(&mut self) {
        let mut broken = Vec::new();
        for (&id, s) in &mut self.statics {
            if let Some(every) = s.pending_break.take()
                && s.break_phase(every)
            {
                broken.push((id, s.gone));
            }
        }
        for (id, gone) in broken {
            self.static_broke(id, gone);
        }
    }

    fn static_broke(&mut self, id: EntityId, gone: bool) {
        if gone {
            self.flow.hidden.insert(id);
        }
        self.raise_spawner_event("Destroyed", id);
    }

    /// `macDestroyOnePhase` on breakable static models; whether anything broke.
    pub(super) fn destroy_static_phase(&mut self, id: EntityId, every_phase: bool) {
        if let Some(s) = self.statics.get_mut(&id)
            && s.break_phase(every_phase)
        {
            let gone = s.gone;
            self.static_broke(id, gone);
        }
    }

    pub(super) fn tick_statics(&mut self, dt: f32) {
        for s in self.statics.values_mut() {
            s.accumulator.tick(dt);
        }
    }

    /// The `Damaged` events armed hits owe.
    pub(super) fn take_static_damaged(&mut self) -> Vec<EntityId> {
        self.statics
            .values_mut()
            .filter_map(|s| std::mem::take(&mut s.damaged_pending).then_some(s.entity))
            .collect()
    }

    /// `ReportDamage` on a breakable static model.
    pub(super) fn arm_static_report(&mut self, id: EntityId) -> bool {
        self.statics.get_mut(&id).map(|s| s.report = true).is_some()
    }

    /// The scripts' switches for what hurts a static model; `None` for any other action.
    pub(super) fn static_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(
            name,
            "macDisableKickingDamage"
                | "macDisableNonKickingDamage"
                | "macDisableKickedDestructionCascading"
        ) || !targets.iter().all(|&t| self.is_static_model(t))
        {
            return None;
        }
        let on = args.first().is_none_or(MacroValue::truthy);
        for id in targets {
            if let Some(s) = self.statics.get_mut(id) {
                match name {
                    "macDisableKickingDamage" => s.no_kick = on,
                    "macDisableNonKickingDamage" => s.only_kick = on,
                    _ => {}
                }
            }
        }
        Some(ActionOutcome::Done)
    }

    /// `IsDestroyed`, `GetLastDamage` and `GetLastDamager` of a static model.
    pub(super) fn static_call(&self, id: EntityId, name: &str) -> Option<MacroValue> {
        if !matches!(name, "IsDestroyed" | "GetLastDamage" | "GetLastDamager")
            || !self.is_static_model(id)
        {
            return None;
        }
        let s = self.statics.get(&id);
        Some(match name {
            "IsDestroyed" => MacroValue::Bool(s.is_some_and(StaticRuntime::is_destroyed)),
            "GetLastDamage" => MacroValue::Int(s.map_or(0, |s| s.last_damage as i64)),
            _ => s
                .and_then(|s| s.last_damager)
                .and_then(|dealer| {
                    if dealer == PLAYER_TARGET {
                        return Some(player_entity_id(0));
                    }
                    self.puppets
                        .values()
                        .find(|p| p.target_id() == dealer)
                        .map(|p| p.entity)
                })
                .map_or(MacroValue::Null, MacroValue::Entity),
        })
    }
}

#[cfg(test)]
#[path = "entities_statics_tests.rs"]
mod tests;
