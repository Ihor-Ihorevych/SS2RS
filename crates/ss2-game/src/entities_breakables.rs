//! Static models that break (T09-163): houses, palms, rocks and the rest of the level's scenery
//! whose model has destruction data (`docs/re/destruction.md`,
//! `docs/re/worldcontent-models-props.md` section 2.4, checked against the game module).
//!
//! * **Who can be hurt.** A static model whose model has a destruction configuration with custom
//!   data. The damage rule is the props' ([`crate::props`]: body type table, global multipliers,
//!   the 0.15 s accumulation); `macDisableKickingDamage`, `macDisableNonKickingDamage` and
//!   `macDisableKickedDestructionCascading` narrow it, and `ReportDamage` sends one `Damaged`.
//! * **A break** (`CBaseEntity::Destroy`, then `ExecuteDestruction`): the `Destroyed` event, the
//!   static models parented to it break too, then, unless the record says "Disable destruction",
//!   the death spawner fires and the model goes one phase on: to its substitute, or away. A kick,
//!   a cut, crushing, a shockwave or the abyss takes it through every phase.
//! * **What the world sees.** A baked placement is [`ss2_world::scene::Breakable`]: its triangles
//!   leave the static world and the next phase's come ([`GameplayWorld::settle_scenery`]),
//!   and the app draws the phase [`GameplayWorld::broken_scenery`] names. A placement the scene
//!   set apart (a script's or a mover's) shows the part of its phase (`entities_mover_parts`).
//!
//! * **A model that only tells of a hit (T09-261).** `ReportDamage` works on every static model, whether it can break
//!   or not (the rabbit targets of `1_5`, the doll of `4_1`, the switch of `7_3`): `OnReceiveDamage` notes the hit and
//!   sends `Damaged` before it asks for destruction data. A blast reaches only what has such data
//!   (`CanReceiveRangeDamage`). One that cannot break joins the roster when a script first asks
//!   ([`GameplayWorld::take_unheard_statics`]), with one phase that never ends.
//!
//! * **The owner's departure (T09-611).** The retail data lets rockets, grenades and cannon balls
//!   break houses, towers and walls. The owner does not want the *player* to be able to, so what
//!   the player deals (his shots, grenades, rockets, blasts, kicks: every hit whose dealer is
//!   [`PLAYER_TARGET`]) does not count against [`is_architecture_model`] models
//!   ([`PLAYER_FIRE_SPARES_ARCHITECTURE`]). Scripts, enemies and the small things are as in the original.
//!
//! **Stand-ins:** the departure above; a blast measures its distance to the box around the model; a phase after the
//! first is drawn without a lightmap and at rest (a palm's stump does not sway).

use std::collections::BTreeMap;
use std::ops::Range;

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::ColliderId;
use ss2_render_api::Aabb;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};

use super::GameplayWorld;
use crate::macros::{ActionOutcome, MacroValue};
use crate::play::PLAYER_TARGET;
use crate::projectile::{DamageHit, DamageTarget, TargetId};
use crate::props::{self, Accumulator, PhaseData};
use crate::spawn_shapes::Placement;

/// **Departure from the original (T09-611), the one switch.** `true`: the player's own fire does
/// no damage to the architecture models ([`is_architecture_model`]); `false`: the retail rule, a
/// house takes what the data says. Not what the original does: the owner's order.
pub const PLAYER_FIRE_SPARES_ARCHITECTURE: bool = true;

/// The folders under an `architecture` model folder whose models are buildings and walls: a
/// folder's name starts with one of these. (A folder of debris is not.)
const ARCHITECTURE_KINDS: [&str; 8] = [
    "house",
    "building",
    "tower",
    "wall",
    "ruin",
    "pillar",
    "skull_house",
    "base",
];

/// Whether a model is a house, a building, a tower, a wall, a ruin or a pillar: the model sits in a
/// folder of that kind directly under a folder called `architecture` (as
/// `.../Architecture/House_04/house.mdl`). Props, barrels, crates, glass, palms, trees, rocks,
/// lamps, fences, wells and doors are not (T09-611).
#[must_use]
pub fn is_architecture_model(model: &str) -> bool {
    let mut parts = model.split(['/', '\\']);
    parts.any(|p| p.eq_ignore_ascii_case("architecture"))
        && parts.next().is_some_and(|folder| {
            let folder = folder.to_ascii_lowercase();
            !folder.contains("debri")
                && ARCHITECTURE_KINDS
                    .iter()
                    .any(|kind| folder.starts_with(kind))
        })
}

