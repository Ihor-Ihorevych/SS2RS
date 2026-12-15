//! The diamond hands of a level on [`GameplayWorld`] (roadmap T09-020d; the rules are
//! [`crate::diamond_hands`]). A child of `entities`.
//!
//! * [`GameplayWorld::collect_diamonds`] (from `spawn_level`): every `CDiamondHandEntity` with its
//!   chain (`en_cptType`, `en_henNext`, `en_fPathLength`, `en_fDistanceToNext`) and, from the
//!   objects of the file, where the level stores its two hands and its crystal (their renderables'
//!   world placements and stretches).
//! * [`GameplayWorld::resolve_diamond_hulls`] (the resolve pass): the hulls of the hand's and the
//!   crystal's models (`en_pmcHand`, `en_pmcDiamond`, their `Default` mechanisms) placed there,
//!   which the shots meet ([`GameplayWorld::damage_targets_mut`], [`GameplayWorld::colliders`]).
//! * `step_diamonds` (from [`GameplayWorld::think_triggers`]): the hands' steps and their events.
//! * The script commands `Disable` and `SetHealthRatio`, the calls `GetHealthRatio` and
//!   `GetRandomBeamPassingDiamond`, and `CBaseEntity::GetClosestEntity` (the nearest entity of a
//!   class within a distance; the path markers only).
//!
//! * [`GameplayWorld::diamond_models`]: the hands, crystals and beams for the app to draw.
//!
//! **Stand-ins:** the hands are drawn and hit at rest (they do not open with their health); the
//! flare and the particles of an open hand are not shown.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_meta::{Container, Decoded, Value};
use ss2_physics::query::{DynamicCollider, PhysMaterialId};
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};
use ss2_vfs::{Vfs, VfsPath};

use super::hazard_glue::number;
use super::{GameplayWorld, TRIGGER_TICK_HZ};
use crate::diamond_hands::{ChainPlace, DiamondChain, DiamondHand};
use crate::entities::Alignment;
use crate::macros::{ActionOutcome, MacroValue};
use crate::projectile::DamageTarget as _;
use crate::prop_hulls::PropMechanism;
use crate::triggers::GameEvent;

/// The mechanism the hand's models are hit with.
const MECHANISM: &str = "Default";

/// A part of a hand as the level stores it: its model, where it stands and its stretch.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HandPart {
    /// The model file.
    pub model: String,
    /// Its world rotation.
    pub rotation: Quat,
    /// Its world translation.
    pub translation: Vec3,
    /// Its stretch on each axis.
    pub stretch: Vec3,
}

/// The parts of every hand, by entity.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct DiamondWorld {
    pub(super) chain: DiamondChain,
    /// The hands' parts the shots meet (hands and crystal), by hand.
    parts: BTreeMap<EntityId, Vec<HandPart>>,
    /// Each hand's beam to the next one at its full length, by hand.
    beams: BTreeMap<EntityId, HandPart>,
}

/// A rotation and translation stored as a `QuatVect` value.
fn quat_vect(value: &Value) -> Option<(Quat, Vec3)> {
    let s = value.as_struct()?;
    let numbers = |v: &Value| -> Option<Vec<f32>> {
        v.as_struct()?
            .values
            .iter()
            .map(|n| n.as_f64().map(|n| n as f32))
            .collect()
    };
    let q = numbers(s.values.first()?)?;
    let p = numbers(s.values.get(1)?)?;
    let rotation = Quat::from_xyzw(*q.first()?, *q.get(1)?, *q.get(2)?, *q.get(3)?);
    let translation = Vec3::new(*p.first()?, *p.get(1)?, *p.get(2)?);
    (rotation.is_finite() && rotation.length_squared() > 1e-12 && translation.is_finite())
        .then(|| (rotation.normalize(), translation))
}

