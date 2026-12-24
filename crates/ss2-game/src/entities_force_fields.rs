//! The level's force fields run against the player (roadmap T09-346; the rules are
//! [`crate::force_fields`]). A child of `entities`.
//!
//! A field's volume is the box of its own hull (an object of the world file), standing where the
//! field's entity stands (a mover that carries one moves it); `Enable` and `Disable` switch it
//! ([`GameplayWorld::barrier_action`]).

use ss2_core::math::{Mat4, Vec3};
use ss2_meta::Decoded;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};

use super::hazard_glue::numbers;
use super::{GameplayWorld, player_entity_id, transform_matrix};
use crate::debris::Debris;
use crate::force_fields::{self, ForceField};
use crate::free_body::FRICTION;
use crate::player_hull::PlayerHull;
use crate::prop_hulls::bounds_of;
use crate::solid_bodies::PLAYER_MASS;
use crate::triggers::Toucher;
use crate::triggers::TriggerArea;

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
        wld: Option<&ss2_sim::wld_records::ParsedWld<'_>>,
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
        let Some(decoded) = wld.map(|w| &w.decoded) else {
            return;
        };
        for (record, id) in fields {
            let Some(RecordValue::Ref(Some(hull))) =
                record.find(&MemberKey::named("CForceFieldEntity", "1"))
            else {
                continue;
            };
            if let Some(field) = hull_field(decoded, *hull) {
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

    /// The fields that push now: switched on, not hidden by a script, with a volume and a
    /// direction.
    fn live_force_fields(&self) -> Vec<LiveField> {
        self.force_fields()
            .filter(|(id, _, on, _)| *on && !self.flow.hidden.contains(id))
            .filter_map(|(_, field, _, placement)| {
                Some(LiveField {
                    area: field.area(placement)?,
                    direction: field.world_direction(placement)?,
                    field: field.clone(),
                })
            })
            .collect()
    }

    /// Run the force fields for `dt` seconds against the player (its hull and its velocity, when
    /// he is on foot): the velocity he leaves the step with, or `None` when no field touches
    /// him. A field a script switched off, one a script hid and one with no volume push nothing.
    ///
    /// His ground friction beats the push: the river's 2,000 N on his 100 kg is 20 m/s^2 against
    /// the walker's 57 m/s^2 of friction and 47 of acceleration, so on the ground he stands and
    /// walks where he wants; in the air or swimming the push carries him.
    pub fn step_force_fields(&self, player: Option<(PlayerHull, Vec3)>, dt: f32) -> Option<Vec3> {
        if self.barriers.volumes.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return None;
        }
        let (hull, mut velocity) = player?;
        let toucher = Toucher::player(player_entity_id(0), &hull);
        let mut touched = false;
        for live in self.live_force_fields() {
            if live.area.touches(&toucher) {
                velocity = live
                    .field
                    .step_velocity(live.direction, velocity, PLAYER_MASS, dt);
                touched = true;
            }
        }
        (touched && velocity.is_finite()).then_some(velocity)
    }

    /// Run the force fields for `dt` seconds against the free props (T09-380): a prop whose hulls'
    /// box meets a field's box is pushed by it and dragged, as its own body, over its mass.
    /// Part of [`Self::step_props`]. A prop at rest whose friction the push does not beat stays
    /// asleep; one that moves already, or that the push beats, keeps the velocity the field gives.
    pub(super) fn apply_force_fields_to_props(&mut self, dt: f32) {
        if self.barriers.volumes.is_empty()
            || self.props.is_empty()
            || !(dt.is_finite() && dt > 0.0)
        {
            return;
        }
        let fields = self.live_force_fields();
        if fields.is_empty() {
            return;
        }
        let mut pushed: Vec<(EntityId, f32, Vec<usize>)> = Vec::new();
        for prop in self.props.values() {
            if self.flow.hidden.contains(&prop.entity) || !self.prop_is_free(prop) {
                continue;
            }
            let Some(bounds) = bounds_of(prop.hulls()) else {
                continue;
            };
            let touching: Vec<usize> = fields
                .iter()
                .enumerate()
                .filter(|(_, f)| f.area.touches_box(bounds.min, bounds.max))
                .map(|(i, _)| i)
                .collect();
            if !touching.is_empty() {
                pushed.push((prop.entity, prop.mass, touching));
            }
        }
        for (id, mass, touching) in pushed {
            let weight = mass
                * self.gravity
                * (1.0 - self.props.get(&id).map_or(0.0, |p| self.prop_lift(p))).max(0.0);
            let asleep = self
                .props
                .get(&id)
                .is_none_or(|p| p.loose.is_none_or(|b| !b.is_awake()));
            let Some(body) = self.wake_prop(id) else {
                continue;
            };
            let before = body.velocity();
            let mut velocity = before;
            let mut strongest = 0.0_f32;
            for &i in &touching {
                let live = &fields[i];
                strongest = strongest.max(live.field.push(live.direction, before).length());
                velocity = live.field.step_velocity(live.direction, velocity, mass, dt);
            }
            if asleep && strongest <= FRICTION * weight {
                // Held by its friction: it does not start to slide.
                continue;
            }
            body.set_velocity(velocity);
        }
    }

    /// Run the force fields for `dt` seconds against the items (T09-395): an item that is not
    /// floating (`en_bNoGravity`: the category `item_no_gravity` is not met by a field) and not
    /// in a hand, whose hull a field's box touches, gets the push and the drag over its weight.
    /// One that lies on the floor and whose weight's friction the push does not beat stays; any
    /// other starts to move, whatever it was doing. Part of [`Self::step_items`].
    pub(super) fn apply_force_fields_to_items(&mut self, dt: f32) {
        if self.barriers.volumes.is_empty()
            || self.items.is_empty()
            || !(dt.is_finite() && dt > 0.0)
        {
            return;
        }
        let fields = self.force_fields_now();
        if fields.is_empty() {
            return;
        }
        let gravity = self.gravity;
        for (&id, item) in &mut self.items {
            if item.no_gravity || self.picks.is_held(id) || self.flow.hidden.contains(&id) {
                continue;
            }
            let toucher = Toucher::puppet(id, &item.hull, item.position);
            let before = item.body.velocity();
            let Some(velocity) =
                LiveField::velocity_of(&fields, &toucher, force_fields::ITEM_MASS, before, dt)
            else {
                continue;
            };
            if !item.body.is_awake() {
                let strongest = fields
                    .iter()
                    .filter(|f| f.area.touches(&toucher))
                    .map(|f| f.field.push(f.direction, before).length())
                    .fold(0.0_f32, f32::max);
                if !force_fields::beats_floor_friction(
                    strongest,
                    force_fields::ITEM_MASS,
                    gravity,
                    0.0,
                ) {
                    continue;
                }
            }
            item.body.set_velocity(velocity);
        }
    }

    /// Run the force fields for `dt` seconds against the projectiles in the air (T09-395,
    /// T09-415): every one but a homing one that steers ([`ProjectileWorld::push_free`]) is
    /// pushed and dragged over its body's mass when it is inside a field's box.
    ///
    /// [`ProjectileWorld::push_free`]: crate::projectile::ProjectileWorld::push_free
    pub fn push_projectiles(&self, projectiles: &mut crate::projectile::ProjectileWorld, dt: f32) {
        if self.barriers.volumes.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let fields = self.force_fields_now();
        if fields.is_empty() {
            return;
        }
        projectiles.push_free(|at, velocity, mass| {
            let mass = if mass > 0.0 {
                mass
            } else {
                force_fields::PROJECTILE_MASS
            };
            LiveField::velocity_at(&fields, at, mass, velocity, dt)
        });
    }

    /// Run the force fields for `dt` seconds against the pieces of broken models (T09-415): the
    /// pieces that collide with everything (`debris_with_all`) and have a mass
    /// ([`Debris::push`]). The pieces are presentation, so this is for who keeps them.
    pub fn push_debris(&self, debris: &mut Debris, dt: f32) {
        if self.barriers.volumes.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let fields = self.force_fields_now();
        if fields.is_empty() {
            return;
        }
        debris.push(self.gravity, |at, velocity, mass| {
            let toucher = Toucher::point(player_entity_id(0), at, false);
            let after = LiveField::velocity_of(&fields, &toucher, mass, velocity, dt)?;
            let strongest = fields
                .iter()
                .filter(|f| f.area.touches(&toucher))
                .map(|f| f.field.push(f.direction, velocity).length())
                .fold(0.0_f32, f32::max);
            Some((after, strongest))
        });
    }

    /// Run the force fields for `dt` seconds against the corpses (T09-395: the category `corpse`
    /// is met by a field): a corpse inside a field's box is pushed and dragged over its weight
    /// and drifts the way the push takes it, with its hit volumes. One that lies on the floor
    /// is held by the friction of its weight (less what the water under it carries) unless the
    /// push beats it, and one that has left the field is not moved on (**stand-in**: the
    /// body is not stopped by walls). Part of [`Self::tick_corpses`].
    pub(super) fn apply_force_fields_to_corpses(&mut self, dt: f32) {
        if self.barriers.volumes.is_empty()
            || self.corpses.is_empty()
            || !(dt.is_finite() && dt > 0.0)
        {
            return;
        }
        let fields = self.force_fields_now();
        if fields.is_empty() {
            return;
        }
        let gravity = self.gravity;
        let mut shifts = Vec::new();
        for (index, corpse) in self.corpses.iter().enumerate() {
            let height = (corpse.sink_depth * 2.0).max(0.1);
            let middle = corpse.position + Vec3::Y * (height * 0.5);
            let toucher = Toucher::point(corpse.entity, middle, false);
            let before = corpse.drift;
            let Some(velocity) =
                LiveField::velocity_of(&fields, &toucher, force_fields::CORPSE_MASS, before, dt)
            else {
                shifts.push((index, Vec3::ZERO));
                continue;
            };
            let lift = self.fluid_at(corpse.position, height).map_or(0.0, |c| {
                crate::fluids::lift_in(
                    c.density,
                    c.height_ratio(corpse.position.y, height),
                    force_fields::CORPSE_DENSITY,
                )
                .min(1.0)
            });
            let strongest = fields
                .iter()
                .filter(|f| f.area.touches(&toucher))
                .map(|f| f.field.push(f.direction, before).length())
                .fold(0.0_f32, f32::max);
            if before == Vec3::ZERO
                && !force_fields::beats_floor_friction(
                    strongest,
                    force_fields::CORPSE_MASS,
                    gravity,
                    lift,
                )
            {
                continue;
            }
            shifts.push((index, velocity));
        }
        for (index, velocity) in shifts {
            let corpse = &mut self.corpses[index];
            corpse.drift = velocity;
            let shift = velocity * dt;
            if shift != Vec3::ZERO {
                corpse.position += shift;
                corpse.model_transform = Mat4::from_translation(shift) * corpse.model_transform;
                if let Some(body) = corpse.body.as_mut() {
                    for (at, _) in &mut body.volumes {
                        *at += shift;
                    }
                }
            }
        }
    }

    /// Start a flight for each walking puppet that a field lifts off the floor (T09-395): the
    /// push up on it, at rest, beats the pull of gravity on its mass. It then flies as a thrown
    /// puppet does ([`Self::step_flights`]), the field going on to act on it.
    pub(super) fn lift_puppets_off(&mut self) {
        if self.barriers.volumes.is_empty() || self.puppets.is_empty() {
            return;
        }
        let fields = self.force_fields_now();
        if fields.is_empty() {
            return;
        }
        let gravity = self.gravity;
        let lifted: Vec<EntityId> = self
            .puppets
            .iter()
            .filter(|(id, p)| {
                p.alive && p.present() && p.walks_on_ground() && !self.flights.contains_key(id)
            })
            .filter(|(id, p)| {
                let toucher = Toucher::puppet(**id, &p.hull, p.position);
                let mass = p.mass.unwrap_or(PLAYER_MASS).max(1.0);
                fields.iter().filter(|f| f.area.touches(&toucher)).any(|f| {
                    force_fields::lifts_off(f.field.push(f.direction, Vec3::ZERO), mass, gravity)
                })
            })
            .map(|(&id, _)| id)
            .collect();
        for id in lifted {
            // A velocity that is not zero starts the arc at the next step.
            self.launch_puppet(id, Vec3::Y * 1.0e-2, false);
        }
    }

    /// The fields that push now, for a body to be run through [`LiveField::velocity_of`].
    pub(super) fn force_fields_now(&self) -> Vec<LiveField> {
        if self.barriers.volumes.is_empty() {
            return Vec::new();
        }
        self.live_force_fields()
    }
}

