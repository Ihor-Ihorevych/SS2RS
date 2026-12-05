//! The level's killers and freezing zones (roadmap T09-142; the rules are [`crate::hazards`]):
//! read from the level, followed where a mover carries them, and run against the player and the
//! puppets. A child of `entities`.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_meta::{Container, Decoded, Value};
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};

use super::{GameplayWorld, KILL_SENTINEL, player_entity_id, transform_matrix};
use crate::hazards::{Killer, Zone, is_freezing};
use crate::player_hull::PlayerHull;
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::triggers::Toucher;

/// What the killers did in one step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KillerHits {
    /// The damage the player took from them, in order: the amount and its type.
    pub player: Vec<(f32, DamageType)>,
    /// How many puppets they killed.
    pub puppets_killed: usize,
}

/// A killer's primitive hull: its kind, sizes and placement in the killer's own.
fn primitive_hull(decoded: &Decoded, id: u32) -> Option<(i64, [f32; 3], Mat4)> {
    let object = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .find(|o| o.id == id)?;
    let hull = object.value.as_struct()?;
    let desc = decoded
        .types
        .member(hull, "CPrimitiveHull", "1")?
        .as_struct()?;
    let kind = match decoded.types.member(desc, "CPrimitiveDesc", "1")? {
        Value::Enum { value, .. } => i64::from(*value),
        other => other.as_i64()?,
    };
    let size = |name: &str| {
        decoded
            .types
            .member(desc, "CPrimitiveDesc", name)
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32
    };
    let offset = decoded
        .types
        .member(hull, "CAspect", "4")
        .and_then(Value::as_struct)
        .and_then(|placement| {
            let numbers = |v: &Value| -> Option<Vec<f32>> {
                v.as_struct()?
                    .values
                    .iter()
                    .map(|n| n.as_f64().map(|n| n as f32))
                    .collect()
            };
            let q = numbers(placement.values.first()?)?;
            let p = numbers(placement.values.get(1)?)?;
            let rotation = Quat::from_xyzw(*q.first()?, *q.get(1)?, *q.get(2)?, *q.get(3)?);
            if !(rotation.is_finite() && rotation.length_squared() > 1e-12) {
                return None;
            }
            Some(Mat4::from_rotation_translation(
                rotation.normalize(),
                Vec3::new(*p.first()?, *p.get(1)?, *p.get(2)?),
            ))
        })
        .unwrap_or(Mat4::IDENTITY);
    Some((kind, [size("2"), size("3"), size("4")], offset))
}

fn number(record: &Record, owner: &str, name: &str) -> f32 {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::Float(v)) => *v as f32,
        Some(RecordValue::Int(v)) => *v as f32,
        _ => 0.0,
    }
}

/// The box of a `CEnvironmentDamagerEntity` record.
fn zone_box(record: &Record) -> Option<(Vec3, Vec3)> {
    let RecordValue::Struct(members) = record.find(&MemberKey::named(
        "CEnvironmentDamagerEntity",
        "en_boxEnvironment",
    ))?
    else {
        return None;
    };
    let v: Vec<f32> = members
        .iter()
        .filter_map(|m| match &m.value {
            RecordValue::Float(f) => Some(*f as f32),
            RecordValue::Int(i) => Some(*i as f32),
            _ => None,
        })
        .collect();
    (v.len() == 6).then(|| (Vec3::new(v[0], v[1], v[2]), Vec3::new(v[3], v[4], v[5])))
}

impl GameplayWorld {
    /// Read the level's killers (their volumes are objects of the file) and freezing zones.
    pub(super) fn collect_hazards(
        &mut self,
        wld_bytes: &[u8],
        records: &[Record],
        report: &SpawnReport,
    ) {
        let spawned = || {
            records
                .iter()
                .zip(&report.entities)
                .filter_map(|(record, &(_, id))| Some((record, id?)))
        };
        for (record, id) in spawned() {
            if record.class != "CEnvironmentDamagerEntity" {
                continue;
            }
            let Some((min, max)) = zone_box(record) else {
                continue;
            };
            let placement = self
                .model
                .world_transform(id)
                .map_or(Mat4::IDENTITY, |t| transform_matrix(&t));
            let healing = number(record, "CEnvironmentDamagerEntity", "en_bHealing") != 0.0;
            self.zones.push(Zone {
                min,
                max,
                to_local: placement.inverse(),
                healing,
            });
        }
        if !spawned().any(|(r, _)| r.class == "SKillerEntity") {
            return;
        }
        let Ok(container) = Container::parse(wld_bytes) else {
            return;
        };
        let Ok(decoded) = container.decode_objects() else {
            return;
        };
        for (record, id) in spawned() {
            if record.class != "SKillerEntity" {
                continue;
            }
            let Some(RecordValue::Ref(Some(hull))) =
                record.find(&MemberKey::named("SKillerEntity", "en_hhu"))
            else {
                continue;
            };
            let Some((kind, sizes, offset)) = primitive_hull(&decoded, *hull) else {
                continue;
            };
            let mut killer = Killer::new(kind, sizes, offset);
            killer.instant = number(record, "SKillerEntity", "en_bKillInstantly") != 0.0;
            killer.period = number(record, "SKillerEntity", "en_fDamagingPeriod");
            killer.amount = number(record, "SKillerEntity", "en_slDamageAmount");
            killer.abyss = number(record, "SKillerEntity", "en_bAbyss") != 0.0;
            self.killers.insert(id, killer);
        }
    }