/// Where the renderable `id` stands (`CAspect.7`) and its instance's stretch (`CModelInstance.1`).
fn renderable(decoded: &Decoded, id: u32) -> Option<(Quat, Vec3, Vec3)> {
    let object = |id: u32| {
        decoded
            .objects
            .iter()
            .chain(&decoded.extra)
            .find(|o| o.id == id)
    };
    let aspect = object(id)?.value.as_struct()?;
    let (rotation, translation) = quat_vect(decoded.types.member(aspect, "CAspect", "7")?)?;
    let instance = match decoded.types.member(aspect, "CModelRenderable", "1")? {
        Value::Ref(Some(i)) => *i,
        _ => return None,
    };
    let instance = object(instance)?.value.as_struct()?;
    let mut stretch = Vec::new();
    if let Value::Struct(s) = decoded.types.member(instance, "CModelInstance", "1")? {
        stretch = s.values.iter().filter_map(Value::as_f64).collect();
    }
    let stretch = match stretch.as_slice() {
        [x, y, z] => Vec3::new(*x as f32, *y as f32, *z as f32),
        _ => Vec3::ONE,
    };
    stretch
        .is_finite()
        .then_some((rotation, translation, stretch))
}

fn reference(record: &Record, name: &str) -> Option<u32> {
    match record.find(&MemberKey::named("CDiamondHandEntity", name))? {
        RecordValue::Ref(r) => *r,
        _ => None,
    }
}

fn file(record: &Record, name: &str) -> Option<String> {
    match record.find(&MemberKey::named("CDiamondHandEntity", name))? {
        RecordValue::File(p) => Some(p.clone()),
        _ => None,
    }
}

impl GameplayWorld {
    /// Read the level's diamond hands (module docs).
    pub(super) fn collect_diamonds(
        &mut self,
        wld_bytes: &[u8],
        records: &[Record],
        report: &SpawnReport,
    ) {
        let hands: Vec<(&Record, EntityId)> = records
            .iter()
            .zip(&report.entities)
            .filter(|(r, _)| r.class == "CDiamondHandEntity")
            .filter_map(|(r, &(_, id))| Some((r, id?)))
            .collect();
        if hands.is_empty() {
            return;
        }
        let entity_of: BTreeMap<u32, EntityId> = report
            .entities
            .iter()
            .filter_map(|&(record, id)| id.map(|id| (record, id)))
            .collect();
        let container = Container::parse(wld_bytes).ok();
        let decoded = container.as_ref().and_then(|c| c.decode_objects().ok());
        for (record, id) in hands {
            let entity = |name: &str| number(record, "CDiamondHandEntity", name);
            let place = match record.find(&MemberKey::named("CDiamondHandEntity", "en_cptType")) {
                Some(RecordValue::Int(n)) => ChainPlace::from_number(*n),
                _ => None,
            }
            .unwrap_or(ChainPlace::Fake);
            let next = reference(record, "en_henNext").and_then(|r| entity_of.get(&r).copied());
            let mut hand = DiamondHand::new(
                id,
                place,
                next,
                entity("en_fPathLength"),
                entity("en_fDistanceToNext"),
            );
            let period = entity("en_fActivatedOscilatorPeriod");
            if period.is_finite() && period > 0.0 {
                hand.oscillator_period = period;
            }
            hand.centre = self.entity_position(id).unwrap_or(Vec3::ZERO);
            let mut parts = Vec::new();
            for (member, model) in [
                ("en_hmrHand1", "en_pmcHand"),
                ("en_hmrHand2", "en_pmcHand"),
                ("en_hmrDiamond", "en_pmcDiamond"),
            ] {
                let placed = decoded
                    .as_ref()
                    .zip(reference(record, member))
                    .and_then(|(d, r)| renderable(d, r));
                if let (Some((rotation, translation, stretch)), Some(model)) =
                    (placed, file(record, model))
                {
                    if member == "en_hmrDiamond" {
                        hand.centre = translation;
                    }
                    parts.push(HandPart {
                        model,
                        rotation,
                        translation,
                        stretch,
                    });
                }
            }
            let beam = decoded
                .as_ref()
                .zip(reference(record, "en_hmrBeam"))
                .and_then(|(d, r)| renderable(d, r));
            if let (Some((rotation, translation, stretch)), Some(model)) =
                (beam, file(record, "en_pmcBeam"))
            {
                self.diamonds.beams.insert(
                    id,
                    HandPart {
                        model,
                        rotation,
                        translation,
                        stretch,
                    },
                );
            }
            self.diamonds.parts.insert(id, parts);
            self.diamonds.chain.hands.insert(id, hand);
        }
    }

