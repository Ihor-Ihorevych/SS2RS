//! Tactics and patrols on [`GameplayWorld`] (roadmap T09-046): the level's path markers and tactics
//! read from its records, the per-tick drive of a puppet's tactic mover and patrol, and the script
//! commands that assign a tactic or start a patrol.
//!
//! Specs and the reading of the decompiled game code: [`crate::tactics`], [`crate::patrol`],
//! [`crate::markers`]. This module is the glue:
//!
//! * [`GameplayWorld::collect_patrol_data`] (from `spawn_level`): every `SPathMarkerEntity`
//!   becomes a [`PathMarker`], every `STacticEntity` a [`TacticDef`] with its mover object
//!   (`ss2_sim::wld_records::mover_objects`); a puppet record's default tactic and auto-patrol
//!   members are read when the puppet is made (`attach_behavior`).
//! * [`PuppetRuntime::patrol_tick`] (from `think_ai`): one call of the brain's `MoveCharacter` as
//!   far as tactics and patrols go: boot, the brain's patrol (a foe stops it), taking a pending
//!   tactic, running the tactic's mover, the puppet's report that it reached its goal point,
//!   `TacticEnded` and the next tactic.
//! * [`GameplayWorld::patrol_action`]/[`GameplayWorld::patrol_call`]: `SetTacticEntity`,
//!   `PatrolMarkers`, `StopPatrolingMarkers`, `ContinuePatrolingMarkers`,
//!   `SetPatrolingSpeedMultiplier`, `SetPatrolingRotateSpeedMultiplier`,
//!   `macDisableStopBeforePatrol` and `GetLastReachedMarker`.
//!
//! ## Labelled stand-ins
//!
//! * A script's `PatrolMarkers` that the brain refuses (the puppet has a foe, or no marker is
//!   found) returns at once; in the original the latent call has already begun and nothing ends
//!   it until something else ends the brain's latent slot (`brain-movement.md` 5.6,
//!   medium-low). Kept: this engine does not have every way of ending that slot, and a script
//!   that waits for good would stop its level.
//! * A forced mover (a shooting process) pauses a running tactic mover for its duration instead
//!   of replacing it.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;
use ss2_sim::record::{MemberKey, Record, RecordValue};

use super::{GameplayWorld, PuppetRuntime};
use crate::facing;
use crate::goal_point::RunThrough;
use crate::macros::{ActionOutcome, MacroValue};
use crate::markers::{Markers, PRIMITIVE_LIFT, PathMarker};
use crate::patrol::PatrolGoal;
use crate::tactics::{
    MoverEnv, MoverResult, Order, PuppetCommand, SteerSpec, TacticDef, TacticMoverKind,
};
use ss2_format_cb::VelocityAdjuster;

/// The script commands of a puppet's patrol and tactics (module docs).
pub(super) const PATROL_COMMANDS: [&str; 8] = [
    "SetTacticEntity",
    "PatrolMarkers",
    "StopPatrolingMarkers",
    // T09-550: `StopMoving` of a character: it gives up the walk it was sent on.
    "macStopMoving",
    "ContinuePatrolingMarkers",
    "SetPatrolingSpeedMultiplier",
    "SetPatrolingRotateSpeedMultiplier",
    "macDisableStopBeforePatrol",
];

/// What the level's tactics and patrols amount to (the census a data-gated test prints).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatrolCensus {
    /// Path markers.
    pub markers: usize,
    /// Markers with a next marker.
    pub with_next: usize,
    /// Tactics.
    pub tactics: usize,
    /// Tactics whose mover was read, by mover class.
    pub movers: BTreeMap<&'static str, usize>,
    /// Tactics with no mover.
    pub without_mover: usize,
    /// Tactics with a marker of their own.
    pub with_marker: usize,
    /// Tactics with a next tactic.
    pub with_next_tactic: usize,
    /// Live puppets with a default tactic.
    pub puppets_with_default_tactic: usize,
    /// Live puppets with auto patrol.
    pub puppets_with_auto_patrol: usize,
}

fn find<'a>(record: &'a Record, owner: &str, name: &str) -> Option<&'a RecordValue> {
    record.find(&MemberKey::named(owner, name))
}

fn reference(record: &Record, owner: &str, name: &str) -> Option<u32> {
    match find(record, owner, name) {
        Some(RecordValue::Ref(Some(id))) => Some(*id),
        _ => None,
    }
}