/// Whether the departure spares a model from a hit: the switch is on, the model is architecture
/// and the player dealt it. `switch` is [`PLAYER_FIRE_SPARES_ARCHITECTURE`] (a parameter for the tests).
fn spares_from_player(switch: bool, model: &str, dealer: TargetId) -> bool {
    switch && dealer == PLAYER_TARGET && is_architecture_model(model)
}

/// What the level's scene says about one static model that can break.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StaticSetup {
    /// The entity's serial in the level file.
    pub serial: u32,
    /// The models it goes through, its own first ([`props::destruction_chain`]).
    pub phases: Vec<PhaseData>,
    /// The box around each phase's model, in the world.
    pub bounds: Vec<Aabb>,
    /// The static world's triangles of each phase; empty for a placement the scene set apart.
    pub triangles: Vec<Range<u32>>,
    /// Its place in [`ss2_world::scene::LevelScene::breakables`].
    pub scene_index: Option<usize>,
    /// Its size factor, for the effects of a break.
    pub stretch: f32,
}

impl StaticSetup {
    /// The setup of a model that cannot break, for a script that asks to hear of a hit (T09-261): `triangles` of the
    /// static world are its own, none for a placement the scene set apart.
    #[must_use]
    pub fn telling(serial: u32, model: &str, bounds: Aabb, triangles: Range<u32>) -> Self {
        Self {
            serial,
            phases: vec![PhaseData {
                model: model.into(),
                custom: None,
                breaks: false,
            }],
            bounds: vec![bounds],
            triangles: vec![triangles],
            scene_index: None,
            stretch: 1.0,
        }
    }

    fn only_tells(&self) -> bool {
        matches!(self.phases.as_slice(), [only] if !only.breaks && only.custom.is_none())
    }
}

#[cfg(test)]
impl StaticSetup {
    /// A model of the entity of `serial` that leaves nothing when destroyed and takes no hits.
    pub(crate) fn vanishing(serial: u32) -> Self {
        Self {
            serial,
            phases: vec![PhaseData {
                model: "model.mdl".into(),
                custom: None,
                breaks: true,
            }],
            bounds: vec![Aabb::new(Vec3::ZERO, Vec3::ZERO)],
            triangles: Vec::new(),
            scene_index: None,
            stretch: 1.0,
        }
    }
}

thread_local! {
    /// T08-055: the seat being stepped, which a hit on a static model cannot carry itself (a
    /// [`DamageHit`] names the shared player dealer only). The step is single-threaded.
    static ACTING_SLOT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The seat whose turn it is, for a hit that names the shared player dealer only.
pub(super) fn acting_seat() -> u32 {
    ACTING_SLOT.with(std::cell::Cell::get)
}

impl GameplayWorld {
    /// Name `seat` as whoever the next hits of the player's dealer come from; answers the one
    /// named before. The session's turn itself ([`Self::set_acting_slot`]) is not changed.
    pub(crate) fn acting_seat_now() -> u32 {
        acting_seat()
    }

    pub(crate) fn blame_seat(seat: u32) -> u32 {
        ACTING_SLOT.with(|c| c.replace(seat))
    }

    /// T08-055: the seat whose turn it is; picks and hits from now on are credited to it.
    pub fn set_acting_slot(&mut self, slot: u32) {
        self.acting_slot = slot;
        ACTING_SLOT.with(|c| c.set(slot));
    }

    /// T08-063: the seat of the screen this world is heard on (a session sets it with its local player).
    pub fn set_local_slot(&mut self, slot: u32) {
        self.local_slot = slot;
    }

    /// The seat whose turn it is ([`Self::set_acting_slot`]).
    #[must_use]
    pub fn acting_slot(&self) -> u32 {
        self.acting_slot
    }
}

/// One static model that can break.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct StaticBreakable {
    /// The entity.
    pub entity: EntityId,
    pub(super) setup: StaticSetup,
    /// How many phases are gone.
    phase: usize,
    accumulator: Accumulator,
    /// A hit or a script destroyed it and the break is not made yet: whether every phase goes.
    pending: Option<bool>,
    placement: Placement,
    /// "Disable destruction" of the record.
    disabled: bool,
    no_kick: bool,
    only_kick: bool,
    no_cascade: bool,
    /// `ReportDamage`: the next damage sends `Damaged`.
    report: bool,
    damaged: bool,
    /// T09-020b: the amount of the last hit as it came in (`GetLastDamage`) and who dealt it
    /// (`GetLastDamager`).
    last_damage: f32,
    last_damager: Option<TargetId>,
    /// T08-055: the seat that dealt it, when the dealer is the player (all seats share one dealer id).
    #[serde(default)]
    last_damager_slot: u32,
}

