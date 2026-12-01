//! The roster of placed props (T09-084, [`crate::props`] module docs): `SPropEntity` crates and
//! barrels that have health from their model, take damage, break, fire their death spawner and
//! leave the shot collision and the draw when they are gone.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
use ss2_physics::spatial::Layers;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue};
use ss2_vfs::Vfs;

use super::GameplayWorld;
use crate::macros::{ActionOutcome, MacroValue};
use crate::play::PLAYER_TARGET;
use crate::projectile::{DamageHit, DamageTarget, TargetId};
use crate::props::{self, Accumulator, Custom, Placed, Substitute};
use crate::spawn_shapes::Placement;

/// One placed prop (module docs).
#[derive(Clone, Debug)]
pub struct PropRuntime {
    /// The spawned entity.
    pub entity: EntityId,
    target_id: TargetId,
    collider_id: ColliderId,
    /// The entity's serial in the level file (`CEntity.1`, what the original's recording names it
    /// by): `--demo-compare` breaks the prop the original broke.
    pub serial: u32,
    /// Where the prop stands (its placement).
    pub position: Vec3,
    /// Its rotation.
    pub rotation: Quat,
    /// The uniform stretch of the record (`en_fStretch`).
    pub stretch: f32,
    /// The model it shows now: its own, then a substitute after a break; `None` when the record
    /// names none.
    pub model_path: Option<String>,
    /// Model-to-world, with the stretch.
    pub model_transform: Mat4,
    /// The damage sum ([`crate::props::Accumulator`]).
    pub accumulator: Accumulator,
    /// The prop is gone (hidden, no collision): its last phase broke.
    pub destroyed: bool,
    /// A hit broke it and [`GameplayWorld::sync_deaths`] has not yet made the break: whether
    /// every remaining phase goes at once.
    pending_break: Option<bool>,
    /// The collision box of the model it shows now (module docs, stand-ins).
    collider: Option<Placed>,
    /// What the model it shows now says about taking damage; `None` for a model that does not
    /// read or has no destruction data (the prop is then unhurtable).
    custom: Option<Custom>,
}

impl PropRuntime {
    /// Drawn, hit and in the way of a shot.
    #[must_use]
    pub fn present(&self) -> bool {
        !self.destroyed
    }

    /// Whether a hit has broken it and the break has not been made yet.
    #[must_use]
    pub fn break_pending(&self) -> bool {
        self.pending_break.is_some()
    }
}

/// The text of a file reference or text member.
fn text(record: &Record, owner: &str, name: &str) -> Option<String> {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => Some(p.clone()),
        _ => None,
    }
}

fn float(record: &Record, owner: &str, name: &str) -> Option<f32> {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::Float(v)) => Some(*v as f32),
        _ => None,
    }
}

