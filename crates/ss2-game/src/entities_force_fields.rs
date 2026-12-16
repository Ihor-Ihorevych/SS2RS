//! The level's force fields run against the player (roadmap T09-346; the rules are
//! [`crate::force_fields`]). A child of `entities`.
//!
//! A field's volume is the box of its own hull (an object of the world file), standing where the
//! field's entity stands (a mover that carries one moves it); `Enable` and `Disable` switch it
//! ([`GameplayWorld::barrier_action`]).

use ss2_core::math::{Mat4, Vec3};
use ss2_meta::{Container, Decoded};
use ss2_sim::{MemberKey, Record, RecordValue, SpawnReport};

use super::hazard_glue::numbers;
use super::{GameplayWorld, player_entity_id, transform_matrix};
use crate::force_fields::ForceField;
use crate::player_hull::PlayerHull;
use crate::solid_bodies::PLAYER_MASS;
use crate::triggers::Toucher;

/// The field a `CForceFieldHull` object describes.
fn hull_field(decoded: &Decoded, id: u32) -> Option<ForceField> {
    let object = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .find(|o| o.id == id)?;
    let hull = object.value.as_struct()?;
    let number = |name: &str| -> Option<f32> {
        decoded
            .types
            .member(hull, "CForceFieldHull", name)?
            .as_f64()
            .map(|v| v as f32)
    };
    let mut corners = Vec::new();
    numbers(
        decoded.types.member(hull, "CForceFieldHull", "3")?,
        &mut corners,
    );
    let [x0, y0, z0, x1, y1, z1] = corners[..] else {
        return None;
    };
    let mut direction = Vec::new();
    numbers(
        decoded.types.member(hull, "CForceFieldHull", "6")?,
        &mut direction,
    );
    let [dx, dy, dz] = direction[..] else {
        return None;
    };
    let field = ForceField {
        lo: Vec3::new(x0.min(x1), y0.min(y1), z0.min(z1)),
        hi: Vec3::new(x0.max(x1), y0.max(y1), z0.max(z1)),
        force: number("4")?,
        speed: number("5")?,
        direction: Vec3::new(dx, dy, dz),
        drag: number("2").unwrap_or(0.0),
    };
    let finite = [field.force, field.speed, field.drag]
        .iter()
        .all(|v| v.is_finite())
        && field.lo.is_finite()
        && field.hi.is_finite()
        && field.direction.is_finite();
    finite.then_some(field)
}

impl GameplayWorld {
    /// Read the volume of every force field among the records just spawned (called by
    /// [`Self::spawn_level`]). `CForceFieldEntity.1` is the field's hull.
    pub(super) fn collect_force_fields(
        &mut self,
        wld_bytes: &[u8],
        records: &[Record],
        report: &SpawnReport,
    ) {
        let fields: Vec<(&Record, ss2_sim::EntityId)> = records
            .iter()
            .zip(&report.entities)
            .filter(|(r, _)| r.class == "CForceFieldEntity")
            .filter_map(|(r, &(_, id))| Some((r, id?)))
            .collect();
        if fields.is_empty() {
            return;
        }
        let Ok(container) = Container::parse(wld_bytes) else {
            return;
        };
        let Ok(decoded) = container.decode_objects() else {
            return;
        };
        for (record, id) in fields {
            let Some(RecordValue::Ref(Some(hull))) =
                record.find(&MemberKey::named("CForceFieldEntity", "1"))
            else {
                continue;
            };
            if let Some(field) = hull_field(&decoded, *hull) {
                self.barriers.volumes.insert(id, field);
            }
        }
    }

    /// The level's force fields that have a volume, with the entity each belongs to, whether it
    /// is switched on, and the model-to-world matrix of its entity now.
    pub fn force_fields(
        &self,
    ) -> impl Iterator<Item = (ss2_sim::EntityId, &ForceField, bool, Mat4)> + '_ {
        self.barriers.volumes.iter().filter_map(|(&id, field)| {
            let on = self.barriers.force_fields.get(&id).copied().unwrap_or(true);
            let placement = self.model.world_transform(id).ok()?;
            Some((id, field, on, transform_matrix(&placement)))
        })
    }

    /// Run the force fields for `dt` seconds against the player (its hull and its velocity, when
    /// he is on foot): the velocity he leaves the step with, or `None` when no field touches
    /// him. A field a script switched off, one a script hid and one with no volume push nothing.
    pub fn step_force_fields(&self, player: Option<(PlayerHull, Vec3)>, dt: f32) -> Option<Vec3> {
        if self.barriers.volumes.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return None;
        }
        let (hull, mut velocity) = player?;
        let toucher = Toucher::player(player_entity_id(0), &hull);
        let mut touched = false;
        for (id, field, on, placement) in self.force_fields() {
            if !on || self.flow.hidden.contains(&id) {
                continue;
            }
            let Some(area) = field.area(placement) else {
                continue;
            };
            let Some(direction) = field.world_direction(placement) else {
                continue;
            };
            if area.touches(&toucher) {
                velocity = field.step_velocity(direction, velocity, PLAYER_MASS, dt);
                touched = true;
            }
        }
        (touched && velocity.is_finite()).then_some(velocity)
    }
}

#[cfg(test)]
#[path = "entities_force_fields_tests.rs"]
mod tests;