    /// Give the hands the hulls of their models (module docs). Returns how many hands have some.
    /// Part of [`Self::resolve_enemy_attacks`].
    pub fn resolve_diamond_hulls(&mut self, vfs: &dyn Vfs) -> usize {
        let read = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
        let mut cache: BTreeMap<String, Option<PropMechanism>> = BTreeMap::new();
        let mut with = 0;
        for (id, parts) in &self.diamonds.parts {
            let Some(hand) = self.diamonds.chain.hands.get_mut(id) else {
                continue;
            };
            hand.hulls.clear();
            for part in parts {
                let mechanism = cache.entry(part.model.clone()).or_insert_with(|| {
                    let bytes = read(&part.model)?;
                    PropMechanism::read(&bytes, MECHANISM, &read).ok()
                });
                let Some(mechanism) = mechanism else {
                    continue;
                };
                hand.hulls.extend(
                    mechanism
                        .hulls
                        .iter()
                        .map(|h| h.place_stretched(part.translation, part.rotation, part.stretch)),
                );
            }
            with += usize::from(!hand.hulls.is_empty());
        }
        with
    }

    /// What there is to draw of the hands: each part's model and its world matrix, the beams at
    /// their length now (a beam's model is a unit long, stretched along its `z`). The beams change
    /// [`Self::items_revision`].
    pub fn diamond_models(&self) -> Vec<(EntityId, &str, Mat4)> {
        let matrix = |part: &HandPart, stretch: Vec3| {
            Mat4::from_scale_rotation_translation(stretch, part.rotation, part.translation)
        };
        let mut out = Vec::new();
        for (&id, parts) in &self.diamonds.parts {
            out.extend(
                parts
                    .iter()
                    .map(|p| (id, p.model.as_str(), matrix(p, p.stretch))),
            );
        }
        for (&id, part) in &self.diamonds.beams {
            let Some(hand) = self.diamonds.chain.hands.get(&id) else {
                continue;
            };
            let Some(length) = hand.beam().filter(|l| *l > 0.0) else {
                continue;
            };
            let full = hand.distance_to_next;
            let z = if full > 0.0 {
                part.stretch.z * length / full
            } else {
                length
            };
            let stretch = Vec3::new(part.stretch.x, part.stretch.y, z);
            out.push((id, part.model.as_str(), matrix(part, stretch)));
        }
        out
    }

    /// The beams as they are shown, to see whether a step changed them.
    fn beams_shown(&self) -> Vec<Option<f32>> {
        self.diamonds
            .chain
            .hands
            .values()
            .map(DiamondHand::beam)
            .collect()
    }

