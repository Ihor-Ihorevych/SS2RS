//! A puppet's patrol and tactic state (roadmap T09-046): the members the brain and the puppet keep
//! for markers and tactics, the brain's `BS_PATROLLING_MARKERS` state, auto patrol at boot and the
//! macro events.
//!
//! Specs: `docs/re/brain-movement.md` sections 3.1 to 3.5 and 5 (taking a pending tactic, the
//! patrol state, `OnBehaviorFinished`, the first marker, `ResetDynamicMembers`),
//! `behavior-marker-movers.md` 5.2 (the closest marker). **Read in the decompiled game code**:
//! `CBrainEntity::{MoveCharacter, StartPatrolingMarkers, StartMacroPatrolingMarkers,
//! ContinuePatrolingMarkers, StopPatroling, SendPuppetTowardsCurrentMarker, OnBehaviorFinished}`,
//! `CPuppetEntity::{PatrolMarkers, ObtainFirstPathMarker, StartAutoPatroling, DoStartPatroling,
//! SetTacticEntity, ResetDynamicMembers}`; they agree with the specs on every rule used.
//!
//! ## The two ways a puppet follows markers
//!
//! * A **tactic** whose mover is a marker mover ([`crate::tactics`]): the brain's mover reason is
//!   `MR_TACTIC`, the mover sends `TacticMarkerReached`/`LastTacticMarkerReached`, and the tactic
//!   ends with `TacticEnded` when the mover does.
//! * The brain's own **patrol** (`PatrolMarkers`, auto patrol): the state `BS_PATROLLING_MARKERS`
//!   walks one goal point per marker, sends `MarkerReached` at every marker and
//!   `LastPatrolMarkerReached` at the last, and **a foe stops it** (`OnFoeAssigned`). The script
//!   call that started it waits (a latent call) until the state is left.
//!
//! ## Labelled stand-ins
//!
//! * `rotate on last marker` (the puppet turns to the last marker's orientation) is kept as a flag
//!   but not performed: the forced look of the turn is T09-104.
//! * A patrol speed multiplier of 0 or less (the data has -1 in some placed puppets) is read as
//!   "not set" and stands for 1.
//! * The wait before an auto patrol goes on while anything moves the puppet (a fall, a launch, a
//!   tactic); whether another puppet state ends the original's wait was not read.

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;
use ss2_sim::record::{MemberKey, Record, RecordValue};

use crate::action_run::AbilityMask;
use crate::markers::Markers;
use crate::tactics::{MoverRng, PuppetMarkers, TacticDef, TacticRun};

/// An auto patrol waits while the body is this fast or faster, metres per second.
const STILL_SPEED: f32 = 0.01;
/// How often the waiting puppet looks again, seconds.
const STILL_RECHECK: f32 = 0.1;

/// The brain's patrol state (`BS_PATROLLING_MARKERS`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BrainPatrol {
    /// The goal point of the go-to-point behaviour being run: the marker's position, whether the
    /// puppet runs through it and the orientation it turns to when it is the last.
    pub goal: Option<PatrolGoal>,
    /// A script started the patrol with a latent call that [`PatrolState::take_latent_end`]
    /// reports ended when the state is left.
    pub macro_started: bool,
    /// It has come into its braking distance of the goal it stops at.
    #[serde(default)]
    pub braking: bool,
    /// Arrived at the goal, turning to the marker's facing.
    #[serde(default)]
    pub arrived: bool,
}

/// One go-to-point behaviour of a patrol (`OrderPuppetToGoToGoalPoint`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PatrolGoal {
    /// The marker's position.
    pub point: Vec3,
    /// `pass through`: true unless the marker is the last.
    pub pass_through: bool,
    /// `rotate on point`: only on the last marker, and only when the patrol asked for it.
    pub rotate: bool,
    /// The marker's own orientation (what a rotation turns to).
    pub rotation: Quat,
}

/// What a patrol call produced for the caller.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatrolOutput {
    /// The macro events sent to the puppet, in order (`MarkerReached`, `LastPatrolMarkerReached`).
    pub events: Vec<&'static str>,
}

