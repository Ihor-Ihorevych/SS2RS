//! The level's killers and freezing zones (roadmap T09-142; the rules are [`crate::hazards`]):
//! read from the level, followed where a mover carries them, and run against the player and the
//! puppets; and its water (T07-018, [`crate::fluids`]). A child of `entities`.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_meta::{Decoded, Value};
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};

use super::{GameplayWorld, KILL_SENTINEL, player_entity_id, player_slot_of, transform_matrix};
use crate::fluids::{self, Fluid};
use crate::hazards::{Killer, Zone, is_freezing};
use crate::player_hull::PlayerHull;
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::triggers::Toucher;
use ss2_physics::controller::FluidColumn;

/// **Stand-ins** for a swimmer without a water record: the speed a diver swims up at, metres per
/// second, and how fast it gets to it, metres per second squared.
const DIVE_RISE: f32 = 2.0;
const DIVE_ACCELERATION: f32 = 10.0;

/// What the killers did in one step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KillerHits {
    /// The damage the player took from them, in order: the amount and its type.
    pub player: Vec<(f32, DamageType)>,
    /// How many puppets they killed.
    pub puppets_killed: usize,
}

/// A killer's primitive hull: its kind, sizes and placement in the killer's own.
pub(super) fn primitive_hull(decoded: &Decoded, id: u32) -> Option<(i64, [f32; 3], Mat4)> {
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

/// The numbers of a value, in order, however deep its structures go (a `Box3f` of two vectors).
pub(super) fn numbers(value: &Value, out: &mut Vec<f32>) {
    match value {
        Value::Struct(s) => s.values.iter().for_each(|v| numbers(v, out)),
        other => {
            if let Some(n) = other.as_f64() {
                out.push(n as f32);
            }
        }
    }
}

/// A fluid hull (`CFluidHull`): its box and its density. The hull sits where its entity does:
/// its saved world placement (`CAspect.7`) is the entity's, parent included, in all 23 retail
/// fluids. Its other saved placement (`CAspect.4`) is relative to the parent, so for the three
/// fluids that have one (`1_5_city_suburbs`, `6_1_compound`, `dm_cockaleekie`) it is not the
/// place of the water.
fn fluid_hull(decoded: &Decoded, id: u32) -> Option<Fluid> {
    let object = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .find(|o| o.id == id)?;
    let hull = object.value.as_struct()?;
    let density = decoded.types.member(hull, "CFluidHull", "1")?.as_f64()? as f32;
    let mut corners = Vec::new();
    numbers(decoded.types.member(hull, "CFluidHull", "3")?, &mut corners);
    let [x0, y0, z0, x1, y1, z1] = corners[..] else {
        return None;
    };
    Some(Fluid {
        min: Vec3::new(x0.min(x1), y0.min(y1), z0.min(z1)),
        max: Vec3::new(x0.max(x1), y0.max(y1), z0.max(z1)),
        density,
        damping: decoded
            .types
            .member(hull, "CFluidHull", "2")
            .and_then(|v| v.as_f64())
            .map_or(0.85, |v| v as f32),
    })
}

pub(super) fn number(record: &Record, owner: &str, name: &str) -> f32 {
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
        wld: Option<&ss2_sim::wld_records::ParsedWld<'_>>,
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
        if !spawned().any(|(r, _)| r.class == "SKillerEntity" || r.class == "CFluidEntity") {
            return;
        }
        let Some(decoded) = wld.map(|w| &w.decoded) else {
            return;
        };
        // T07-018: the water. `CFluidEntity.1` is its fluid hull.
        for (record, id) in spawned() {
            if record.class != "CFluidEntity" {
                continue;
            }
            let Some(RecordValue::Ref(Some(hull))) =
                record.find(&MemberKey::named("CFluidEntity", "1"))
            else {
                continue;
            };
            if let Some(fluid) = fluid_hull(decoded, *hull) {
                self.fluids.insert(id, fluid);
            }
        }
        for (record, id) in spawned() {
            if record.class != "SKillerEntity" {
                continue;
            }
            let Some(RecordValue::Ref(Some(hull))) =
                record.find(&MemberKey::named("SKillerEntity", "en_hhu"))
            else {
                continue;
            };
            // The placement saved with the hull is no offset from the killer: it repeats the
            // killer's own place (in the world, or on what carries it), and the original puts the
            // hull where the entity stands. Added to it, a killer in the world stood twice as far
            // from the origin (T09-711: the pit of `1_6` killed nobody).
            let Some((kind, sizes, _)) = primitive_hull(decoded, *hull) else {
                continue;
            };
            let mut killer = Killer::new(kind, sizes);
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

    /// The level's water (T07-018), each box with the model-to-world matrix of its entity now
    /// (the world's origin for water put in without a level file).
    pub fn fluids(&self) -> impl Iterator<Item = (EntityId, &Fluid, Mat4)> + '_ {
        self.fluids.iter().map(|(&id, fluid)| {
            let placement = self
                .model
                .world_transform(id)
                .map_or(Mat4::IDENTITY, |p| transform_matrix(&p));
            (id, fluid, placement)
        })
    }

    /// The water a body standing at `feet`, `height` tall, is in (T07-018): of the boxes over
    /// its feet, the one with the highest surface that reaches it.
    #[must_use]
    pub fn fluid_at(&self, feet: Vec3, height: f32) -> Option<FluidColumn> {
        if self.fluids.is_empty() {
            return None;
        }
        fluids::column_over(
            self.fluids()
                .map(|(_, fluid, placement)| (fluid, placement)),
            feet,
            height,
        )
    }

    /// How an upright box `height` tall standing at `feet` is in the level's fluids
    /// ([`fluids::box_in`]).
    #[must_use]
    pub fn soak_at(&self, feet: Vec3, height: f32) -> Option<fluids::Soak> {
        if self.fluids.is_empty() {
            return None;
        }
        let boxes = self.fluids().map(|(_, fluid, at)| (fluid, at));
        fluids::box_in(boxes, feet, height)
    }

    /// Let the level's fluids lift and slow the projectiles that fall, over `dt` (T07-067,
    /// [`crate::projectile::ProjectileWorld::soak_falling`]).
    pub fn soak_projectiles(
        &self,
        projectiles: &mut crate::projectile::ProjectileWorld,
        gravity: Vec3,
        dt: f32,
    ) {
        if self.fluids.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let water: Vec<_> = self
            .fluids()
            .map(|(_, fluid, placement)| (fluid, placement))
            .collect();
        projectiles.soak_falling(
            |centre, radius| fluids::ball_in(water.iter().copied(), centre, radius),
            gravity,
            dt,
        );
    }

    /// How deep in water the living puppet `id` stands (T07-065): the fraction of its hull under
    /// the surface, as the player's walker measures it. `None` out of any water (or for no such puppet).
    #[must_use]
    pub fn puppet_wading(&self, id: EntityId) -> Option<fluids::Wading> {
        let puppet = self.puppet(id)?;
        let feet = puppet.position + Vec3::Y * puppet.hull.bottom;
        let height = (puppet.hull.top - puppet.hull.bottom).max(0.0);
        let column = self.fluid_at(feet, height)?;
        Some(fluids::Wading {
            surface: column.surface,
            ratio: column.ratio(feet.y, puppet.hull.radius, height),
        })
    }

    /// Measure how deep in water each living puppet that may swim (`MA_SWIM`) or has a breath limit
    /// stands and keep it as its [`crate::entities::PuppetRuntime::fluid`] (T09-098, T09-410): the
    /// swim and dive poses, the water medium and its records and the drowning follow from it. Only
    /// a swimmer's medium changes with the water ([`crate::motion::Motion::water_pose`]); a level
    /// with no water measures nothing. A living swimmer in a water pose is handed to its
    /// [`crate::ground::Ground`], where the water's lift holds it (T09-411).
    pub fn step_fluid_contacts(&mut self) {
        let wet = !self.fluids.is_empty();
        let contacts: Vec<(EntityId, crate::motion::FluidContact)> = self
            .puppets
            .values()
            .filter(|p| {
                p.keep_breath.is_some()
                    || (p.motion.is_some() && p.abilities() & crate::motion::MA_SWIM != 0)
            })
            .map(|p| {
                let contact = if wet && p.present() {
                    let feet = p.position + Vec3::Y * p.hull.bottom;
                    let height = (p.hull.top - p.hull.bottom).max(0.0);
                    self.fluid_at(feet, height)
                        .map_or_else(Default::default, |c| crate::motion::FluidContact {
                            ratio: c.ratio(feet.y, p.hull.radius, height),
                            density: c.density,
                            afloat: matches!(
                                p.ground.footing(),
                                crate::ground::Footing::Floating { .. }
                            ),
                        })
                } else {
                    crate::motion::FluidContact::default()
                };
                (p.entity, contact)
            })
            .collect();
        for (id, contact) in contacts {
            let damping = self
                .puppet(id)
                .filter(|_| contact.ratio > 0.0)
                .and_then(|p| {
                    let feet = p.position + Vec3::Y * p.hull.bottom;
                    self.soak_at(feet, (p.hull.top - p.hull.bottom).max(0.0))
                });
            if let Some(puppet) = self.puppets.get_mut(&id) {
                puppet.fluid = contact;
                let pose = puppet
                    .water_pose()
                    .filter(|_| puppet.alive && puppet.present());
                let water = pose.map(|pose| {
                    let env = puppet
                        .motion
                        .as_ref()
                        .and_then(|m| m.environment(ss2_format_cb::Medium::Water));
                    let rnd = crate::enemy_attacks::deterministic_unit(puppet.entity);
                    crate::ground::Immersion {
                        ratio: contact.ratio,
                        density: contact.density,
                        damping: damping.map_or(0.0, |s| s.damping),
                        diving: pose == crate::motion::WaterPose::Dive,
                        rise: env.map_or(DIVE_RISE, |e| e.speed.blend(rnd)),
                        acceleration: env.map_or(DIVE_ACCELERATION, |e| e.acceleration),
                        drive: None,
                        bed: None,
                    }
                });
                puppet.ground.set_water(water);
            }
        }
    }

    /// One step of `dt` seconds of the puppets' breath (T09-410, `puppet-legged-diving.md` section
    /// 2), by the player's rules ([`fluids::Breath`]) with the puppet's own period and nominal
    /// health: it says the dive's scheme sounds, and after its breath is used up the water hurts it
    /// by the ordinary damage rule, from nobody. The caller settles the dead ([`Self::sync_deaths`]).
    /// The bubbles and `Drown` effects are queued for the presentation ([`Self::take_water_fx`]); the looped
    /// `Diving` sound is the app's, while [`fluids::Breath::is_under`] holds.
    pub fn step_puppet_breath(&mut self, dt: f32) {
        for puppet in self.puppets.values_mut() {
            let Some(period) = puppet.keep_breath else {
                continue;
            };
            if !(puppet.alive && puppet.present()) {
                puppet.breath.reset();
                continue;
            }
            let events = puppet
                .breath
                .step(puppet.fluid.ratio, dt, period, puppet.max_health);
            let inhale = events.surfaced.map(fluids::Inhale::event);
            let said = [
                events.dived.then_some("DiveIn"),
                events.surfaced.map(|_| "DiveOut"),
                inhale,
                events.bubbles.then_some("UnderWaterBubbles"),
                events.warning.then_some("Drown"),
            ];
            for event in said.into_iter().flatten() {
                puppet.actions.say(crate::action_run::SoundRequest {
                    entity: puppet.entity,
                    position: puppet.position,
                    scheme_id: event.to_owned(),
                    params_path: puppet.model_params().map(str::to_owned),
                });
            }
            if let Some(params_path) = puppet.model_params() {
                let eye = puppet.eye_point(crate::ai::AiProfile::default().eye_height);
                let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
                for drown in [
                    events.bubbles.then_some(false),
                    events.warning.then_some(true),
                ]
                .into_iter()
                .flatten()
                {
                    if self.water_fx.len() >= crate::combat_fx::MAX_QUEUED {
                        self.water_fx.remove(0);
                    }
                    self.water_fx.push(crate::combat_fx::PuppetWater {
                        params_path: params_path.to_owned(),
                        drown,
                        position: eye,
                        rotation,
                    });
                }
            }
            if let Some(amount) = events.drowning {
                puppet.receive_damage(DamageHit {
                    impulse: None,
                    amount,
                    damage_type: DamageType::Drowning,
                    dealer: crate::projectile::NO_DEALER,
                    direction: Vec3::ZERO,
                    point: puppet.position,
                });
            }
        }
    }

    /// The effects of puppets under water since the last call, oldest first (presentation only).
    pub fn take_water_fx(&mut self) -> Vec<crate::combat_fx::PuppetWater> {
        std::mem::take(&mut self.water_fx)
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

    /// Kill the puppets that fell out of the level: every one whose feet are below `floor` dies of
    /// the abyss ([`crate::play::FALL_LIMIT`] under the level; a walking player goes by the
    /// enemy heights instead, T09-794), and the caller settles the dead ([`Self::sync_deaths`]) so that the scripts that wait
    /// for a group to be killed get their event (T09-660: a zombie that fell through a gap in the
    /// collision kept `AllKilled` from ever coming). Returns how many it killed. **Stand-in**,
    /// broader than the original, which removes by height only the puppets of evil-limited
    /// spawners, outside the level's enemy heights ([`Self::remove_lost_enemies`], T09-794); this
    /// applies the player's rule to every puppet. One that has fallen farther than any level is deep dies too
    /// (T09-876): some levels have a part so far down that the first limit is never met.
    pub fn kill_fallen_puppets(&mut self, floor: f32) -> usize {
        let mut killed = 0;
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let lost = puppet.ground.fallen(puppet.position.y) > crate::ground::FALL_GIVE_UP / 2.0;
            if lost || puppet.position.y < floor || !puppet.position.is_finite() {
                let hit = DamageHit {
                    impulse: None,
                    amount: KILL_SENTINEL,
                    damage_type: DamageType::Abyss,
                    dealer: puppet.target_id(),
                    direction: Vec3::ZERO,
                    point: puppet.position,
                };
                // T09-928: a registered boss ignores an instant kill, but the scripts wait for its death.
                let boss = std::mem::take(&mut puppet.script.boss);
                killed += usize::from(puppet.receive_damage(hit));
                puppet.script.boss = boss;
            }
        }
        killed
    }

    /// Run the killers for `dt` seconds against every puppet's hull and, when given, the
    /// player's. Puppets are damaged here (the caller settles the dead, [`Self::sync_deaths`]);
    /// what the player took is returned for the caller's damage pipeline.
    pub fn step_killers(&mut self, player: Option<PlayerHull>, dt: f32) -> KillerHits {
        let players: Vec<(u32, PlayerHull)> = player.into_iter().map(|h| (0, h)).collect();
        let (hurt, puppets_killed) = self.step_killers_team(&players, dt);
        KillerHits {
            player: hurt.into_iter().map(|(_, a, t)| (a, t)).collect(),
            puppets_killed,
        }
    }

    /// [`Self::step_killers`] for several players (T08-035): `players` are the slots and hulls
    /// that can be hurt; what each took comes back with its slot, with how many puppets died.
    pub fn step_killers_team(
        &mut self,
        players: &[(u32, PlayerHull)],
        dt: f32,
    ) -> (Vec<(u32, f32, DamageType)>, usize) {
        let mut hits = KillerHits::default();
        let mut hurt: Vec<(u32, f32, DamageType)> = Vec::new();
        if self.killers.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return (hurt, 0);
        }
        self.hazard_clock += f64::from(dt);
        let now = self.hazard_clock;
        let mut touchers: Vec<Toucher> = players
            .iter()
            .map(|(slot, hull)| Toucher::player(player_entity_id(*slot), hull))
            .collect();
        touchers.extend(
            self.puppets
                .values()
                .filter(|p| p.present())
                .map(|p| Toucher::puppet(p.entity, &p.hull, p.position)),
        );
        // T09-318: nobody else. The original's category of a killer's hull meets the characters
        // and the player only (`wld-physics.md`): props, items, the scenery and the dead pass.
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
                    if let Some(slot) = player_slot_of(toucher.entity) {
                        hurt.push((slot, amount, damage_type));
                    }
                } else if let Some(puppet) = self
                    .puppets
                    .get_mut(&toucher.entity)
                    .filter(|p| p.present())
                {
                    let hit = DamageHit {
                        impulse: None,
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
            killer.forget(|id| player_slot_of(id).is_some() || puppets.contains_key(&id));
        }
        (hurt, hits.puppets_killed)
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

    /// Put water into a world made without a level file, at the world's origin, under `id`.
    pub(crate) fn insert_fluid(&mut self, id: EntityId, fluid: Fluid) {
        self.fluids.insert(id, fluid);
    }
}

#[cfg(test)]
#[path = "entities_hazards_tests.rs"]
mod tests;