/// How many parents deep a marker's placement is followed (the retail data has one).
const MAX_PARENTS: usize = 8;

/// Where a record stands in the world. A record with a parent is placed relative to it: the 51
/// markers of 6 retail worlds whose primitive is not at their own record position are exactly the
/// 51 with a parent, and the two compose to where the primitive is.
fn world_placement(record: &Record, by_id: &BTreeMap<u32, &Record>) -> (Vec3, Quat) {
    let local = |record: &Record| {
        let placement = record.placement.unwrap_or_default();
        let [x, y, z, w] = placement.rotation;
        let rotation = Quat::from_xyzw(x, y, z, w);
        let rotation = if rotation.is_finite() && rotation.length_squared() > 0.5 {
            rotation.normalize()
        } else {
            Quat::IDENTITY
        };
        (Vec3::from_array(placement.translation), rotation)
    };
    let (mut position, mut rotation) = local(record);
    let mut parent = record.parent;
    for _ in 0..MAX_PARENTS {
        let Some(record) = parent.and_then(|id| by_id.get(&id)) else {
            break;
        };
        let (origin, turn) = local(record);
        position = origin + turn * position;
        rotation = turn * rotation;
        parent = record.parent;
    }
    (position, rotation)
}

/// Where marker `number`, placed at `at`, stands once the original has mended its level: at boot it
/// moves one marker of `1_2_ApproachingVillage` by half a metre
/// (`docs/re/worldcontent-markers-debug.md`). The level is known here by the marker being next to
/// that place.
fn mended(number: u32, at: Vec3) -> Vec3 {
    const NUMBER: u32 = 3325;
    let to = Vec3::new(59.5, at.y, -19.75);
    if number == NUMBER && at.distance(to) < 1.0 {
        to
    } else {
        at
    }
}

fn mover_class(kind: &TacticMoverKind) -> &'static str {
    match kind {
        TacticMoverKind::Ordered(_) => "CMCMarkersMovingOrdered",
        TacticMoverKind::Random(..) => "CMCMarkersMovingRandom",
        TacticMoverKind::ClosestToFoe(_) => "CMCMarkersMovingClosestToFoe",
        TacticMoverKind::Diamond(_) => "CMCDiamond",
        TacticMoverKind::Mellon(_) => "CMCMellon",
        TacticMoverKind::Steer(_) => "a band-list mover",
    }
}

impl GameplayWorld {
    /// Read the level's path markers and tactics (module docs). `records` and `report` are what
    /// `spawn_level` spawned, `wld_bytes` the file the tactics' movers are read from.
    pub(super) fn collect_patrol_data(
        &mut self,
        wld: Option<&ss2_sim::wld_records::ParsedWld<'_>>,
        records: &[Record],
        report: &ss2_sim::SpawnReport,
    ) {
        let entity_of: BTreeMap<u32, EntityId> = report
            .entities
            .iter()
            .filter_map(|&(record, id)| id.map(|id| (record, id)))
            .collect();
        let resolve = |id: u32| entity_of.get(&id).copied();
        let movers = wld
            .and_then(|w| ss2_sim::wld_records::mover_objects_in(w).ok())
            .unwrap_or_default();
        let by_id: BTreeMap<u32, &Record> = records.iter().map(|r| (r.id, r)).collect();
        for record in records {
            let Some(&id) = entity_of.get(&record.id) else {
                continue;
            };
            match record.class.as_str() {
                "SPathMarkerEntity" => {
                    let number = match find(record, "CEntity", "1") {
                        Some(RecordValue::Int(v)) => *v as u32,
                        _ => 0,
                    };
                    let (origin, rotation) = world_placement(record, &by_id);
                    let origin = mended(number, origin);
                    self.markers.insert(
                        id,
                        PathMarker {
                            position: origin + rotation * Vec3::Y * PRIMITIVE_LIFT,
                            rotation,
                            next: reference(record, "SPathMarkerEntity", "2").and_then(resolve),
                            back: reference(record, "SPathMarkerEntity", "4").and_then(resolve),
                            number,
                        },
                    );
                }
                "STacticEntity" => {
                    self.tactics
                        .insert(id, TacticDef::from_record(record, &resolve, &movers));
                }
                _ => {}
            }
        }
    }