/// The tactic and patrol members of one puppet.
#[derive(Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PatrolState {
    /// The passes of a tactic's air-attack mover, while it runs ([`crate::air_pass`]).
    pub air: Option<crate::air_pass::AirPass>,
    /// `en_henDefaultTacticEntity` (from the placed record's `ep_henTacticEntity`).
    pub default_tactic: Option<EntityId>,
    /// `en_henDesiredTacticEntity`: taken at the next call of the brain's mover choice.
    pub desired_tactic: Option<EntityId>,
    /// `en_henCurrentTacticEntity`.
    pub current_tactic: Option<EntityId>,
    /// `en_henCurrentPathMarker` and `en_henLastReachedMarker`.
    pub markers: PuppetMarkers,
    /// The running tactic mover (its run-time copy), when the brain's reason is `MR_TACTIC`.
    pub run: Option<TacticRun>,
    /// `en_bAutoPatrolMarkers`.
    pub auto_patrol: bool,
    /// `en_ulAutoPatrolMarkerEntityID`, `None` for -1.
    pub auto_marker_number: Option<u32>,
    /// `en_bRotateOnLastPatrolingMarker`.
    pub rotate_on_last: bool,
    /// `en_fPatrolSpeedMultiplier`.
    pub patrol_speed: f32,
    /// `en_fPatrolRotateSpeedMultiplier`: what the turn rates are multiplied by on patrol.
    pub patrol_rotate_speed: f32,
    /// `en_fPatrolThrustAddingAngle`: how far from its way the body may face on patrol and still walk,
    /// degrees (`None`, -1 in the record: as the parameter file says).
    pub patrol_thrust_angle: Option<f32>,
    /// `macDisableStopBeforePatrol` (`PNF_DISABLE_STOP_BEFORE_PATROL`).
    pub disable_stop_before_patrol: bool,
    /// The brain's patrol, `Some` while it is in `BS_PATROLLING_MARKERS`.
    pub brain: Option<BrainPatrol>,
    /// `OnBoot`'s auto patrol decision is made (once).
    pub booted: bool,
    /// When a waiting auto patrol looks again whether the body stands still.
    pub recheck_at: Option<f32>,
    /// `en_maPatrolingMoveAbilities`: what a patrol leaves of the moving abilities (`None`: all).
    pub patrol_abilities: Option<u32>,
    /// `en_maMoveAbilitiesTemp`: the abilities to restore, while a patrol has them masked.
    pub saved_abilities: Option<AbilityMask>,
    /// The marker the brain's patrol runs through, from where it was given (T09-133).
    pub run_through: Option<crate::goal_point::RunThrough>,
    /// The patrol's latent call ended: the script waiting on it is woken by the caller.
    latent_ended: bool,
    /// The puppet's own stream for its movers.
    pub rng: MoverRng,
}

impl PatrolState {
    /// A puppet with no tactic and no patrol; `key` seeds its mover random numbers.
    #[must_use]
    pub fn new(key: u64) -> Self {
        Self {
            air: None,
            default_tactic: None,
            desired_tactic: None,
            current_tactic: None,
            markers: PuppetMarkers::default(),
            run: None,
            auto_patrol: false,
            auto_marker_number: None,
            rotate_on_last: false,
            patrol_speed: 1.0,
            patrol_rotate_speed: 1.0,
            patrol_thrust_angle: None,
            disable_stop_before_patrol: false,
            brain: None,
            booted: false,
            recheck_at: None,
            patrol_abilities: None,
            saved_abilities: None,
            run_through: None,
            latent_ended: false,
            rng: MoverRng::new(key),
        }
    }