impl StaticBreakable {
    /// How many of its phases are gone: 0 as placed.
    #[must_use]
    pub fn phase(&self) -> usize {
        self.phase
    }

    /// Whether nothing is left of it.
    #[must_use]
    pub fn gone(&self) -> bool {
        self.phase >= self.setup.phases.len()
    }

    /// The model it shows, if anything is left.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.setup.phases.get(self.phase).map(|p| p.model.as_str())
    }

    /// The models of all its phases, as placed first.
    pub fn models(&self) -> impl Iterator<Item = &str> + '_ {
        self.setup.phases.iter().map(|p| p.model.as_str())
    }

    /// Whether it cannot break and is here only to tell of a hit (module docs).
    fn only_tells(&self) -> bool {
        self.setup.only_tells()
    }

    /// `IsDestroyed` (`CStaticModelEntity::IsDestroyed`): nothing is left of it, or it stands as a
    /// model that cannot break any more in place of the one placed.
    #[must_use]
    pub fn is_destroyed(&self) -> bool {
        self.setup
            .phases
            .get(self.phase)
            .is_none_or(|p| !p.breaks && self.phase > 0)
    }

    /// Whether a hit does anything to it.
    #[must_use]
    pub fn damageable(&self) -> bool {
        self.setup
            .phases
            .get(self.phase)
            .is_some_and(|p| p.custom.is_some())
    }

    /// Who dealt the last hit (`GetLastDamager`).
    #[must_use]
    pub fn last_damager(&self) -> Option<TargetId> {
        self.last_damager
    }

    /// The box around what is there (the last one once nothing is).
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        let last = self.setup.bounds.len().saturating_sub(1);
        self.setup
            .bounds
            .get(self.phase.min(last))
            .copied()
            .unwrap_or_else(|| Aabb::new(self.placement.position, self.placement.position))
    }

    fn nearest(&self, to: Vec3) -> Vec3 {
        let b = self.bounds();
        to.clamp(b.min, b.max)
    }

    /// The collider id its set-apart boxes carry.
    pub(super) fn collider(&self) -> ColliderId {
        ColliderId(self.entity.to_u64())
    }

    /// The changes of the static world from phase `from` to what it is now.
    fn triangle_changes(&self, from: usize, out: &mut Vec<(Range<u32>, bool)>) {
        for (phase, solid) in [(from, false), (self.phase, true)] {
            if let Some(range) = self.setup.triangles.get(phase)
                && !range.is_empty()
            {
                out.push((range.clone(), solid));
            }
        }
    }
}

impl DamageTarget for StaticBreakable {
    fn target_id(&self) -> TargetId {
        TargetId(self.entity.to_u64() + 1)
    }

    fn collider_id(&self) -> ColliderId {
        self.collider()
    }

    fn owns_triangle(&self, triangle: u32) -> bool {
        self.setup
            .triangles
            .get(self.phase)
            .is_some_and(|r| r.contains(&triangle))
    }

    fn position(&self) -> Vec3 {
        self.bounds().center()
    }

    fn blast_distance(&self, centre: Vec3) -> f32 {
        (self.nearest(centre) - centre).length()
    }

    fn blast_points_at(&self, centre: Vec3) -> Vec<Vec3> {
        vec![self.nearest(centre)]
    }

    /// The nearest of its one blast point: the default's list is not made for each kicker and each model (T03-100).
    fn kick_point_at(&self, centre: Vec3) -> Vec3 {
        self.nearest(centre)
    }