    /// Every path marker of the level.
    #[must_use]
    pub fn path_markers(&self) -> &Markers {
        &self.markers
    }

    /// Tactic `id`, if it is one.
    #[must_use]
    pub fn tactic(&self, id: EntityId) -> Option<&TacticDef> {
        self.tactics.get(&id)
    }

    /// Add a path marker (a level read by [`Self::spawn_level`] has its own; this is for worlds
    /// made by hand).
    pub fn insert_marker(&mut self, id: EntityId, marker: PathMarker) {
        self.markers.insert(id, marker);
    }

    /// Add a tactic (see [`Self::insert_marker`]).
    pub fn insert_tactic(&mut self, id: EntityId, tactic: TacticDef) {
        self.tactics.insert(id, tactic);
    }

    /// Resolve a puppet record's tactic and patrol members into `puppet` (the default tactic is
    /// the desired one at boot, `ResetDynamicMembers`).
    pub(super) fn attach_patrol(&self, puppet: &mut PuppetRuntime, record: &Record) {
        let entity_of = &self.record_entities;
        puppet
            .patrol
            .read_record(record, &|id| entity_of.get(&id).copied());
    }

    /// What the level's markers, tactics and puppets amount to.
    #[must_use]
    pub fn patrol_census(&self) -> PatrolCensus {
        let mut census = PatrolCensus {
            markers: self.markers.len(),
            with_next: self
                .markers
                .iter()
                .filter(|(_, m)| m.next.is_some())
                .count(),
            tactics: self.tactics.len(),
            ..PatrolCensus::default()
        };
        for def in self.tactics.values() {
            match &def.mover {
                Some(spec) => *census.movers.entry(mover_class(&spec.kind)).or_insert(0) += 1,
                None => census.without_mover += 1,
            }
            census.with_marker += usize::from(def.marker.is_some());
            census.with_next_tactic += usize::from(def.next.is_some());
        }
        for puppet in self.puppets.values() {
            census.puppets_with_default_tactic +=
                usize::from(puppet.patrol.default_tactic.is_some());
            census.puppets_with_auto_patrol += usize::from(puppet.patrol.auto_patrol);
        }
        census
    }

    /// The patrols a script started that have ended since the last call: the latent calls to wake
    /// (the macro host's `advance` returns them). **Stand-in:** a character that a script or a
    /// marker made disappear wakes its script too, as nothing walks it on; the original leaves that
    /// script waiting (no campaign script waits for such a patrol).
    pub(super) fn take_patrol_latent_ends(&mut self) -> Vec<EntityId> {
        let mut ended = std::mem::take(&mut self.dead_patrol_ends);
        for puppet in self.puppets.values_mut() {
            if puppet.patrol.take_latent_end() || (puppet.hidden && puppet.patrol.release_script())
            {
                ended.push(puppet.entity);
            }
        }
        ended
    }