    /// Read the patrol members off a placed (or template) puppet record, and make the default
    /// tactic the desired one (`ResetDynamicMembers`: a puppet takes its default tactic at its
    /// first `MoveCharacter`). `entity_of` resolves a record id to its entity.
    pub fn read_record(&mut self, record: &Record, entity_of: &dyn Fn(u32) -> Option<EntityId>) {
        let find = |owner: &str, name: &str| record.find(&MemberKey::named(owner, name));
        let float = |owner: &str, name: &str, default: f32| match find(owner, name) {
            Some(RecordValue::Float(v)) => *v as f32,
            _ => default,
        };
        let tactic = match find("SPuppetProperties", "ep_henTacticEntity") {
            Some(RecordValue::Ref(Some(id))) => entity_of(*id),
            _ => match find("SPuppetEntity", "en_henDefaultTacticEntity") {
                Some(RecordValue::Ref(Some(id))) => entity_of(*id),
                _ => None,
            },
        };
        self.default_tactic = tactic;
        self.desired_tactic = tactic;
        self.current_tactic = None;
        self.markers = PuppetMarkers::default();
        self.auto_patrol =
            matches!(find("SPuppetEntity", "1102"), Some(RecordValue::Int(v)) if *v != 0);
        self.auto_marker_number = match find("SPuppetEntity", "1101") {
            Some(RecordValue::Int(v)) if *v >= 0 && *v < i64::from(u32::MAX) => Some(*v as u32),
            _ => None,
        };
        self.rotate_on_last = matches!(
            find("SPuppetEntity", "en_bRotateOnLastPatrolingMarker"),
            Some(RecordValue::Int(v)) if *v != 0
        );
        let speed = match find("SPuppetEntity", "901") {
            Some(RecordValue::Float(v)) => *v as f32,
            _ => float("SPuppetProperties", "ep_fPatrolSpeedMultiplier", 1.0),
        };
        self.patrol_speed = if speed > 0.0 { speed } else { 1.0 };
        let rotate = float("SPuppetEntity", "en_fPatrolRotateSpeedMultiplier", 1.0);
        self.patrol_rotate_speed = if rotate > 0.0 { rotate } else { 1.0 };
        let angle = float("SPuppetEntity", "en_fPatrolThrustAddingAngle", -1.0);
        self.patrol_thrust_angle = (angle != -1.0).then_some(angle);
        // A 32-bit mask; most have every high bit set.
        self.patrol_abilities = match find("SPuppetProperties", "ep_maPatrolMovingAbilities")
            .or_else(|| find("SPuppetEntity", "en_maPatrolingMoveAbilities"))
        {
            Some(RecordValue::Int(v)) => Some(*v as u32),
            _ => None,
        };
    }

    /// `ObtainFirstPathMarker`: the marker the puppet's auto-patrol id names, else the closest
    /// path marker to `position` (3-D, no limit).
    #[must_use]
    pub fn first_marker(&self, markers: &Markers, position: Vec3) -> Option<EntityId> {
        match self.auto_marker_number {
            None => markers.closest(position),
            Some(number) => markers.by_number(number),
        }
    }

    /// Whether the brain's own patrol is running (`BS_PATROLLING_MARKERS`).
    #[must_use]
    pub fn is_patrolling(&self) -> bool {
        self.brain.is_some()
    }

    /// `en_fTurningVelocityMultiplier`: a patrol's own, 1 without one (T09-104).
    #[must_use]
    pub fn turn_multiplier(&self) -> f32 {
        if self.is_patrolling() {
            self.patrol_rotate_speed
        } else {
            1.0
        }
    }

    /// How far from its way the body may face and still walk, degrees: `own`
    /// (`ma_fAllowedHorAngleForMovingForward`) unless the running patrol has its own (T09-104).
    #[must_use]
    pub fn thrust_angle(&self, own: f32) -> f32 {
        self.patrol_thrust_angle
            .filter(|_| self.is_patrolling())
            .unwrap_or(own)
    }

    /// `SetTacticEntity` (the script macro): only the desired member is set.
    pub fn set_tactic(&mut self, tactic: Option<EntityId>) {
        self.desired_tactic = tactic;
    }

    /// `CBAReuseTactic`: the default tactic becomes the desired one.
    pub fn reuse_tactic(&mut self) {
        self.desired_tactic = self.default_tactic;
    }

    /// `CBAStopUsingTactic`: the desired tactic is emptied and a running tactic mover deleted.
    /// Returns whether a tactic mover was deleted (the brain's mover reason goes back to none).
    pub fn stop_using_tactic(&mut self) -> bool {
        self.desired_tactic = None;
        self.run.take().is_some()
    }

    /// Taking the pending tactic (`brain-movement.md` 3.3): the desired tactic becomes the
    /// current one, its marker (else the puppet's first marker) the current marker, and its mover
    /// the run-time copy. Returns the tactic taken and whether a mover now runs (a tactic with no
    /// mover consumes the pending tactic and changes nothing else).
    pub fn take_pending(
        &mut self,
        defs: &dyn Fn(EntityId) -> Option<TacticDef>,
        markers: &Markers,
        now: f32,
        position: Vec3,
    ) -> Option<(EntityId, bool)> {
        let tactic = self.desired_tactic.take()?;
        self.current_tactic = Some(tactic);
        let def = defs(tactic)?;
        if let Some(marker) = def.marker.filter(|m| markers.contains(*m)) {
            self.markers.current = Some(marker);
        }
        if self.markers.current.is_none() {
            self.markers.current = self.first_marker(markers, position);
        }
        let Some(spec) = def.mover else {
            return Some((tactic, false));
        };
        self.run = Some(TacticRun::new(&def, spec, now, position));
        Some((tactic, true))
    }