    /// The level's diamond hands, by entity.
    pub fn diamond_hands(&self) -> impl Iterator<Item = &DiamondHand> + '_ {
        self.diamonds.chain.hands.values()
    }

    /// The diamond hand `id`.
    #[must_use]
    pub fn diamond_hand(&self, id: EntityId) -> Option<&DiamondHand> {
        self.diamonds.chain.hands.get(&id)
    }

    /// The parts of the diamond hand `id` as the level stores them (hands, then crystal).
    #[must_use]
    pub fn diamond_hand_parts(&self, id: EntityId) -> &[HandPart] {
        self.diamonds.parts.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The shared beam's length now.
    #[must_use]
    pub fn diamond_beam_length(&self) -> f32 {
        self.diamonds.chain.beam_length()
    }

    /// The hands as damage targets.
    pub(super) fn diamond_targets(
        &self,
    ) -> impl Iterator<Item = &dyn crate::projectile::DamageTarget> + '_ {
        self.diamonds
            .chain
            .hands
            .values()
            .filter(|h| !h.hulls.is_empty())
            .map(|h| h as &dyn crate::projectile::DamageTarget)
    }

    /// The hands' hulls as fixed colliders.
    pub(super) fn diamond_colliders(&self) -> impl Iterator<Item = DynamicCollider> + '_ {
        self.diamonds.chain.hands.values().flat_map(|h| {
            let id = h.collider_id();
            h.hulls.iter().map(move |hull| DynamicCollider {
                id,
                layers: super::props_glue::FIXED_LAYERS,
                shape: hull.shape(),
                position: hull.position,
                material: PhysMaterialId::default(),
            })
        })
    }

    /// One step of the hands (part of [`Self::think_triggers`]): who may not hurt them, their
    /// opening and beam, and their events.
    pub(super) fn step_diamonds(&mut self, dt: f32) {
        if self.diamonds.chain.hands.is_empty() {
            return;
        }
        let evil: Vec<_> = self
            .puppets
            .values()
            .filter(|p| p.alignment == Alignment::Evil)
            .map(|p| p.target_id)
            .collect();
        for hand in self.diamonds.chain.hands.values_mut() {
            hand.evil.clone_from(&evil);
        }
        let before = self.beams_shown();
        let events = self.diamonds.chain.step(dt);
        if self.beams_shown() != before {
            self.items_revision += 1;
        }
        for (id, name) in events {
            self.triggers.send_after(
                GameEvent::Named {
                    name: name.to_string(),
                    object: Some(id),
                },
                0.0,
                TRIGGER_TICK_HZ,
            );
        }
    }

    /// `Disable` and `SetHealthRatio` of diamond hands.
    pub(super) fn diamond_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(name, "Disable" | "SetHealthRatio")
            || targets.is_empty()
            || !targets
                .iter()
                .all(|t| self.diamonds.chain.hands.contains_key(t))
        {
            return None;
        }
        let ratio = args.first().and_then(MacroValue::number).unwrap_or(0.0) as f32;
        for t in targets {
            let hand = self.diamonds.chain.hands.get_mut(t).expect("checked");
            match name {
                "Disable" => hand.disable(),
                _ => hand.set_health_ratio(ratio),
            }
        }
        // `Disable` hides the beams.
        self.items_revision += 1;
        Some(ActionOutcome::Done)
    }

    /// `GetHealthRatio` and `GetRandomBeamPassingDiamond` of a diamond hand, and
    /// `GetClosestEntity` (module docs).
    pub(super) fn diamond_call(
        &mut self,
        target: &MacroValue,
        name: &str,
        args: &[MacroValue],
    ) -> Option<MacroValue> {
        let id = target.entity()?;
        match name {
            "GetHealthRatio" => {
                let hand = self.diamonds.chain.hands.get(&id)?;
                Some(MacroValue::Float(f64::from(hand.health_ratio())))
            }
            "GetRandomBeamPassingDiamond" => {
                self.diamonds.chain.hands.get(&id)?;
                let fraction = self.script_rng.next_fraction();
                Some(
                    self.diamonds
                        .chain
                        .random_beam_passing(id, fraction)
                        .map_or(MacroValue::Null, MacroValue::Entity),
                )
            }
            "GetClosestEntity" => {
                let class = args.first().and_then(MacroValue::as_str)?;
                let from = self.entity_position(id)?;
                let max = args
                    .get(1)
                    .and_then(MacroValue::number)
                    .map_or(f32::MAX, |m| m as f32);
                Some(
                    self.closest_entity(class, from, max)?
                        .map_or(MacroValue::Null, MacroValue::Entity),
                )
            }
            _ => None,
        }
    }

    /// The entity of class `class` (or one derived from it) nearest to `from` and no farther than
    /// `max`; `None` for a class this engine does not search (only the path markers).
    fn closest_entity(&self, class: &str, from: Vec3, max: f32) -> Option<Option<EntityId>> {
        if !matches!(class, "CPathMarkerEntity" | "SPathMarkerEntity") {
            return None;
        }
        let mut best: Option<(f32, EntityId)> = None;
        for (id, _) in self.markers.iter() {
            let Some(at) = self.entity_position(id) else {
                continue;
            };
            let distance = at.distance(from);
            if distance <= max && best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, id));
            }
        }
        Some(best.map(|(_, id)| id))
    }
}

#[cfg(test)]
#[path = "entities_diamonds_tests.rs"]
mod tests;