    /// How often each tactic or patrol script command ran on a puppet (per target).
    #[must_use]
    pub fn patrol_command_counts(&self) -> &BTreeMap<&'static str, usize> {
        &self.patrol_commands
    }

    /// The script commands of [`PATROL_COMMANDS`] on `targets`; `None` when `name` is not one of
    /// them or a target is not a puppet with a brain, so the caller counts it as unsupported.
    pub(super) fn patrol_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !PATROL_COMMANDS.contains(&name) || !targets.iter().all(|t| self.puppets.contains_key(t))
        {
            return None;
        }
        let markers = &self.markers;
        let command = PATROL_COMMANDS
            .iter()
            .find(|c| **c == name)
            .copied()
            .unwrap_or("?");
        *self.patrol_commands.entry(command).or_insert(0) += targets.len();
        let mut outcome = ActionOutcome::Done;
        // A puppet without a behaviour patrols too: its brain still takes the patrol
        // (`docs/re/brain-assignment.md` section 4), and `rides_glue::drive_patrols` walks it.
        for &t in targets {
            let Some(puppet) = self.puppets.get_mut(&t) else {
                continue;
            };
            // `CEntity` flag bit 0 (the puppet is shut down): the patrol macros are ignored.
            if puppet.hidden {
                continue;
            }
            let has_foe = puppet.blackboard.foe.is_some();
            let entity_arg = |i: usize| args.get(i).and_then(MacroValue::entity);
            match name {
                "SetTacticEntity" => {
                    puppet
                        .patrol
                        .set_tactic(entity_arg(0).filter(|e| self.tactics.contains_key(e)));
                }
                "PatrolMarkers" => {
                    let marker = entity_arg(0)
                        .filter(|m| markers.contains(*m))
                        .or_else(|| puppet.patrol.first_marker(markers, puppet.position));
                    let rotate = args.get(1).is_some_and(MacroValue::truthy);
                    if puppet
                        .patrol
                        .start_patrol(marker, rotate, has_foe, true, markers)
                    {
                        outcome = ActionOutcome::Latent(t);
                    }
                }
                // The brain asks for its next move every tick, as the original's does, so what
                // is left of `macStopMoving` is the patrol it ends (stand-in: no extra state).
                "StopPatrolingMarkers" | "macStopMoving" => puppet.patrol.stop_patrol(),
                "ContinuePatrolingMarkers" => {
                    if puppet.patrol.continue_patrol(markers) {
                        outcome = ActionOutcome::Latent(t);
                    }
                }
                "SetPatrolingSpeedMultiplier" => {
                    if let Some(MacroValue::Float(x)) = args.first() {
                        puppet.patrol.patrol_speed = if *x > 0.0 { *x as f32 } else { 1.0 };
                    } else if let Some(MacroValue::Int(x)) = args.first() {
                        puppet.patrol.patrol_speed = if *x > 0 { *x as f32 } else { 1.0 };
                    }
                }
                "SetPatrolingRotateSpeedMultiplier" => {
                    if let Some(MacroValue::Float(x)) = args.first() {
                        puppet.patrol.patrol_rotate_speed = if *x > 0.0 { *x as f32 } else { 1.0 };
                    } else if let Some(MacroValue::Int(x)) = args.first() {
                        puppet.patrol.patrol_rotate_speed = if *x > 0 { *x as f32 } else { 1.0 };
                    }
                }
                "macDisableStopBeforePatrol" => puppet.patrol.disable_stop_before_patrol = true,
                _ => unreachable!("checked by PATROL_COMMANDS above"),
            }
            puppet.sync_patrol_abilities();
            if outcome == ActionOutcome::Latent(t) {
                self.anims.forget_wait(t);
            }
        }
        Some(outcome)
    }

    /// `GetLastReachedMarker` (a script's call on a puppet).
    pub(super) fn patrol_call(&self, target: EntityId, name: &str) -> Option<MacroValue> {
        if name != "GetLastReachedMarker" {
            return None;
        }
        let puppet = self.puppets.get(&target)?;
        Some(
            puppet
                .patrol
                .markers
                .last_reached
                .map_or(MacroValue::Null, MacroValue::Entity),
        )
    }
}

// ---- the per-tick drive -----------------------------------------------------------------------

/// What [`PuppetRuntime::patrol_tick`] reads.
pub(super) struct PatrolEnv<'a> {
    /// The level's markers.
    pub markers: &'a Markers,
    /// The level's tactics.
    pub tactics: &'a BTreeMap<EntityId, TacticDef>,
    /// The AI clock.
    pub now: f32,
    /// This tick's length.
    pub dt: f32,
    /// The destination point (`None` without a foe).
    pub destination: Option<Vec3>,
    /// The brain's horizontal distance to the foe.
    pub horizontal_distance: Option<f32>,
    /// The puppet's nominal speed with its own multipliers (before a mover's).
    pub speed: f32,
    /// A forced mover (a shooting process) is running: the tactic mover waits.
    pub forced: bool,
    /// Whether nothing blocks a line from a point to a point.
    pub line_clear: &'a dyn Fn(Vec3, Vec3) -> bool,
}

/// How the puppet moves this tick, by tactic or patrol.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Drive {
    /// Neither: the band's mover (or navigation) as usual.
    Free,
    /// Stand (`StopMoving`, or a mover that cannot run without a foe).
    Stand,
    /// Walk to a point.
    Goal(Vec3),
    /// Run a band-list mover with its own ranges.
    Steer(SteerSpec),
}