    fn takes_area_damage(&self) -> bool {
        self.damageable()
    }

    /// Scenery is nobody's foe: no homing, no serious bomb.
    fn is_enemy_of_player(&self) -> bool {
        false
    }

    fn stops_beam(&self) -> bool {
        !self
            .setup
            .phases
            .get(self.phase)
            .and_then(|p| p.custom.as_ref())
            .is_some_and(|c| c.health >= 0)
    }

    fn piercing_resilience(&self, dealer: TargetId) -> Option<f32> {
        let model = &self.setup.phases.first()?.model;
        if spares_from_player(PLAYER_FIRE_SPARES_ARCHITECTURE, model, dealer) {
            return None;
        }
        let health = self.setup.phases.get(self.phase)?.custom.as_ref()?.health;
        (health >= 0).then_some(health as f32)
    }

    /// `CStaticModelEntity::OnReceiveDamage` (module docs). Never a kill. The hit is noted
    /// (`GetLastDamage`, `GetLastDamager`, `ReportDamage`) whether or not the model can be hurt.
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        if self.gone() {
            return false;
        }
        let kick = props::damage_raw(hit.damage_type) == 7;
        if (kick && self.no_kick) || (!kick && self.only_kick) {
            return false;
        }
        self.last_damage = hit.amount;
        self.last_damager = Some(hit.dealer);
        self.last_damager_slot = ACTING_SLOT.with(std::cell::Cell::get);
        if std::mem::take(&mut self.report) {
            self.damaged = true;
        }
        // T09-611: the player's fire does not hurt a house (the hit is noted above, as for any
        // model; only the damage is not counted).
        if self.setup.phases.first().is_some_and(|first| {
            spares_from_player(PLAYER_FIRE_SPARES_ARCHITECTURE, &first.model, hit.dealer)
        }) {
            return false;
        }
        let Some(custom) = self
            .setup
            .phases
            .get(self.phase)
            .and_then(|p| p.custom.clone())
        else {
            return false;
        };
        let applied = props::applied_damage(
            hit.amount,
            hit.damage_type,
            custom.body_type,
            hit.dealer == PLAYER_TARGET,
        );
        if self.accumulator.receive(applied, custom.health) {
            let every = props::breaks_every_phase(hit.damage_type) && !(kick && self.no_cascade);
            self.pending = Some(self.pending.unwrap_or(false) || every);
        }
        false
    }
}

/// What the records say about the static models, kept for the scene's registration.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Scenery {
    pub(super) roster: BTreeMap<EntityId, StaticBreakable>,
    /// Records with "Disable destruction".
    disabled: Vec<EntityId>,
    /// The static world's triangles of those, in order (T09-740).
    unbreakable: Vec<Range<u32>>,
    /// The static models parented to a static model.
    children: BTreeMap<EntityId, Vec<EntityId>>,
    death_spawners: BTreeMap<EntityId, EntityId>,
    /// Static models off the roster that a script asked to tell of a hit (T09-261).
    unheard: Vec<EntityId>,
    /// Changes of the static world the physics has not taken.
    changes: Vec<(Range<u32>, bool)>,
    revision: u64,
}

impl Scenery {
    /// Whether `triangle` of the static world is a model's whose record says "Disable
    /// destruction".
    pub(super) fn never_breaks(&self, triangle: u32) -> bool {
        let next = self.unbreakable.partition_point(|r| r.end <= triangle);
        self.unbreakable
            .get(next)
            .is_some_and(|r| r.contains(&triangle))
    }

    /// Set the counter a renderer watches ([`GameplayWorld::scenery_revision`]).
    pub(super) fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
    }
}

impl GameplayWorld {
    /// The death spawners the static models name that have not broken yet.
    pub(super) fn scenery_death_spawners(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.scenery.death_spawners.values().copied()
    }

