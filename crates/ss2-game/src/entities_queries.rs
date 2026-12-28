//! Script *query and state* functions on the entities this engine already has (roadmap T09-076):
//! the health getters, the distance between two entities, the group (container) helpers, and the
//! two puppet flags `ReportDamage` and `BeInvulnerable` — each answered on [`GameplayWorld`] by
//! `WorldHost::call`/`WorldHost::action` (`crate::entities_macros`) through
//! [`GameplayWorld::query_call`] and [`GameplayWorld::state_action`].
//!
//! Read from the original (`Sam2Game.dll`'s `CPuppetEntity`/`CPlayerPuppetEntity`/
//! `CStaticModelEntity`/`CLocatorEntity`, `Engine.dll`'s `mac*` helper functions) as a reference
//! per `BRIEF_COMMON.md`; written fresh here.
//!
//! ## What each one answers
//!
//! * `macGetHealth` is the puppet's current health (an integer in the original; this engine's
//!   `f32` health is rounded **up**, so a puppet that is still alive never reads 0 and a dead one
//!   never reads above 0). The player answers its own vitals. A **dormant spawner template** (a
//!   placed puppet the original never boots, `crate::entities::is_dormant_template`) has no
//!   runtime here and answers 0 — its health member is only filled when the puppet boots. An
//!   entity that no longer exists (a puppet that died and was removed) is a null handle in the
//!   original; it reads 0 too, so a script's "health under half" comparison on a corpse is true.
//! * `macGetNominalHealth` is the health the puppet was made with (`PuppetRuntime::max_health`;
//!   the original reads the `.ep` parameters, defaulting to 100 when there are none) — the player
//!   is a fixed 100; a template answers its own record's health; a vanished entity 0.
//! * `macGetDistance(a, b)` is the straight-line distance between the two entities' placements,
//!   or **-1.0 when either handle is null** (checked against the constant the original returns).
//! * `macGetMembersCount`/`macGetMemberIndex`/`macIsMember`/`macGetMember`/`macAddToGroup`/
//!   `macRemoveFromGroup` work on a value that is one entity, a group or nothing. `macAddToGroup`
//!   appends each member of the second operand the result does not already hold;
//!   `macRemoveFromGroup` removes the first match of each member of the second operand by moving
//!   the **last element into the hole** (the original does exactly that, so the order a script
//!   later iterates in is the same).
//! * `macGetViewAngle(a, b)` (T09-020c) is where `b` is seen from `a` in `a`'s own frame:
//!   heading (positive to the left) and pitch in degrees, as a vector whose third part is 0;
//!   `macGetX`/`macGetY`/`macGetZ` read one part of a vector and `macLenV3f` its length.
//!   `macGetLinearVelocity` of a generic motor is the speed of the prop it slides.
//! * `GetAbsPlacement` of an entity, `macV3f`, `macQ`, `macQV`, `macGetV` and `macGetQ`
//!   (T09-020g): placements as a rotation and a position ([`MacroValue::Placement`]).
//! * `macDivI`/`macModI` (T09-020g): C's integer quotient and remainder (towards zero); 0 for a
//!   zero divisor, where the original faults.
//! * `BeInvulnerable` and `macSetHealth` of a player (T09-773) reach the session: the flag is kept
//!   with the world, the health is applied to his vitals (0 or less kills).
//! * `BeInvulnerable(flag)` sets (flag missing or non-zero) or clears the puppet's invulnerable
//!   bit; while it is set, [`crate::entities::PuppetRuntime`] ignores every hit except the
//!   instant-kill amount. `ReportDamage()` arms a **one-shot**: the next hit that takes health
//!   off sends the scripts a `Damaged` event from that puppet and disarms (a script re-arms it
//!   from its own handler).
//!
//! ## Not modelled
//!
//! A query on a class without an implementation here stays unsupported and counted.

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{EntityId, World};

use super::GameplayWorld;
use crate::macros::{ActionOutcome, MacroValue};
use crate::triggers::GameEvent;

/// The damage amount the original treats as "kill outright" (`i32::MAX`): an invulnerable puppet
/// still takes it.
pub const INSTAKILL_DAMAGE: f32 = i32::MAX as f32;

/// The player's nominal (full) health (`CPlayerPuppetEntity::GetNominalHealth` is a constant).
const PLAYER_NOMINAL_HEALTH: i64 = 100;