/// One tick of [`PuppetRuntime::patrol_tick`].
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PatrolTick {
    /// How the puppet moves.
    pub drive: Drive,
    /// Macro events to send to the puppet, in order.
    pub events: Vec<&'static str>,
    /// What a tactic's mover multiplies the puppet's speed by (1 without one), the patrol's
    /// speed multiplier included.
    pub speed_factor: f32,
    /// A tactic mover or patrol is running and its `mc_bLookAtFoe`.
    pub look_at_foe: Option<bool>,
    /// The base mover may ask for navigation (`UsesNavigation` and it needs a foe).
    pub uses_navigation: bool,
    /// A navigation mover this puppet had is dropped and none may start this tick (the brain's
    /// patrol runs, or a tactic was just taken: it replaces any mover).
    pub suppress_navigation: bool,
    /// The heading a patrol turns the standing puppet to on its last marker (`rotate on point`).
    pub face: Option<f32>,
}

impl PatrolTick {
    fn free() -> Self {
        Self {
            drive: Drive::Free,
            events: Vec::new(),
            speed_factor: 1.0,
            look_at_foe: None,
            uses_navigation: true,
            suppress_navigation: false,
            face: None,
        }
    }
}

impl PuppetRuntime {
    /// One call of the brain's `MoveCharacter` as far as tactics and patrols go (module docs).
    pub(super) fn patrol_tick(&mut self, env: &PatrolEnv<'_>) -> PatrolTick {
        let mut tick = PatrolTick::free();
        let has_foe = self.blackboard.foe.is_some();
        // The brain's own mover reason is the truth: a navigation or forced mover replaced the
        // tactic's.
        if self.blackboard.mover_reason != crate::ai::MoverReason::Tactic
            && self.patrol.run.is_some()
        {
            self.patrol.run = None;
        }
        // `OnBoot`: auto patrol, once the body stands still.
        let body_speed = if self.in_the_air() {
            f32::INFINITY
        } else {
            self.velocity.length()
        };
        self.patrol
            .boot(env.markers, self.position, has_foe, body_speed, env.now);
        // The brain's patrol: a foe stops it.
        if has_foe && self.patrol.is_patrolling() {
            self.patrol.foe_assigned();
        }
        self.sync_patrol_abilities();
        if self.patrol.is_patrolling() {
            self.examine = None;
            return self.patrol_state_tick(env, tick);
        }
        self.patrol.run_through = None;
        // `BS_EXAMINE_THREAT_SOUND`: the walk ends at the point or on a foe, and a tactic replaces it.
        if let Some(examine) = self.examine {
            if has_foe
                || self.patrol.desired_tactic.is_some()
                || self.patrol.run.is_some()
                || env.now >= examine.until
                || self.at_goal_point(examine.point)
            {
                self.examine = None;
            } else {
                tick.uses_navigation = false;
                tick.suppress_navigation = true;
                tick.look_at_foe = Some(false);
                tick.drive = Drive::Goal(examine.point);
                return tick;
            }
        }
        tick.speed_factor = self.patrol.speed_multiplier();
        // A pending tactic replaces any mover.
        if self.patrol.desired_tactic.is_some() {
            let defs = |id: EntityId| env.tactics.get(&id).copied();
            if let Some((_, true)) =
                self.patrol
                    .take_pending(&defs, env.markers, env.now, self.position)
            {
                self.blackboard.set_tactic(env.now);
                tick.suppress_navigation = true;
            }
        }
        if self.blackboard.mover_reason != crate::ai::MoverReason::Tactic || env.forced {
            return tick;
        }
        let Some(mut run) = self.patrol.run.take() else {
            // The reason says tactic but no mover is left: the brain chooses again.
            self.blackboard.release_mover();
            return tick;
        };
        let spec = *run.spec();
        tick.look_at_foe = Some(spec.look_at_foe);
        tick.uses_navigation = spec.uses_navigation();
        tick.speed_factor *= spec.speed_multiplier;
        // `brain-movement.md` 4.1: a mover that cannot work without a foe stands without one.
        if !has_foe && !spec.can_operate_without_foe() {
            self.patrol.run = Some(run);
            tick.drive = Drive::Stand;
            return tick;
        }
        let mover_env = MoverEnv {
            markers: env.markers,
            now: env.now,
            position: self.position,
            destination: env.destination,
            has_foe,
            horizontal_distance: env.horizontal_distance,
            speed: env.speed * tick.speed_factor,
            period: env.dt,
            puppet_rnd: crate::enemy_attacks::deterministic_unit(self.entity),
            line_clear: env.line_clear,
        };
        // The puppet's report that it reached its goal point, then the mover's own call.
        let mut markers = self.patrol.markers;
        let mut rng = self.patrol.rng;
        let mut command = None;
        // T09-268: a flier the app moves in three dimensions is there only at the marker's
        // height (a walker's report is horizontal, as the original's).
        run.pass_reach = self.motion.map_or(0.0, |m| m.pass_speed) * env.dt;
        let walk = (
            self.vigour.walk(env.now, env.dt).length(),
            self.stop_deceleration(),
        );
        if run.take_arrival(self.position, self.flies_free(), walk) {
            let out = run.on_goal_point_reached(&mover_env, &mut markers, &mut rng);
            tick.events.extend(out.events);
            command = out.command.or(command);
        }
        let out = run.step(&mover_env, &mut markers, &mut rng);
        tick.events.extend(out.events.iter().copied());
        command = out.command.or(command);
        self.patrol.markers = markers;
        self.patrol.rng = rng;
        match command {
            // T09-805: `Die` is a hit of the amount the level's registered boss ignores
            // (`behavior-marker-movers.md` 2.4a).
            Some(PuppetCommand::Die) if !self.script.boss => {
                self.health = 0.0;
                self.accumulated_damage = super::KILL_ACCUMULATED_DAMAGE;
                self.alive = false;
            }
            Some(PuppetCommand::Disappear) if self.alive && !self.hidden => {
                self.hidden = true;
                self.blackboard.forget();
            }
            Some(PuppetCommand::Die | PuppetCommand::Disappear) | None => {}
        }
        if out.result == MoverResult::ReplaceMe {
            // `TacticEnded`, the next tactic, and the band's mover again after 0.01 s.
            tick.events.push("TacticEnded");
            self.patrol.run = Some(run);
            let defs = |id: EntityId| env.tactics.get(&id).copied();
            self.patrol.end_tactic(&defs);
            self.blackboard.release_mover();
            tick.drive = Drive::Stand;
            return tick;
        }
        tick.drive = match out.steer {
            crate::tactics::Steer::Mover(spec) => Drive::Steer(spec),
            crate::tactics::Steer::Goal => match run.order() {
                Order::Goto { point, .. } if !run.already_there(self.position, mover_env.speed) => {
                    Drive::Goal(point)
                }
                Order::Goto { .. } | Order::Stop => Drive::Stand,
            },
        };
        self.patrol.run = Some(run);
        tick
    }