    /// The tactic mover ended (`CMR_REPLACE_ME` with reason tactic): `TacticEnded` goes to the
    /// puppet, the finished tactic's next tactic becomes the desired one (when none is pending)
    /// and the current tactic is emptied. The caller sends the event.
    pub fn end_tactic(&mut self, defs: &dyn Fn(EntityId) -> Option<TacticDef>) {
        if self.desired_tactic.is_none() {
            self.desired_tactic = self.current_tactic.and_then(defs).and_then(|def| def.next);
        }
        self.current_tactic = None;
        self.run = None;
    }

    // ---- the brain's patrol ----------------------------------------------------------------

    /// `StartPatrolingMarkers(marker, rotateOnLast)`: nothing when the brain has a foe or the
    /// marker is not one; otherwise the brain enters the patrol state. `macro_started` is a script's
    /// `PatrolMarkers`/`ContinuePatrolingMarkers` (a latent call that ends with the state).
    pub fn start_patrol(
        &mut self,
        marker: Option<EntityId>,
        rotate_on_last: bool,
        has_foe: bool,
        macro_started: bool,
        markers: &Markers,
    ) -> bool {
        let Some(marker) = marker.filter(|m| markers.contains(*m)) else {
            return false;
        };
        if has_foe {
            return false;
        }
        self.markers.current = Some(marker);
        self.rotate_on_last = rotate_on_last;
        // An end still to be told belongs to an earlier wait, which this one ends (T09-863).
        self.latent_ended &= !macro_started;
        self.brain = Some(BrainPatrol {
            goal: None,
            macro_started,
            braking: false,
            arrived: false,
        });
        true
    }

    /// `ContinuePatrolingMarkers`: with a current marker, the patrol state is entered again (no
    /// foe test).
    pub fn continue_patrol(&mut self, markers: &Markers) -> bool {
        let Some(marker) = self.markers.current.filter(|m| markers.contains(*m)) else {
            return false;
        };
        let _ = marker;
        self.latent_ended = false;
        self.brain = Some(BrainPatrol {
            goal: None,
            macro_started: true,
            braking: false,
            arrived: false,
        });
        true
    }

    /// `StopPatroling`: leave the patrol state; a patrol a script started ends its latent call.
    pub fn stop_patrol(&mut self) {
        if let Some(patrol) = self.brain.take()
            && patrol.macro_started
        {
            self.latent_ended = true;
        }
    }

    /// No script waits for the patrol any more (T09-863): the character's one latent slot went to
    /// another command, whose wait the patrol's end must not end, or nothing will walk the patrol
    /// on. The patrol itself is left as it is. Returns whether a script was waiting for it, or was
    /// still to be told of its end.
    pub fn release_script(&mut self) -> bool {
        let held = self
            .brain
            .as_mut()
            .is_some_and(|p| std::mem::take(&mut p.macro_started));
        std::mem::take(&mut self.latent_ended) || held
    }

    /// Whether a patrol started by a script has just ended (once).
    pub fn take_latent_end(&mut self) -> bool {
        std::mem::take(&mut self.latent_ended)
    }

    /// Whether the puppet has arrived at the patrol's goal and only turns there now.
    #[must_use]
    pub fn has_arrived(&self) -> bool {
        self.brain.is_some_and(|p| p.arrived)
    }

    /// The puppet arrived at the goal it still has to turn at.
    pub fn note_arrived(&mut self) {
        if let Some(patrol) = self.brain.as_mut() {
            patrol.arrived = true;
        }
    }

    /// `SendPuppetTowardsCurrentMarker`: the goal point of the patrol's current marker. A marker
    /// with a next one is passed through; the last stops and may turn.
    fn send_towards_current(&mut self, markers: &Markers) {
        let Some(patrol) = self.brain.as_mut() else {
            return;
        };
        let Some(current) = self.markers.current else {
            patrol.goal = None;
            return;
        };
        let Some(marker) = markers.get(current) else {
            patrol.goal = None;
            return;
        };
        patrol.braking = false;
        patrol.arrived = false;
        patrol.goal = Some(match marker.next {
            Some(_) => PatrolGoal {
                point: marker.position,
                pass_through: true,
                rotate: false,
                rotation: Quat::IDENTITY,
            },
            None => PatrolGoal {
                point: marker.position,
                pass_through: false,
                rotate: self.rotate_on_last,
                rotation: marker.rotation,
            },
        });
    }

    /// The brain's patrol this tick (no foe: a foe ends it, [`Self::stop_patrol`]): the goal to
    /// walk to, ordered the first time it is asked.
    pub fn patrol_goal(&mut self, markers: &Markers) -> Option<PatrolGoal> {
        let needs = self.brain.as_ref()?.goal.is_none();
        if needs {
            self.send_towards_current(markers);
        }
        self.brain.as_ref().and_then(|p| p.goal)
    }