/// What `macGetDistance` answers when either entity is gone (`-1.0`, read from the original).
const NO_DISTANCE: f64 = -1.0;

/// The sine of the pitch above which (or below its negative) `macGetViewAngle` gives no heading.
const STRAIGHT_UP: f32 = 0.99;

/// An integer health from this engine's float one: up, so alive means at least 1.
fn health_int(h: f32) -> i64 {
    if h.is_finite() { h.ceil() as i64 } else { 0 }
}

impl GameplayWorld {
    /// Whether `id` is an entity of a puppet class that exists in the model but has no runtime
    /// (a dormant spawner template: the original never boots it).
    fn is_dormant_puppet(&self, id: EntityId) -> bool {
        let world = self.model.world();
        world
            .class_of(id)
            .is_ok_and(|c| world.registry().is_a(c, self.classes.puppet))
            && !self.puppets.contains_key(&id)
    }

    /// Whether `id` still exists in the entity model (a destroyed puppet does not).
    /// What `macIsSinglePlayer` answers: the session says it before the scripts run (T09-855).
    pub(crate) fn set_single_player(&mut self, single: bool) {
        self.single_player = single;
    }

    #[cfg(test)]
    pub(crate) fn single_player(&self) -> bool {
        self.single_player
    }

    fn exists(&self, id: EntityId) -> bool {
        self.model.world().class_of(id).is_ok()
    }

    /// Whether a script's handle to `id` no longer resolves: the entity was destroyed (a dead
    /// puppet, a prop that was removed). A player is always there.
    #[must_use]
    pub(super) fn is_gone(&self, id: EntityId) -> bool {
        !id.is_null() && super::player_slot_of(id).is_none() && !self.exists(id)
    }

    /// `macGetHealth` of `id` (module docs): `None` only for an id that is not a puppet, a player
    /// or a vanished entity (so the caller counts it unsupported).
    #[must_use]
    pub fn script_health(&self, id: EntityId) -> Option<i64> {
        if let Some(p) = self.players.get(&id) {
            return Some(health_int(p.health));
        }
        if let Some(p) = self.puppets.get(&id) {
            return Some(health_int(p.health));
        }
        if self.is_dormant_puppet(id) || !self.exists(id) {
            return Some(0);
        }
        None
    }

    /// `macGetNominalHealth` of `id` (module docs).
    #[must_use]
    pub fn script_nominal_health(&self, id: EntityId) -> Option<i64> {
        if self.players.contains_key(&id) {
            return Some(PLAYER_NOMINAL_HEALTH);
        }
        if let Some(p) = self.puppets.get(&id) {
            return Some(health_int(p.max_health));
        }
        if self.is_dormant_puppet(id) {
            return Some(health_int(self.property_f32(id, "health")));
        }
        if !self.exists(id) {
            return Some(0);
        }
        None
    }

    /// `macGetDistance(a, b)` (module docs): the distance between the two placements, -1 when
    /// either entity has no placement (null handle, or gone).
    #[must_use]
    pub fn script_distance(&self, a: Option<EntityId>, b: Option<EntityId>) -> f64 {
        let at = |e: Option<EntityId>| e.and_then(|e| self.entity_position(e));
        match (at(a), at(b)) {
            (Some(a), Some(b)) => f64::from((b - a).length()),
            _ => NO_DISTANCE,
        }
    }

    /// `macGetViewAngle(from, to)` (T09-020c; `Engine.dll`'s helper read as a reference): where
    /// `to` is seen from `from`, in `from`'s own frame, as a heading and a pitch in degrees. The
    /// heading is positive to the left (forward is -Z) and 0 when `to` is straight above or
    /// below; both are 0 when either handle is null.
    #[must_use]
    pub fn view_angle(&self, from: Option<EntityId>, to: Option<EntityId>) -> [f32; 2] {
        let (Some(from), Some(to)) = (from, to) else {
            return [0.0; 2];
        };
        let (Some(at), Some(target), Some(turn)) = (
            self.entity_position(from),
            self.entity_position(to),
            self.entity_rotation(from),
        ) else {
            return [0.0; 2];
        };
        let local = turn.inverse() * (target - at).normalize_or_zero();
        let pitch = local.y.clamp(-1.0, 1.0).asin();
        let heading = if local.y.abs() > STRAIGHT_UP {
            0.0
        } else {
            (-local.x).atan2(-local.z)
        };
        [heading.to_degrees(), pitch.to_degrees()]
    }