    /// A wall stopped the puppet: the mover that walks it takes it, the tactic's while a tactic
    /// runs and the brain's own otherwise (`CBrainEntity::OnWallHit`, `brain-movement.md` 4.5).
    pub(super) fn circle_wall_hit(&mut self, now: f32) {
        if self.blackboard.mover_reason != crate::ai::MoverReason::Tactic {
            self.blackboard.circle_wall_hit(now);
        } else if let Some(run) = self.patrol.run.as_mut() {
            run.on_wall_hit(now);
        }
    }

    /// Whether the running mover circles its foe: it turns round at a wall and is not steered round
    /// it ([`Self::circle_wall_hit`], [`crate::steer`]).
    pub(super) fn circles(&self) -> bool {
        use crate::movers::MoverKind::CircleAroundFoe;
        match self.blackboard.mover_reason {
            crate::ai::MoverReason::Navigation | crate::ai::MoverReason::NavigationFailed => false,
            crate::ai::MoverReason::Tactic => self.patrol.run.as_ref().is_some_and(|r| r.circles()),
            _ => matches!(self.blackboard.mover, CircleAroundFoe { .. }),
        }
    }

    /// The puppet's report that it reached a goal point (`OnGoalPointReached`): horizontal, and
    /// in height too for a flier the app moves in three dimensions (T09-020b).
    fn at_goal_point(&self, point: Vec3) -> bool {
        let (dx, dz) = (self.position.x - point.x, self.position.z - point.z);
        dx.hypot(dz) <= crate::tactics::GOAL_REACHED_RADIUS
            && (!self.flies_free()
                || (self.position.y - point.y).abs() <= crate::tactics::GOAL_REACHED_RADIUS)
    }