    /// Read what the static models' records say about breaking. Called by
    /// [`Self::spawn_records`], after the spawners are known.
    pub(super) fn collect_scenery(&mut self, records: &[Record], report: &SpawnReport) {
        let static_of: BTreeMap<u32, EntityId> = records
            .iter()
            .zip(&report.entities)
            .filter(|(r, _)| r.class == "CStaticModelEntity")
            .filter_map(|(r, &(_, id))| Some((r.id, id?)))
            .collect();
        for record in records {
            let Some(&id) = static_of.get(&record.id) else {
                continue;
            };
            if matches!(
                record.find(&MemberKey::named(
                    "CStaticModelProperties",
                    "ep_bDisableDestruction"
                )),
                Some(RecordValue::Int(v)) if *v != 0
            ) {
                self.scenery.disabled.push(id);
            }
            if let Some(&parent) = record.parent.and_then(|p| static_of.get(&p)) {
                self.scenery.children.entry(parent).or_default().push(id);
            }
            if let Some(RecordValue::Ref(Some(to))) = record.find(&MemberKey::named(
                "CStaticModelEntity",
                "en_henDeathSpawner",
            )) && let Some(&spawner) = self.entity_of_record.get(to)
                && self.spawner_setups.contains_key(&spawner)
            {
                self.scenery.death_spawners.insert(id, spawner);
            }
        }
    }

    /// Take over the static models that can break ([`StaticSetup`]); a serial the level has no
    /// static model for is ignored. Returns how many were taken.
    pub fn register_static_breakables(&mut self, setups: Vec<StaticSetup>) -> usize {
        let mut taken = 0;
        let mut looks = false;
        for setup in setups {
            let Some(&entity) = self.flow.static_serial.get(&setup.serial) else {
                continue;
            };
            let Ok(t) = self.model.world_transform(entity) else {
                continue;
            };
            let placement = Placement {
                rotation: Quat::from_array(t.rotation),
                position: Vec3::from_array(t.translation),
            };
            let disabled = self.scenery.disabled.contains(&entity);
            // A placement set apart shows the part of the phase its entity is at.
            let tells = setup.only_tells();
            if setup.scene_index.is_none() && !tells {
                let models = setup.phases.iter().map(|p| p.model.as_str());
                self.mover_parts.set_phases(entity, models);
            }
            self.scenery.roster.insert(
                entity,
                StaticBreakable {
                    entity,
                    setup,
                    phase: 0,
                    accumulator: Accumulator::FRESH,
                    pending: None,
                    placement,
                    disabled,
                    no_kick: false,
                    only_kick: false,
                    no_cascade: false,
                    report: self.damage_reports.contains(&entity),
                    damaged: false,
                    last_damage: 0.0,
                    last_damager: None,
                    last_damager_slot: 0,
                },
            );
            taken += 1;
            looks |= !tells;
        }
        // One that only tells of hits looks as it did.
        self.scenery.revision += u64::from(looks);
        taken
    }

    /// The serials of the static models off the roster that scripts asked to tell of a hit since the last call
    /// (T09-261): the session answers with [`StaticSetup::telling`].
    pub fn take_unheard_statics(&mut self) -> std::collections::BTreeSet<u32> {
        let asked = std::mem::take(&mut self.scenery.unheard);
        if asked.is_empty() {
            return std::collections::BTreeSet::new();
        }
        self.flow
            .static_serial
            .iter()
            .filter(|(_, id)| asked.contains(id))
            .map(|(&serial, _)| serial)
            .collect()
    }

    /// Take over which triangles of the static world belong to which static model (by the serial in
    /// the level file, in the order of the triangles): kept are those of the models whose record
    /// says "Disable destruction" (T09-740).
    pub fn register_static_owners(&mut self, owners: &[(u32, Range<u32>)]) {
        self.scenery.unbreakable = owners
            .iter()
            .filter(|(serial, _)| {
                self.flow
                    .static_serial
                    .get(serial)
                    .is_some_and(|id| self.scenery.disabled.contains(id))
            })
            .map(|(_, triangles)| triangles.clone())
            .collect();
    }

    /// The static model `id`, if it can break.
    #[must_use]
    pub fn static_breakable(&self, id: EntityId) -> Option<&StaticBreakable> {
        self.scenery.roster.get(&id).filter(|s| !s.only_tells())
    }