    /// How an entity is turned: a puppet as it is drawn, anything else as the model has it.
    fn entity_rotation(&self, id: EntityId) -> Option<Quat> {
        if let Some(puppet) = self.puppets.get(&id) {
            return Some(puppet.model_transform.to_scale_rotation_translation().1);
        }
        let [x, y, z, w] = self.model.world_transform(id).ok()?.rotation;
        Some(Quat::from_xyzw(x, y, z, w).normalize())
    }

    /// An entity's placement from the entity model itself: what the live rosters do not own
    /// (static models, templates, markers, …). `None` for an id the model does not hold.
    pub(super) fn model_position(&self, id: EntityId) -> Option<Vec3> {
        let t = self.model.world_transform(id).ok()?;
        Some(Vec3::from_array(t.translation))
    }

    /// The query functions of the module docs, or `None` when `name` is none of them (or the
    /// receiver is not an entity this slice can answer for) — `WorldHost::call` then goes on to
    /// its other answers and finally counts the call unsupported.
    pub(super) fn query_call(
        &self,
        target: &MacroValue,
        name: &str,
        args: &[MacroValue],
    ) -> Option<MacroValue> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
        match name {
            // T09-195: who took the item (T08-055: the seat that did).
            "GetPicker" => {
                let item = target.entity()?;
                if self.picked_items.contains(&item) {
                    let slot = self.picked_by.get(&item).copied().unwrap_or(0);
                    Some(MacroValue::Entity(super::player_entity_id(slot)))
                } else {
                    self.items.contains_key(&item).then_some(MacroValue::Null)
                }
            }
            // T09-246 (`CPlayerPuppetEntity::GetCustomData`): the number scripts keep on it, 0 at first.
            "GetCustomData" => {
                let id = target.entity()?;
                Some(MacroValue::Int(
                    self.custom_data.get(&id).copied().unwrap_or(0),
                ))
            }
            "macGetHealth" => self.script_health(target.entity()?).map(MacroValue::Int),
            // T09-168 (`CPuppetEntity::macGetPrimaryAmmo`, `…Secondary…`): -1 is no limit.
            "macGetPrimaryAmmo" | "macGetSecondaryAmmo" => {
                let slot = usize::from(name == "macGetSecondaryAmmo");
                let puppet = self.puppets.get(&target.entity()?)?;
                Some(MacroValue::Int(puppet.script.ammo[slot].unwrap_or(-1)))
            }
            "macGetNominalHealth" => self
                .script_nominal_health(target.entity()?)
                .map(MacroValue::Int),
            // T09-020b: the static models that break.
            "IsDestroyed" | "GetLastDamage" | "GetLastDamager"
                if target
                    .entity()
                    .is_some_and(|id| self.static_breakable(id).is_some()) =>
            {
                self.scenery_call(target.entity()?, name)
            }
            // T09-020e (`CPuppetEntity::GetLastDamage`): what the last hit that hurt it took.
            "GetLastDamage"
                if target
                    .entity()
                    .is_some_and(|id| self.puppets.contains_key(&id)) =>
            {
                let puppet = self.puppets.get(&target.entity()?)?;
                Some(MacroValue::Int(puppet.script.last_damage))
            }
            "IsDestroyed" => {
                // `CPuppetEntity::IsDestroyed` is "not alive"; a dormant template never lived.
                let id = target.entity()?;
                let destroyed = if let Some(p) = self.puppets.get(&id) {
                    !p.alive
                } else if self.is_dormant_puppet(id) {
                    true
                } else if let Some(p) = self.players.get(&id) {
                    !p.alive
                } else if let Some(p) = self.props.get(&id) {
                    // `CPropEntity::IsDestroyed`: its last phase has broken.
                    p.destroyed
                } else if !self.exists(id) {
                    // A puppet that died is gone from the model at once here (the original
                    // keeps the entity until its body is cleared away).
                    true
                } else if self.is_static_model(id) {
                    // `CStaticModelEntity::IsDestroyed` of one that cannot break (it is not on
                    // the roster of [`Self::static_breakable`]): its model is the one it was
                    // placed with and it has no destruction record, so it stands.
                    false
                } else {
                    return None;
                };
                Some(MacroValue::Bool(destroyed))
            }
            "macGetDistance" => Some(MacroValue::Float(
                self.script_distance(arg(0).entity(), arg(1).entity()),
            )),
            // T09-020c: the arena of `3_5` turns the boss towards what is in its way.
            "macGetViewAngle" => {
                let [h, p] = self.view_angle(arg(0).entity(), arg(1).entity());
                Some(MacroValue::Position([h, p, 0.0]))
            }
            "macGetX" | "macGetY" | "macGetZ" => {
                let MacroValue::Position(v) = arg(0) else {
                    return Some(MacroValue::Float(0.0));
                };
                let i = usize::from(name == "macGetY") + 2 * usize::from(name == "macGetZ");
                Some(MacroValue::Float(f64::from(v[i])))
            }
            "macLenV3f" => {
                let MacroValue::Position(v) = arg(0) else {
                    return Some(MacroValue::Float(0.0));
                };
                Some(MacroValue::Float(f64::from(Vec3::from_array(v).length())))
            }
            // T09-020g: placements and vectors (the boss chapter of `7_7_mental` puts the
            // player's fighter in front of the Pyramid).
            "GetAbsPlacement" => {
                let id = target.entity()?;
                let position = self.entity_position(id)?;
                let rotation = self
                    .model
                    .world_transform(id)
                    .map_or([0.0, 0.0, 0.0, 1.0], |t| t.rotation);
                Some(MacroValue::Placement {
                    rotation,
                    position: position.to_array(),
                })
            }
            "macV3f" => {
                let f = |i: usize| arg(i).number().unwrap_or(0.0) as f32;
                Some(MacroValue::Position([f(0), f(1), f(2)]))
            }
            "macQ" => {
                let f = |i: usize| (arg(i).number().unwrap_or(0.0) as f32).to_radians();
                Some(MacroValue::Placement {
                    rotation: euler_rotation(f(0), f(1), f(2)),
                    position: [0.0; 3],
                })
            }
            "macQV" => {
                let rotation = match arg(0) {
                    MacroValue::Placement { rotation, .. } => rotation,
                    _ => [0.0, 0.0, 0.0, 1.0],
                };
                let position = match arg(1) {
                    MacroValue::Position(v) | MacroValue::Placement { position: v, .. } => v,
                    _ => [0.0; 3],
                };
                Some(MacroValue::Placement { rotation, position })
            }
            "macGetV" => Some(match arg(0) {
                MacroValue::Placement { position, .. } | MacroValue::Position(position) => {
                    MacroValue::Position(position)
                }
                _ => MacroValue::Position([0.0; 3]),
            }),
            "macGetQ" => Some(MacroValue::Placement {
                rotation: match arg(0) {
                    MacroValue::Placement { rotation, .. } => rotation,
                    _ => [0.0, 0.0, 0.0, 1.0],
                },
                position: [0.0; 3],
            }),
            // T09-020g: integer division and remainder, truncated towards zero as C's; the
            // original faults on a zero divisor, here it gives 0.
            "macDivI" | "macModI" => {
                let int = |v: &MacroValue| v.number().map_or(0, |n| n as i32);
                let (a, b) = (int(&arg(0)), int(&arg(1)));
                let value = match (b, name == "macModI") {
                    (0, _) => 0,
                    (_, true) => a.wrapping_rem(b),
                    (_, false) => a.wrapping_div(b),
                };
                Some(MacroValue::Int(i64::from(value)))
            }
            "macGetLinearVelocity" => self
                .motor_velocity(target.entity()?)
                .map(|v| MacroValue::Position(v.to_array())),
            "macGetMembersCount" => Some(MacroValue::Int(arg(0).entities().len() as i64)),
            "macGetMemberIndex" => {
                let group = arg(0).entities();
                let index = arg(1)
                    .entity()
                    .and_then(|o| group.iter().position(|&g| g == o));
                Some(MacroValue::Int(index.map_or(-1, |i| i as i64)))
            }
            "macIsMember" => {
                let group = arg(0).entities();
                Some(MacroValue::Bool(
                    arg(1).entity().is_some_and(|o| group.contains(&o)),
                ))
            }
            "macGetMember" => {
                let group = arg(0).entities();
                let member = arg(1)
                    .number()
                    .filter(|i| *i >= 0.0)
                    .and_then(|i| group.get(i as usize).copied());
                Some(member.map_or(MacroValue::Null, MacroValue::Entity))
            }
            "macAddToGroup" => Some(MacroValue::Entities(group_add(
                arg(0).entities(),
                &arg(1).entities(),
            ))),
            "macRemoveFromGroup" => Some(MacroValue::Entities(group_remove(
                arg(0).entities(),
                &arg(1).entities(),
            ))),
            _ => None,
        }
    }

    /// `ReportDamage`/`BeInvulnerable` (module docs) on `targets`, or `None` when `name` is
    /// neither or some target is a class this slice has no state for.
    pub(super) fn state_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        match name {
            "ReportDamage" => {
                let takes = |w: &Self, t: EntityId| {
                    w.puppets.contains_key(&t)
                        || w.is_dormant_puppet(t)
                        || w.is_static_model(t)
                        || w.props.contains_key(&t)
                        || w.players.contains_key(&t)
                };
                if !targets.iter().all(|&t| takes(self, t)) {
                    return None;
                }
                for &t in targets {
                    if self.players.contains_key(&t) {
                        // T09-772: told by [`Self::sync_player`].
                        self.player_reports.insert(t);
                    } else if let Some(p) = self.puppets.get_mut(&t) {
                        p.report_damage = true;
                    } else if let Some(prop) = self.props.get_mut(&t) {
                        // T09-166: a prop (`5_1_village`'s bridge arm) tells its first hit.
                        prop.report = true;
                    } else {
                        self.damage_reports.insert(t);
                        self.report_static_damage(t);
                    }
                }
                Some(ActionOutcome::Done)
            }
            // T09-027a (`CPuppetEntity::macSetHealth`): the health and the most it can have.
            "macSetHealth" => {
                if !targets
                    .iter()
                    .all(|&t| self.puppets.contains_key(&t) || super::player_slot_of(t).is_some())
                {
                    return None;
                }
                let health = args.first().and_then(MacroValue::number)? as f32;
                for &t in targets {
                    // T09-773: a player is a puppet too; his vitals are the session's.
                    if let Some(slot) = super::player_slot_of(t) {
                        self.script_sets_player_health(slot, health);
                        continue;
                    }
                    if let Some(p) = self.puppets.get_mut(&t) {
                        p.health = health;
                        p.max_health = health;
                        // The parameter file's health, resolved later, must not undo it.
                        p.script.health_set = true;
                    }
                }
                Some(ActionOutcome::Done)
            }
            // T09-255 (`CPuppetEntity::PlaySound(sound, volume, pitch, pitch variation)`): the
            // character's voice plays the file once from where it stands. Volume is held to
            // 0..1; left out, the volume and the pitch are 1 and the variation 0. A script that
            // gives no sound (or one that is not a file) plays nothing.
            "PlaySound" => {
                if !targets.iter().all(|&t| self.puppets.contains_key(&t)) {
                    return None;
                }
                let number = |i: usize, default: f32| {
                    args.get(i)
                        .and_then(MacroValue::number)
                        .map_or(default, |v| v as f32)
                };
                let (volume, pitch, variation) = (
                    number(1, 1.0).clamp(0.0, 1.0),
                    number(2, 1.0),
                    number(3, 0.0),
                );
                if let Some(sound) = args.first().and_then(MacroValue::as_str) {
                    for &t in targets {
                        let Some(p) = self.puppets.get(&t) else {
                            continue;
                        };
                        let position = p.position;
                        self.sounds.push(crate::world_sounds::WorldSound::Voice {
                            entity: t,
                            sound: sound.to_owned(),
                            position,
                            volume,
                            pitch,
                            variation,
                        });
                    }
                }
                Some(ActionOutcome::Done)
            }
            // T09-246 (`CPlayerPuppetEntity::SetCustomData`).
            "SetCustomData" => {
                let value = args.first().and_then(MacroValue::number)? as i64;
                for &t in targets {
                    self.custom_data.insert(t, value);
                }
                Some(ActionOutcome::Done)
            }
            // T09-168 (`CPuppetEntity::macSetPrimaryAmmo`, `…Secondary…`, `macSetMaxAltitude`):
            // the shots its fire keys have left (below 0: no limit) and the height it climbs to.
            "macSetPrimaryAmmo" | "macSetSecondaryAmmo" | "macSetMaxAltitude" => {
                if !targets.iter().all(|&t| self.puppets.contains_key(&t)) {
                    return None;
                }
                let value = args.first().and_then(MacroValue::number)?;
                for &t in targets {
                    let Some(p) = self.puppets.get_mut(&t) else {
                        continue;
                    };
                    match name {
                        "macSetMaxAltitude" => p.script.max_altitude = Some(value as f32),
                        _ => {
                            let slot = usize::from(name == "macSetSecondaryAmmo");
                            let shots = value as i64;
                            p.script.ammo[slot] = (shots >= 0).then_some(shots);
                        }
                    }
                }
                Some(ActionOutcome::Done)
            }
            "BeInvulnerable" => {
                if !targets.iter().all(|&t| {
                    self.puppets.contains_key(&t)
                        || self.is_dormant_puppet(t)
                        || super::player_slot_of(t).is_some()
                }) {
                    return None;
                }
                // A missing argument is "on"; a given one is its truth value.
                let on = args.first().is_none_or(MacroValue::truthy);
                for &t in targets {
                    if let Some(slot) = super::player_slot_of(t) {
                        self.script_sets_player_invulnerable(slot, on);
                        continue;
                    }
                    if let Some(p) = self.puppets.get_mut(&t) {
                        p.invulnerable = on;
                    }
                }
                Some(ActionOutcome::Done)
            }
            _ => None,
        }
    }

    pub(super) fn is_static_model(&self, id: EntityId) -> bool {
        let world = self.model.world();
        world
            .class_of(id)
            .is_ok_and(|c| world.registry().is_a(c, self.classes.static_model))
    }

    /// Entities a script asked to report damage on that have no puppet runtime to arm (static
    /// models, dormant templates): recorded state only, module docs.
    pub fn damage_reports(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.damage_reports.iter().copied()
    }

    /// Whether the next hit on `id` is told to the scripts (`ReportDamage` was asked for and no
    /// hit has come since).
    #[must_use]
    pub fn tells_next_hit(&self, id: EntityId) -> bool {
        self.puppets.get(&id).is_some_and(|p| p.report_damage)
            || self.props.get(&id).is_some_and(|p| p.report)
            || self.static_tells_next_hit(id)
    }

    /// Send the `Damaged` event of every puppet whose armed [`crate::entities::PuppetRuntime::
    /// report_damage`] fired since the last tick (in entity order), so a script handler on it
    /// runs this tick. Called first in [`GameplayWorld::think_triggers`].
    pub(super) fn flush_damage_reports(&mut self) {
        let fired: Vec<EntityId> = self
            .puppets
            .iter_mut()
            .filter(|(_, p)| p.damaged_pending)
            .map(|(&id, p)| {
                p.damaged_pending = false;
                id
            })
            .collect();
        let hurt_props: Vec<EntityId> = self
            .props
            .iter_mut()
            .filter_map(|(&id, p)| std::mem::take(&mut p.damaged).then_some(id))
            .collect();
        for id in fired
            .into_iter()
            .chain(self.take_damaged_scenery())
            .chain(hurt_props)
        {
            self.triggers.send_after(
                GameEvent::Named {
                    name: "Damaged".into(),
                    object: Some(id),
                },
                0.0,
                super::TRIGGER_TICK_HZ,
            );
        }
    }
}

/// `macAddToGroup(a, b)`: `a`'s members, then each member of `b` not already in the result.
/// `macQ(heading, pitch, banking)` in radians as a rotation (x, y, z, w): the heading about the
/// vertical axis, then the pitch about the turned side axis, then the banking about the turned
/// forward axis (the order of the engine's Euler angles; only the identity is used by a retail
/// script, the order of the other two is a reading).
fn euler_rotation(heading: f32, pitch: f32, banking: f32) -> [f32; 4] {
    (Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(banking))
        .normalize()
        .to_array()
}

fn group_add(mut result: Vec<EntityId>, b: &[EntityId]) -> Vec<EntityId> {
    for &x in b {
        if !result.contains(&x) {
            result.push(x);
        }
    }
    result
}

/// `macRemoveFromGroup(a, b)`: for each member of `b`, the first match in `a` is replaced by the
/// last element and the group shrinks by one (module docs on the order).
fn group_remove(mut result: Vec<EntityId>, b: &[EntityId]) -> Vec<EntityId> {
    for x in b {
        if let Some(i) = result.iter().position(|g| g == x) {
            result.swap_remove(i);
        }
    }
    result
}

#[cfg(test)]
#[path = "entities_queries_tests.rs"]
mod tests;