    /// Whether a puppet `distance` metres over the ground from the goal it stops at, walking at
    /// `speed` and braking by `deceleration`, counts as there although something holds it back:
    /// the original starts to brake at `max(0.1·speed, speed²/(2·deceleration))` from the goal
    /// and reports it reached once the braking has had its time, wherever the body is by then; one
    /// held back before that never reports. **Stand-in:** only a body that has come to a stand is
    /// reported.
    pub fn held_short(&mut self, distance: f32, speed: f32, deceleration: f32) -> bool {
        let Some(patrol) = self.brain.as_mut() else {
            return false;
        };
        if patrol.goal.is_none_or(|g| g.pass_through) {
            return false;
        }
        brake_to_stop(&mut patrol.braking, distance, speed, deceleration)
    }

    /// The puppet reached the patrol's goal point (`OnBehaviorFinished` in the patrol state): the
    /// reached marker is remembered, the next is ordered or the patrol ends, and the events are
    /// sent.
    pub fn patrol_goal_reached(&mut self, markers: &Markers) -> PatrolOutput {
        let mut out = PatrolOutput::default();
        if self.brain.is_none() {
            return out;
        }
        let Some(current) = self.markers.current else {
            return out;
        };
        self.markers.last_reached = Some(current);
        let next = markers.next_of(current);
        self.markers.current = next;
        match next {
            None => {
                self.stop_patrol();
                out.events.push("MarkerReached");
                out.events.push("LastPatrolMarkerReached");
            }
            Some(_) => {
                self.send_towards_current(markers);
                out.events.push("MarkerReached");
            }
        }
        out
    }

    /// `OnFoeAssigned` in the patrol state: the patrol stops.
    pub fn foe_assigned(&mut self) {
        self.stop_patrol();
    }

    /// `OnBoot`'s decision (`PS_START_AUTO_PATROLING`): a puppet with the auto-patrol flag waits
    /// until its body stands still (`speed`, unless `macDisableStopBeforePatrol`) and then starts
    /// its patrol on its first marker, turning on the last one. Decides once; `now` is the AI
    /// clock. Returns whether a patrol started.
    pub fn boot(
        &mut self,
        markers: &Markers,
        position: Vec3,
        has_foe: bool,
        speed: f32,
        now: f32,
    ) -> bool {
        if self.booted {
            return false;
        }
        if self.auto_patrol && !self.disable_stop_before_patrol {
            if self.recheck_at.is_some_and(|at| now < at) {
                return false;
            }
            if speed >= STILL_SPEED {
                self.recheck_at = Some(now + STILL_RECHECK);
                return false;
            }
        }
        self.booted = true;
        self.recheck_at = None;
        if !self.auto_patrol {
            return false;
        }
        // A script's patrol started during the wait is left for this one: its call ends.
        let script_waits = self.brain.is_some_and(|b| b.macro_started);
        let marker = self.first_marker(markers, position);
        let started = self.start_patrol(marker, true, has_foe, false, markers);
        self.latent_ended |= started && script_waits;
        started
    }

    /// The speed multiplier the patrol state sets (`DoStartPatroling`): the patrol's while the
    /// brain patrols, else 1.
    #[must_use]
    pub fn speed_multiplier(&self) -> f32 {
        if self.brain.is_some() {
            self.patrol_speed
        } else {
            1.0
        }
    }
}

/// The braking to a goal a puppet stops at, for a patrol and a tactic's mover (T09-127): `braking`
/// latches once the puppet, still walking, is within its braking distance, and it has arrived when
/// it then stands, wherever that is.
pub(crate) fn brake_to_stop(
    braking: &mut bool,
    distance: f32,
    speed: f32,
    deceleration: f32,
) -> bool {
    if speed >= STILL_SPEED {
        *braking |= deceleration > 0.0 && distance <= braking_distance(speed, deceleration);
        false
    } else {
        *braking
    }
}

/// How far from a point it stops at a puppet walking at `speed` starts to brake by
/// `deceleration`, metres: the braking way, and at least a tenth of a second's travel.
#[must_use]
pub fn braking_distance(speed: f32, deceleration: f32) -> f32 {
    (0.1 * speed).max(speed * speed / (2.0 * deceleration))
}

#[cfg(test)]
#[path = "patrol_tests.rs"]
pub(crate) mod tests;