impl GameplayWorld {
    /// Register every live placed prop of `records` (a spawner's template props are dormant:
    /// [`Self::dormant_prop_templates`]).
    pub(super) fn register_props(&mut self, records: &[Record], report: &ss2_sim::SpawnReport) {
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            if !record.members.iter().any(|m| m.owner == "SPropEntity")
                || super::is_dormant_template(record, "SPropEntity")
            {
                continue;
            }
            if let Some(prop) = self.build_prop_runtime(id, record) {
                self.props.insert(id, prop);
                self.props_revision += 1;
            }
        }
    }

    /// The runtime of the prop entity `id` made from `record` (a placed prop or a spawner's copy).
    pub(super) fn build_prop_runtime(&self, id: EntityId, record: &Record) -> Option<PropRuntime> {
        let transform = self.model.world_transform(id).ok()?;
        let [x, y, z, w] = transform.rotation;
        let rotation = Quat::from_xyzw(x, y, z, w);
        let position = Vec3::from_array(transform.translation);
        let stretch = float(record, "SPropEntity", "en_fStretch")
            .or_else(|| float(record, "SPropProperties", "60"))
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0);
        let serial = match record.find(&MemberKey::named("CEntity", "1")) {
            Some(RecordValue::Int(v)) => u32::try_from(*v).unwrap_or(0),
            _ => 0,
        };
        let model_path =
            text(record, "SPropEntity", "200").or_else(|| text(record, "SPropProperties", "2"));
        let mut prop = PropRuntime {
            entity: id,
            target_id: TargetId(id.to_u64() + 1),
            collider_id: ColliderId(id.to_u64()),
            serial,
            position,
            rotation,
            stretch,
            model_path,
            model_transform: Mat4::from_scale_rotation_translation(
                Vec3::splat(stretch),
                rotation,
                position,
            ),
            accumulator: Accumulator::FRESH,
            destroyed: false,
            pending_break: None,
            collider: None,
            custom: None,
        };
        self.fit_prop(&mut prop);
        Some(prop)
    }

    /// The box and the health of the model the prop shows now, once its destruction data is
    /// known.
    fn fit_prop(&self, prop: &mut PropRuntime) {
        let data = prop
            .model_path
            .as_ref()
            .and_then(|p| self.prop_models.get(p))
            .and_then(Option::as_ref);
        prop.collider = data
            .map(|d| Placed::collider(d.min, d.max, prop.rotation, prop.position, prop.stretch));
        prop.custom = data.and_then(|d| d.custom.clone());
    }

    /// Read the destruction data of every model the props show (and of the substitutes they turn
    /// into) from `vfs`: health, body type, substitute and bounding box. Called by
    /// [`Self::resolve_enemy_attacks`]; props whose model does not read stay unhurtable and
    /// without a collider. Returns how many distinct models read.
    pub(super) fn resolve_props(&mut self, vfs: &dyn Vfs) -> usize {
        let mut wanted: Vec<String> = self
            .props
            .values()
            .filter_map(|p| p.model_path.clone())
            // A spawner's prop template shows its model once it is made.
            .chain(self.spawner_setups.values().filter_map(|s| {
                text(&s.template, "SPropEntity", "200")
                    .or_else(|| text(&s.template, "SPropProperties", "2"))
            }))
            .collect();
        let mut read = 0;
        while let Some(path) = wanted.pop() {
            if self.prop_models.contains_key(&path) {
                continue;
            }
            let data = props::read_path(vfs, &path);
            if let Some(d) = &data {
                read += 1;
                if let Substitute::Model(next) = &d.substitute {
                    wanted.push(next.clone());
                }
            }
            self.prop_models.insert(path, data);
        }
        let ids: Vec<EntityId> = self.props.keys().copied().collect();
        for id in ids {
            if let Some(mut prop) = self.props.remove(&id) {
                self.fit_prop(&mut prop);
                self.props.insert(id, prop);
            }
        }
        self.props_revision += 1;
        read
    }

    /// Every prop that is still there, for a renderer.
    pub fn alive_props(&self) -> impl Iterator<Item = &PropRuntime> + '_ {
        self.props.values().filter(|p| p.present())
    }

    /// How many props are still there.
    #[must_use]
    pub fn prop_count(&self) -> usize {
        self.alive_props().count()
    }

    /// How many props the level placed (broken ones included).
    #[must_use]
    pub fn props_placed(&self) -> usize {
        self.props.len()
    }

    /// A counter that changes whenever a prop is added, changes its model or goes: a renderer that
    /// caches the props' draw rebuilds when it changes.
    #[must_use]
    pub const fn props_revision(&self) -> u64 {
        self.props_revision
    }

    /// The prop whose serial in the level file is `serial`.
    #[must_use]
    pub fn prop_by_serial(&self, serial: u32) -> Option<EntityId> {
        self.props
            .values()
            .find(|p| p.serial == serial)
            .map(|p| p.entity)
    }

    /// The prop `id`, if it is one.
    #[must_use]
    pub fn prop(&self, id: EntityId) -> Option<&PropRuntime> {
        self.props.get(&id)
    }

    /// How many placed props have a model whose destruction data reads and gives them health, and
    /// how many have a death spawner (the census test): `(placed, with health, with a death
    /// spawner)`.
    #[must_use]
    pub fn prop_census(&self) -> (usize, usize, usize) {
        let with_health = self
            .props
            .values()
            .filter(|p| {
                p.model_path
                    .as_ref()
                    .and_then(|m| self.prop_models.get(m))
                    .and_then(Option::as_ref)
                    .is_some_and(|d| d.custom.is_some())
            })
            .count();
        let with_spawner = self
            .props
            .keys()
            .filter(|id| self.death_spawners.contains_key(id))
            .count();
        (self.props.len(), with_health, with_spawner)
    }

    /// Age every prop's damage sum.
    pub(super) fn tick_props(&mut self, dt: f32) {
        for prop in self.props.values_mut() {
            prop.accumulator.tick(dt);
        }
    }

    /// Break the prop `id` as if a hit had (a script, or a recording that shows it broken):
    /// `every_phase` takes it through all its phases at once. The break itself is made by the next
    /// [`Self::sync_deaths`].
    pub fn break_prop(&mut self, id: EntityId, every_phase: bool) -> bool {
        match self.props.get_mut(&id) {
            Some(p) if p.present() => {
                p.pending_break = Some(p.pending_break.unwrap_or(false) || every_phase);
                true
            }
            _ => false,
        }
    }

    /// `macDestroyOnePhase(everyPhase)` of a script on props: `None` unless every target is one
    /// (static models have no destruction state here yet). The break is made at once.
    pub(super) fn prop_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if name != "DestroyOnePhase" || !targets.iter().all(|t| self.props.contains_key(t)) {
            return None;
        }
        let every_phase = args.first().is_some_and(MacroValue::truthy);
        for &t in targets {
            self.break_prop(t, every_phase);
        }
        self.process_prop_breaks();
        Some(ActionOutcome::Done)
    }

    /// The boxes shots and blasts hit: one per prop still there that has a model box.
    pub(super) fn prop_colliders(&self) -> impl Iterator<Item = DynamicCollider> + '_ {
        self.props.values().filter(|p| p.present()).filter_map(|p| {
            let c = p.collider?;
            Some(DynamicCollider {
                id: p.collider_id,
                layers: Layers::BODY,
                shape: Shape::Box {
                    half_extents: c.half_extents,
                },
                position: c.center,
                material: PhysMaterialId::default(),
            })
        })
    }

    /// Make every break a hit (or [`Self::break_prop`]) asked for: the death spawner fires where
    /// the prop stood, the prop turns into the substitute model, and, with none or after the
    /// last, leaves the world. Returns how many props left it entirely or changed model.
    pub(super) fn process_prop_breaks(&mut self) -> usize {
        let pending: Vec<(EntityId, bool)> = self
            .props
            .iter()
            .filter_map(|(&id, p)| p.pending_break.map(|all| (id, all)))
            .collect();
        let mut made = 0;
        for (id, every_phase) in pending {
            let Some(mut prop) = self.props.remove(&id) else {
                continue;
            };
            prop.pending_break = None;
            let at = Placement {
                rotation: prop.rotation,
                position: prop.position,
            };
            loop {
                if prop.destroyed {
                    break;
                }
                self.fire_death_spawner(id, at);
                made += 1;
                let next = prop
                    .model_path
                    .as_ref()
                    .and_then(|m| self.prop_models.get(m))
                    .and_then(Option::as_ref)
                    .map(|d| d.substitute.clone())
                    .unwrap_or(Substitute::None);
                match next {
                    Substitute::Model(path) => {
                        prop.model_path = Some(path);
                        prop.accumulator = Accumulator::FRESH;
                        self.fit_prop(&mut prop);
                        if !every_phase {
                            break;
                        }
                    }
                    Substitute::None | Substitute::Embedded => {
                        prop.destroyed = true;
                        break;
                    }
                }
            }
            self.props.insert(id, prop);
        }
        if made > 0 {
            self.props_revision += 1;
        }
        made
    }
}

impl DamageTarget for PropRuntime {
    fn target_id(&self) -> TargetId {
        self.target_id
    }

    fn collider_id(&self) -> ColliderId {
        self.collider_id
    }

    fn position(&self) -> Vec3 {
        self.collider.map_or(self.position, |c| c.center)
    }

    /// The damage rule of [`crate::props`]; a prop is never a kill (no score, no kill count).
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        if self.destroyed {
            return false;
        }
        let Some(custom) = self.custom.clone() else {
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

#[cfg(test)]
#[path = "entities_props_tests.rs"]
mod tests;
