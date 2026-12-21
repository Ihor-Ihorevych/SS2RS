//! The level's bouncers run against the player and the puppets (roadmap T09-166; the rules are
//! [`crate::bouncers`]). A child of `entities`.
//!
//! A bouncer's volume is its own primitive hull, and one a mover carries moves (and turns its
//! launch direction) with it. The player's new velocity is handed back to the play session,
//! which sets it; a puppet that walks the level is thrown on an arc ([`super::flight`]).

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};

use super::hazard_glue::{number, primitive_hull};
use super::{GameplayWorld, player_entity_id, transform_matrix};
use crate::bouncers::Bouncer;
use crate::player_hull::PlayerHull;
use crate::triggers::Toucher;
use ss2_physics::controller::AirControl;

/// The three numbers of a vector member of a record.
fn vector(record: &Record, owner: &str, name: &str) -> Option<Vec3> {
    let RecordValue::Struct(members) = record.find(&MemberKey::named(owner, name))? else {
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
    (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
}

/// `ep_pdPrimitive`: the primitive's kind and its three sizes.
fn primitive_of(record: &Record) -> Option<(i64, [f32; 3])> {
    let RecordValue::Struct(members) =
        record.find(&MemberKey::named("CBouncerProperties", "ep_pdPrimitive"))?
    else {
        return None;
    };
    let n: Vec<f32> = members
        .iter()
        .filter_map(|m| match &m.value {
            RecordValue::Float(f) => Some(*f as f32),
            RecordValue::Int(i) => Some(*i as f32),
            _ => None,
        })
        .collect();
    (n.len() == 4).then(|| (n[0] as i64, [n[1], n[2], n[3]]))
}

impl GameplayWorld {
    /// Read the level's bouncers (`CBouncerEntity`): their volumes (the hull object of the file
    /// when the pad has one, else the properties' primitive), launch directions and numbers.
    pub(super) fn collect_bouncers(
        &mut self,
        wld: Option<&ss2_sim::wld_records::ParsedWld<'_>>,
        records: &[Record],
        report: &SpawnReport,
    ) {
        let pads: Vec<(&Record, EntityId)> = records
            .iter()
            .zip(&report.entities)
            .filter(|(r, _)| r.class == "CBouncerEntity")
            .filter_map(|(r, &(_, id))| Some((r, id?)))
            .collect();
        if pads.is_empty() {
            return;
        }
        let decoded = wld.map(|w| &w.decoded);
        for (record, id) in pads {
            let hull = match (
                record.find(&MemberKey::named("CBouncerEntity", "en_hhu")),
                &decoded,
            ) {
                (Some(RecordValue::Ref(Some(hull))), Some(decoded)) => {
                    primitive_hull(decoded, *hull)
                }
                _ => None,
            };
            let (kind, sizes, offset) = match (hull, primitive_of(record)) {
                (Some(hull), _) => hull,
                (None, Some((kind, sizes))) => (kind, sizes, Mat4::IDENTITY),
                (None, None) => continue,
            };
            let Some(world_direction) = vector(record, "CBouncerEntity", "en_vBounceDir") else {
                continue;
            };
            let rotation = self.model.world_transform(id).map_or(Quat::IDENTITY, |t| {
                let [x, y, z, w] = t.rotation;
                Quat::from_xyzw(x, y, z, w).normalize()
            });
            let rotation = if rotation.is_finite() {
                rotation
            } else {
                Quat::IDENTITY
            };
            let entity = |name: &str| number(record, "CBouncerEntity", name);
            let mut bouncer = Bouncer::new(
                kind,
                sizes,
                offset,
                rotation.inverse() * world_direction,
                entity("en_fBounceSpeed"),
            );
            bouncer.normal = entity("en_fNormalComponentMultiplier");
            bouncer.parallel = entity("en_fParallelComponentMultiplier");
            bouncer.max_exit = entity("en_fMaxExitSpeed");
            bouncer.ignore_period = entity("en_fIgnoreSameEntityPeriod");
            // The air window the pad hands over (T07-089); a record without a number keeps the
            // ordinary one.
            let air = |name: &str, or: f32| match record
                .find(&MemberKey::named("CBouncerEntity", name))
            {
                Some(RecordValue::Float(v)) => *v as f32,
                Some(RecordValue::Int(v)) => *v as f32,
                _ => or,
            };
            bouncer.air_control = AirControl {
                period: air("en_fAirControlTime", bouncer.air_control.period),
                factor: air("en_fAirControlFactor", bouncer.air_control.factor),
                velocity_multiplier: air(
                    "en_fAirControlVelocityMultiplier",
                    bouncer.air_control.velocity_multiplier,
                ),
            };
            // A pad that is not auto-activated has no hull until a script activates it.
            bouncer.active = entity("en_bAutoActivated") != 0.0 && entity("en_bActive") != 0.0;
            if bouncer.local_direction.is_finite()
                && bouncer.speed.is_finite()
                && bouncer.normal.is_finite()
                && bouncer.parallel.is_finite()
            {
                // A cap that is not a number caps nothing.
                if bouncer.max_exit.is_nan() || bouncer.max_exit <= 0.0 {
                    bouncer.max_exit = f32::INFINITY;
                }
                self.bouncers.insert(id, bouncer);
            }
        }
    }

    /// The level's bouncers, with the entity each belongs to.
    pub fn bouncers(&self) -> impl Iterator<Item = (EntityId, &Bouncer)> + '_ {
        self.bouncers.iter().map(|(&id, b)| (id, b))
    }

    /// Where the bouncer `id` stands now (model to world), for a tool or a test.
    #[must_use]
    pub fn bouncer_placement(&self, id: EntityId) -> Option<Mat4> {
        self.model
            .world_transform(id)
            .ok()
            .map(|t| transform_matrix(&t))
    }

    /// The direction the bouncer `id` throws along now, in the world, as a unit vector.
    #[must_use]
    pub fn bounce_direction(&self, id: EntityId) -> Option<Vec3> {
        let bouncer = self.bouncers.get(&id)?;
        let t = self.model.world_transform(id).ok()?;
        let [x, y, z, w] = t.rotation;
        let rotation = Quat::from_xyzw(x, y, z, w).normalize();
        let direction = if rotation.is_finite() {
            rotation * bouncer.local_direction
        } else {
            bouncer.local_direction
        };
        direction.try_normalize()
    }

    /// Run the bouncers for `dt` seconds against every puppet's hull and, when given, the player's
    /// (its hull and its velocity). A puppet that walks the level is thrown on its arc; the
    /// player's new velocity and the air window of the pad that threw it, if one did, are returned
    /// for the play session to set (T07-089).
    pub fn step_bouncers(
        &mut self,
        player: Option<(PlayerHull, Vec3)>,
        dt: f32,
    ) -> Option<(Vec3, AirControl)> {
        let team: Vec<_> = player.map(|(hull, v)| (0, hull, v)).into_iter().collect();
        self.step_bouncers_team(&team, dt)
            .into_iter()
            .next()
            .map(|(_, v, air)| (v, air))
    }

    /// [`Self::step_bouncers`] for every player of a team: `players` are `(slot, hull, velocity)`;
    /// what comes back is who was thrown, with the new velocity and air window (T08-041).
    pub fn step_bouncers_team(
        &mut self,
        players: &[(u32, PlayerHull, Vec3)],
        dt: f32,
    ) -> Vec<(u32, Vec3, AirControl)> {
        if self.bouncers.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return Vec::new();
        }
        self.bounce_clock += f64::from(dt);
        let now = self.bounce_clock;
        let mut touchers: Vec<Toucher> = players
            .iter()
            .map(|(slot, hull, _)| Toucher::player(player_entity_id(*slot), hull))
            .collect();
        touchers.extend(
            self.puppets
                .values()
                .filter(|p| {
                    p.present() && p.walks_on_ground() && !self.flights.contains_key(&p.entity)
                })
                .map(|p| Toucher::puppet(p.entity, &p.hull, p.position)),
        );
        let mut thrown_players: Vec<(u32, Vec3, AirControl)> = Vec::new();
        let mut thrown_puppets = Vec::new();
        for (&id, bouncer) in &mut self.bouncers {
            if self.flow.hidden.contains(&id) || !bouncer.active {
                continue;
            }
            let Ok(placement) = self.model.world_transform(id) else {
                continue;
            };
            let [x, y, z, w] = placement.rotation;
            let rotation = Quat::from_xyzw(x, y, z, w).normalize();
            let placement = transform_matrix(&placement);
            let direction = if rotation.is_finite() {
                rotation * bouncer.local_direction
            } else {
                bouncer.local_direction
            };
            for toucher in &touchers {
                if !bouncer.touches(placement, toucher) || !bouncer.throw(toucher.entity, now) {
                    continue;
                }
                if toucher.is_player {
                    let Some((slot, _, v)) = players
                        .iter()
                        .find(|(slot, _, _)| player_entity_id(*slot) == toucher.entity)
                    else {
                        continue;
                    };
                    thrown_players.retain(|(s, _, _)| s != slot);
                    thrown_players.push((
                        *slot,
                        bouncer.exit_velocity(direction, *v),
                        bouncer.thrown_air_control(),
                    ));
                } else {
                    // T09-253: the puppet's own velocity (what it moved over the last tick) is
                    // the one the normal and parallel multipliers act on.
                    let own = self
                        .puppets
                        .get(&toucher.entity)
                        .map_or(Vec3::ZERO, |p| p.velocity);
                    thrown_puppets.push((
                        toucher.entity,
                        bouncer.exit_velocity(direction, own),
                        bouncer.thrown_air_control(),
                    ));
                }
            }
        }
        for (id, velocity, air) in thrown_puppets {
            self.throw_puppet(id, velocity, air);
        }
        thrown_players.retain(|(_, v, _)| v.is_finite());
        thrown_players
    }

    /// `Activate` and `Deactivate` of a bouncer: the pad gets its hull, or loses it.
    pub(super) fn bouncer_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
    ) -> Option<crate::macros::ActionOutcome> {
        let on = match name {
            "Activate" => true,
            "Deactivate" => false,
            _ => return None,
        };
        if targets.is_empty() || !targets.iter().all(|t| self.bouncers.contains_key(t)) {
            return None;
        }
        for t in targets {
            if let Some(b) = self.bouncers.get_mut(t) {
                b.active = on;
            }
        }
        Some(crate::macros::ActionOutcome::Done)
    }
}

#[cfg(test)]
impl GameplayWorld {
    /// Put a bouncer into a world made without a level file: a record-less entity `id` carries it.
    pub(crate) fn insert_bouncer(&mut self, id: EntityId, bouncer: Bouncer) {
        self.bouncers.insert(id, bouncer);
    }
}

#[cfg(test)]
#[path = "entities_bouncers_tests.rs"]
mod tests;