    /// The level's killers, each with the model-to-world matrix of its entity now (a mover's
    /// child moves with it).
    pub fn killers(&self) -> impl Iterator<Item = (EntityId, &Killer, Mat4)> + '_ {
        self.killers.iter().filter_map(|(&id, killer)| {
            let placement = self.model.world_transform(id).ok()?;
            Some((id, killer, transform_matrix(&placement)))
        })
    }

    /// The level's freezing and healing boxes.
    #[must_use]
    pub fn freezing_zones(&self) -> &[Zone] {
        &self.zones
    }

    /// Whether a player with the hull `player` is in the cold: the centre of its hull is tested.
    #[must_use]
    pub fn player_is_freezing(&self, player: &PlayerHull) -> bool {
        is_freezing(&self.zones, player.feet + Vec3::Y * (player.height * 0.5))
    }

    /// Run the killers for `dt` seconds against every puppet's hull and, when given, the
    /// player's. Puppets are damaged here (the caller settles the dead, [`Self::sync_deaths`]);
    /// what the player took is returned for the caller's damage pipeline.
    pub fn step_killers(&mut self, player: Option<PlayerHull>, dt: f32) -> KillerHits {
        let mut hits = KillerHits::default();
        if self.killers.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return hits;
        }
        self.hazard_clock += f64::from(dt);
        let now = self.hazard_clock;
        let player_id = player_entity_id(0);
        let mut touchers: Vec<Toucher> = player
            .iter()
            .map(|hull| Toucher::player(player_id, hull))
            .collect();
        touchers.extend(
            self.puppets
                .values()
                .filter(|p| p.present())
                .map(|p| Toucher::puppet(p.entity, &p.hull, p.position)),
        );
        for (&id, killer) in &mut self.killers {
            if self.flow.hidden.contains(&id) {
                continue;
            }
            let Ok(placement) = self.model.world_transform(id) else {
                continue;
            };
            let placement = transform_matrix(&placement);
            for toucher in &touchers {
                if !killer.touches(placement, toucher) {
                    continue;
                }
                let (amount, damage_type) = if killer.is_periodic() {
                    let Some(amount) = killer.periodic_damage(toucher.entity, now) else {
                        continue;
                    };
                    (amount, DamageType::Killer)
                } else {
                    (KILL_SENTINEL, killer.lethal_type())
                };
                if toucher.is_player {
                    hits.player.push((amount, damage_type));
                } else if let Some(puppet) = self
                    .puppets
                    .get_mut(&toucher.entity)
                    .filter(|p| p.present())
                {
                    let hit = DamageHit {
                        amount,
                        damage_type,
                        dealer: puppet.target_id(),
                        direction: Vec3::ZERO,
                        point: puppet.position,
                    };
                    hits.puppets_killed += usize::from(puppet.receive_damage(hit));
                }
            }
        }
        let puppets = &self.puppets;
        for killer in self.killers.values_mut() {
            killer.forget(|id| id == player_id || puppets.contains_key(&id));
        }
        hits
    }
}

#[cfg(test)]
impl GameplayWorld {
    /// Put a killer into a world made without a level file: a record-less entity `id` carries it.
    pub(crate) fn insert_killer(&mut self, id: EntityId, killer: Killer) {
        self.killers.insert(id, killer);
    }

    /// Add a freezing or healing box to a world made without a level file.
    pub(crate) fn insert_zone(&mut self, zone: Zone) {
        self.zones.push(zone);
    }
}

#[cfg(test)]
#[path = "entities_hazards_tests.rs"]
mod tests;