    /// Every static model that can break, in entity order.
    pub fn static_breakables(&self) -> impl Iterator<Item = &StaticBreakable> + '_ {
        self.scenery.roster.values().filter(|s| !s.only_tells())
    }

    /// The collider the boxes of static model `id` carry when it is hit as itself.
    pub(super) fn static_collider(&self, id: EntityId) -> Option<ColliderId> {
        self.scenery.roster.get(&id).map(StaticBreakable::collider)
    }

    /// How many phases of static model `id` are gone.
    pub(super) fn static_phase(&self, id: EntityId) -> usize {
        self.scenery.roster.get(&id).map_or(0, |s| s.phase)
    }

    /// A counter that changes whenever a static model changes its phase: a renderer rebuilds
    /// what it shows of them when it does.
    #[must_use]
    pub const fn scenery_revision(&self) -> u64 {
        self.scenery.revision
    }

    /// The baked placements that are broken: their place in
    /// [`ss2_world::scene::LevelScene::breakables`] and how many phases are gone (1: the first
    /// of `phases` is shown; more than there are: nothing is).
    pub fn broken_scenery(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.scenery
            .roster
            .values()
            .filter(|s| s.phase > 0)
            .filter_map(|s| Some((s.setup.scene_index?, s.phase)))
    }

    /// Which triangles of the static world every breakable's phases are, and whether they are
    /// solid now: what a copy of this world put back needs of the collision world (T09-209).
    pub(crate) fn static_solidity(&self) -> Vec<(Range<u32>, bool)> {
        self.scenery
            .roster
            .values()
            .flat_map(|s| {
                s.setup
                    .triangles
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !r.is_empty())
                    .map(|(phase, r)| (r.clone(), phase == s.phase))
            })
            .collect()
    }

    /// Make the breaks asked for and return the changes of the static collision world since the
    /// last call, for [`ss2_physics::query::QueryWorld::set_static_solid`].
    pub fn settle_scenery(&mut self) -> Vec<(Range<u32>, bool)> {
        self.replica_drop_local_breaks();
        self.process_static_breaks();
        std::mem::take(&mut self.scenery.changes)
    }

    /// Destroy static model `id` as a script or a hit does: the break is made by
    /// [`Self::sync_deaths`] or [`Self::settle_scenery`]. `false` for one that is not on the roster
    /// or is gone.
    pub fn break_static(&mut self, id: EntityId, every_phase: bool) -> bool {
        match self.scenery.roster.get_mut(&id) {
            Some(s) if !s.gone() => {
                s.pending = Some(s.pending.unwrap_or(false) || every_phase);
                true
            }
            _ => false,
        }
    }

    /// Forget every break asked for and not made yet (T08-155, a co-op replica).
    pub(super) fn drop_asked_static_breaks(&mut self) {
        for s in self.scenery.roster.values_mut() {
            s.pending = None;
        }
    }

    /// Make every break asked for (module docs), the children's too. Returns how many phases
    /// went.
    pub(super) fn process_static_breaks(&mut self) -> usize {
        let mut made = 0;
        loop {
            let pending: Vec<(EntityId, bool)> = self
                .scenery
                .roster
                .iter_mut()
                .filter_map(|(&id, s)| s.pending.take().map(|every| (id, every)))
                .collect();
            if pending.is_empty() {
                break;
            }
            for (id, every) in pending {
                if self.flow.hidden.contains(&id) {
                    continue;
                }
                made += self.break_one_static(id, every);
            }
        }
        if made > 0 {
            self.scenery.revision += 1;
        }
        made
    }

    fn break_one_static(&mut self, id: EntityId, every_phase: bool) -> usize {
        let Some(s) = self.scenery.roster.get(&id) else {
            return 0;
        };
        if s.gone() {
            return 0;
        }
        let (placement, disabled) = (s.placement, s.disabled);
        // T08-116: a replica's models are taken to the phase the host lists for each of them; a
        // cascade of its own would break a child once more than the host did (one break of
        // two phases cascades once, two breaks cascade twice).
        if !self.replica_mode {
            for child in self.scenery.children.get(&id).cloned().unwrap_or_default() {
                self.break_static(child, every_phase);
            }
        }
        let mut made = 0;
        if !disabled {
            // T08-037: a replica's break spawns nothing; the host's spawnees come in a snapshot.
            if let Some(spawner) = self.scenery.death_spawners.remove(&id)
                && !self.replica_mode
            {
                let _ = self.death_spawn(spawner, placement);
            }
            while let Some(s) = self.scenery.roster.get_mut(&id) {
                let Some(phase) = s.setup.phases.get(s.phase).filter(|p| p.breaks) else {
                    break;
                };
                let model = phase.model.clone();
                let range = phase.custom.as_ref().and_then(|c| c.range);
                let broke = crate::debris::ModelBreak::new(
                    model.clone(),
                    placement.position,
                    placement.rotation,
                    s.setup.stretch,
                );
                let collider = s.collider();
                let from = s.phase;
                s.phase += 1;
                s.accumulator = Accumulator::FRESH;
                s.triangle_changes(from, &mut self.scenery.changes);
                let position = s.bounds().center();
                // T06-030: the sounds of the phase that breaks.
                self.sounds
                    .push(crate::world_sounds::WorldSound::Broke { model, position });
                // The blast is dealt once, by the phase that was hit (`ExecuteDestruction`).
                self.note_model_break(id, collider, broke, range.filter(|_| made == 0));
                // T09-229: what hangs on its model by a joint falls.
                self.unlink_joints_on(id);
                made += 1;
                if !every_phase {
                    break;
                }
            }
        }
        // T09-855: what hangs on the model ends with it only when a phase really broke.
        if made > 0 {
            self.flow_parent_destroyed(id);
        }
        self.raise_spawner_event("Destroyed", id);
        made
    }

    /// `macDisable...` of static models; `None` for another action or target.
    pub(super) fn scenery_action(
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
        ) || !targets.iter().all(|t| self.scenery.roster.contains_key(t))
        {
            return None;
        }
        // A missing argument is "on".
        let on = args.first().is_none_or(MacroValue::truthy);
        for t in targets {
            let Some(s) = self.scenery.roster.get_mut(t) else {
                continue;
            };
            match name {
                "macDisableKickingDamage" => s.no_kick = on,
                "macDisableNonKickingDamage" => s.only_kick = on,
                _ => s.no_cascade = on,
            }
        }
        Some(ActionOutcome::Done)
    }

    /// `IsDestroyed`, `GetLastDamage` and `GetLastDamager` of a static model on the roster;
    /// `None` for another call or target.
    pub(super) fn scenery_call(&self, id: EntityId, name: &str) -> Option<MacroValue> {
        let s = self.scenery.roster.get(&id)?;
        Some(match name {
            "IsDestroyed" => MacroValue::Bool(s.is_destroyed()),
            // The original keeps the amount as a whole number.
            "GetLastDamage" => MacroValue::Int(s.last_damage as i64),
            "GetLastDamager" => s
                .last_damager
                .and_then(|dealer| {
                    if dealer == PLAYER_TARGET {
                        return Some(super::player_entity_id(s.last_damager_slot));
                    }
                    self.puppets
                        .values()
                        .find(|p| p.target_id() == dealer)
                        .map(|p| p.entity)
                })
                .map_or(MacroValue::Null, MacroValue::Entity),
            _ => return None,
        })
    }

    /// Arm `ReportDamage` on the static model `id`; one off the roster is asked for
    /// ([`Self::take_unheard_statics`]) and armed when it comes.
    pub(super) fn report_static_damage(&mut self, id: EntityId) {
        if let Some(s) = self.scenery.roster.get_mut(&id) {
            s.report = true;
        } else if self.is_static_model(id) {
            self.scenery.unheard.push(id);
        }
    }

    pub(super) fn static_tells_next_hit(&self, id: EntityId) -> bool {
        self.scenery.roster.get(&id).is_some_and(|s| s.report)
    }

    /// The static models whose reported damage has happened since the last call.
    pub(super) fn take_damaged_scenery(&mut self) -> Vec<EntityId> {
        self.scenery
            .roster
            .values_mut()
            .filter_map(|s| std::mem::take(&mut s.damaged).then_some(s.entity))
            .collect()
    }

    /// Age the damage sums.
    pub(super) fn tick_scenery(&mut self, dt: f32) {
        for s in self.scenery.roster.values_mut() {
            s.accumulator.tick(dt);
        }
    }
}

#[cfg(test)]
#[path = "entities_breakables_tests.rs"]
mod tests;