#[cfg(test)]
impl GameplayWorld {
    /// Give the force field `id` of a world made without a level file its volume.
    pub(crate) fn insert_force_field(&mut self, id: EntityId, field: ForceField) {
        self.barriers.volumes.insert(id, field);
    }
}

/// A field that pushes now, in the world.
pub(super) struct LiveField {
    area: TriggerArea,
    direction: Vec3,
    field: ForceField,
}

impl LiveField {
    /// What the fields among `fields` that touch `toucher` leave a body of `mass` kilograms that
    /// moves at `velocity` with after `dt` seconds (T09-380: a thrown puppet in the air); `None`
    /// when none touches it. A puppet that walks is not swept along (its legs hold it against a
    /// push the player's own walk beats, [`GameplayWorld::step_force_fields`]); one that has
    /// left the floor flies, and the field acts on it as on any body.
    pub(super) fn velocity_of(
        fields: &[Self],
        toucher: &Toucher,
        mass: f32,
        velocity: Vec3,
        dt: f32,
    ) -> Option<Vec3> {
        let mut touched = false;
        let mut velocity = velocity;
        for live in fields.iter().filter(|f| f.area.touches(toucher)) {
            velocity = live.field.step_velocity(live.direction, velocity, mass, dt);
            touched = true;
        }
        (touched && velocity.is_finite()).then_some(velocity)
    }
}

impl LiveField {
    /// [`Self::velocity_of`] for a body that is one point (a projectile).
    pub(super) fn velocity_at(
        fields: &[Self],
        at: Vec3,
        mass: f32,
        velocity: Vec3,
        dt: f32,
    ) -> Option<Vec3> {
        Self::velocity_of(
            fields,
            &Toucher::point(player_entity_id(0), at, false),
            mass,
            velocity,
            dt,
        )
    }
}

#[cfg(test)]
#[path = "entities_force_fields_tests.rs"]
mod tests;