    /// How fast the puppet brakes to a goal it stops at, m/s².
    fn stop_deceleration(&self) -> f32 {
        self.motion
            .as_ref()
            .and_then(|m| m.environment(self.medium()))
            .map_or(0.0, |e| e.deceleration * self.patrol_thrust().1)
    }

    /// The brain's patrol state (`BS_PATROLLING_MARKERS`) this tick.
    fn patrol_state_tick(&mut self, env: &PatrolEnv<'_>, mut tick: PatrolTick) -> PatrolTick {
        tick.uses_navigation = false;
        tick.suppress_navigation = true;
        tick.speed_factor = self.patrol.speed_multiplier();
        tick.look_at_foe = Some(false);
        let Some(goal) = self.patrol.patrol_goal(env.markers) else {
            tick.drive = Drive::Stand;
            return tick;
        };
        let in_3d = self.flies_free();
        // T09-127: one that something holds back within its braking distance is there too.
        let deceleration = self.stop_deceleration();
        let held = !in_3d
            && self.patrol.held_short(
                (goal.point.x - self.position.x).hypot(goal.point.z - self.position.z),
                self.vigour.walk(env.now, env.dt).length(),
                deceleration,
            );
        // Arrived once is arrived: a flier that coasts off the point while it turns does not
        // start over.
        let reached = self.patrol.has_arrived()
            | held
            | self.at_goal_point(goal.point)
            | (goal.pass_through
                && RunThrough::look(
                    &mut self.patrol.run_through,
                    goal.point,
                    self.position,
                    in_3d,
                    self.motion.map_or(0.0, |m| m.pass_speed) * env.dt,
                ));
        // `rotate on point`: the goal of the last marker is reported only once the puppet has
        // turned to the marker's own orientation (`CalculateDesiredTempoAndLookDir`).
        if reached
            && goal.rotate
            && let Some(heading) = self.turn_still_to_go(goal.rotation)
        {
            self.patrol.note_arrived();
            tick.drive = Drive::Stand;
            tick.face = Some(heading);
            return tick;
        }
        let goal: Option<PatrolGoal> = if reached {
            self.patrol.run_through = None;
            let out = self.patrol.patrol_goal_reached(env.markers);
            tick.events.extend(out.events);
            self.patrol.patrol_goal(env.markers)
        } else {
            Some(goal)
        };
        tick.drive = match goal {
            Some(g) => Drive::Goal(g.point),
            None => Drive::Stand,
        };
        self.sync_patrol_abilities();
        tick
    }

    /// The heading of `rotation`, while the body is still 1 degree or more off it and can turn
    /// there; `None` once it faces it, and for one that does not turn at all.
    fn turn_still_to_go(&self, rotation: Quat) -> Option<f32> {
        let motion = self.motion?;
        let env = motion.environment(self.medium())?;
        if self.fixed_mount || env.turn_rate(false, 0.0, &VelocityAdjuster::default()) <= 0.0 {
            return None;
        }
        let heading = facing::heading_of(rotation * Vec3::NEG_Z);
        let off = facing::wrap(heading - facing::heading_of(super::puppet_forward(self)));
        (off.abs() >= 1.0_f32.to_radians()).then_some(heading)
    }

    /// `DoStartPatroling` leaves of the moving abilities only those in the patrol's mask;
    /// `DoStopPatroling` puts back what the puppet had (a change made meanwhile is lost, as in
    /// the original). Safe to call at any time: it acts when the patrol began or ended.
    pub(super) fn sync_patrol_abilities(&mut self) {
        if !self.patrol.is_patrolling() {
            if let Some(saved) = self.patrol.saved_abilities.take() {
                self.actions.status.abilities = saved;
            }
        } else if self.patrol.saved_abilities.is_none() {
            let saved = self.actions.status.abilities;
            let removed = !self.patrol.patrol_abilities.unwrap_or(!0);
            self.patrol.saved_abilities = Some(saved);
            self.actions.status.abilities = saved.changed(0, removed);
        }
    }

    /// The patrol's multipliers of the acceleration and the deceleration (1 and 1 when the brain
    /// does not patrol).
    pub(super) fn patrol_thrust(&self) -> (f32, f32) {
        self.motion
            .and_then(|m| m.patrol_thrust)
            .filter(|_| self.patrol.is_patrolling())
            .unwrap_or((1.0, 1.0))
    }
}
