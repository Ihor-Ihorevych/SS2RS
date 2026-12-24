//! The brain's **event moments** and the **situation record** they are handled with (roadmap
//! T09-079; specs `docs/re/behavior-action-choice.md` sections 1 to 3, `brain-classes.md` 3.2 and
//! 4.3, `behavior-validity-terms.md` sections 2 and 3, `foe-manager-numbers.md` sections 2.3 and
//! 3; read against the decompiled game code, which agrees with them on every rule below).
//!
//! [`crate::action_select`] only ever saw the periodic `Action` moment. The others are events: the
//! brain raises each from the place the original does, and the same three-level search
//! ([`crate::action_select::handle_moment`]) answers it, with the situation record rebuilt first
//! (`CacheAreaData`) for **every** moment, so a validity term sees the puppet as it is when the
//! moment is raised.
//!
//! | Moment | Raised when | Where the data holds its lists |
//! |---|---|---|
//! | `BeginState` | a `.cb` state begins: the initial one at boot, a new one at the think point that applies a `SBAChangeState` | state |
//! | `EndState` | the state about to be left | state |
//! | `Born` | once, after the initial state begins | state, behaviour-wide |
//! | `FoeAssigned` | the brain's foe becomes a foe it did not have (sight, `CBAForcePlayerFoe`) | behaviour-wide |
//! | `Damage` | the puppet took a hit of positive scaled damage and lives | behaviour-wide |
//! | `AllFoesDied` | the foe died and the brain has no other; the foe is lost right after | state, behaviour-wide |
//!
//! `ToolPicked` is raised the tick after a character takes an entity in its hand
//! ([`MomentLog::note_tool_picked`], T09-175), and the validity term `HasTool("GenericEntity")` is
//! true while it holds one: the civilians' brains throw the gift at the player from there.
//! `HasTool` also answers for every tool in the puppet's hands, by the tool file's name (T09-094).
//! No tool file of the install is called `GenericItem`, so the three terms that ask for it never
//! hold.
//!
//! `Idle` is raised by every puppet with a behaviour and no foe, each 1 to 2 seconds (T09-078).
//!
//! A puppet with a foe but no band raises `Action` at the state and behaviour levels every `1 + u`
//! seconds (the original raises `Idle` only while the brain has no foe). `StartRiding` and `StopRiding` are raised when the puppet gets on or off a ride (T09-523); left out: the three band lists with an empty moment id
//! are never reached by any stored file.
//!
//! ## Rules read from the original
//!
//! * A moment is **ignored while a generic behaviour runs** (an animation, a wait, a list: it
//!   clears the execution ability that lets AI moments be handled), so a puppet that is already
//!   flinching is not hit-reacted again, and a state change waits for the behaviour to end.
//! * A moment that **starts an action** restarts the action timer (`ResetActionTime`): the next
//!   think point is one think period later, like after an `Action`. A moment that starts nothing
//!   leaves the timer alone.
//! * `SBAChangeState` does not switch at once: it records the desired state, which the next think
//!   point applies (`EndState` of the old state, the state changes and its clock restarts,
//!   `BeginState` of the new one) before it chooses its `Action`. Here the think point is the
//!   tick on which the action timer runs out ([`MomentLog::request_state`]).
//! * The first foe a brain ever gets makes its next think point immediate (`OnFoeAssigned` sets the
//!   flag); the general flag is T09-078's, this is the one case the `FoeAssigned` reset would
//!   otherwise delay.
//! * The `Damage` moment is raised for each hit with the health as that hit left it; the health
//!   term's last-damage record is the hit's scaled damage before the armour split, its burst
//!   total is zero after 0.25 s without a hit, and the "dropped below" mode only holds at the
//!   very instant of the hit (here: the tick the hit is handled in).
//!
//! ## Stand-ins (labelled)
//!
//! * The original raises `Damage` inside the hit; here the hit is queued on the puppet
//!   ([`MomentLog::record_hit`]) and handled by the next [`crate::entities::GameplayWorld::think_ai`]
//!   tick, so the moment is at most one tick late. A hit that kills is not handled at all (the puppet
//!   leaves the roster on the same tick; the original would run the list once, at death).
//! * The foe manager's initial reaction delay before a seen player becomes a foe (0.5 s times the
//!   difficulty multiplier, `foe-manager-numbers.md` section 3 step 7, T09-096) is modelled
//!   ([`crate::foe::FoeMemory`]): `FoeAssigned` comes when the delay is over, not when the player
//!   is first seen.
//! * The foe's placement is the position the engine tracks for the player (the camera), and the
//!   puppet's facing is its model's own rotation (a puppet does not turn to its foe yet).

use ss2_core::math::Vec3;

use crate::action_select::{
    ActionRng, Handlers, HealthRecord, Moment, Situation, UnitRng as _, WarRing, foe_angle,
    handle_moment,
};
use crate::ai::{BandId, BandMatch, closest_index};
use crate::brain::{self, ExecContext, Executed};
use crate::enemy_attacks::AttackAction;
use crate::entities::PuppetRuntime;
use crate::foe::Foe;

/// A burst of hits ends after this many seconds without one (`OnStep` clears the accumulated
/// damage when more time than this has passed since the last hit).
pub const BURST_SECONDS: f32 = 0.25;

/// The most hits one puppet keeps waiting for its next think tick (a shotgun blast may land a
/// dozen pellets; the rest are dropped rather than grow without bound).
pub const MAX_PENDING_HITS: usize = 16;

/// One hit that left the puppet alive, waiting for its `Damage` moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PendingHit {
    /// The whole damage of the hit, before the armour split (`en_slLastDamage`).
    amount: i32,
    /// The puppet's health right after the hit.
    health_after: i32,
}

/// The id of the tool a character holds an entity with (`HasTool` terms ask for it).
const PICKED_TOOL_ID: &str = "GenericEntity";

/// What a puppet remembers between its moments (module docs). Lives in
/// [`PuppetRuntime::moments`].
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MomentLog {
    /// The initial state has begun and `Born` was raised.
    booted: bool,
    /// The state a `SBAChangeState` asked for, applied at the next think point.
    desired_state: Option<u16>,
    /// A desired state waited for a generic action: the think point that comes when the action
    /// has finished applies it (T09-020f).
    state_after_action: bool,
    /// The foe the last tick saw (what `FoeAssigned` compares against).
    known_foe: Option<Foe>,
    /// The brain had a foe at least once (`en_bFoeAssignedBefore`).
    had_foe: bool,
    /// The first foe's "think at once" (`en_bImmediateThinkPoint`), kept until a think-point
    /// timer exists: a sight animation must not swallow it.
    think_at_once: bool,
    /// The player died: every brain's foe is dead.
    foe_died: bool,
    hits: Vec<PendingHit>,
    last_damage: i32,
    accumulated: i32,
    last_hit_at: Option<f32>,
    /// The puppet holds an entity it picked up as a tool (`HasTool("GenericEntity")`, T09-175).
    holds_picked: bool,
    /// It picked one up and the brain has yet to hear (`ToolPicked`).
    tool_picked: bool,
    /// Seconds until the next `Idle` of a puppet that has no foe.
    idle_in: f32,
    /// The puppet sat on a ride the last time it looked (T09-523).
    riding: bool,
    /// It got on (`true`) or off (`false`) and the brain has yet to hear (`StartRiding`,
    /// `StopRiding`).
    ride_change: Option<bool>,
}

/// Seconds between two `Idle` moments: the think period of a brain with no foe, `1 + u` for a
/// fresh draw `u` in `[0, 1)`. The difficulty's think frequency does **not** shorten it: the
/// original divides by it only on the band branch of the period rule (`behavior-action-choice.md`
/// section 7), and a brain with no foe has no band.
fn idle_period(draw: f32) -> f32 {
    1.0 + draw.clamp(0.0, 1.0)
}

impl MomentLog {
    /// Take the first foe's "think at once", once no behaviour is in the think point's place.
    pub fn take_think_at_once(&mut self) -> bool {
        std::mem::take(&mut self.think_at_once)
    }

    /// A hit that left the puppet alive: `amount` is its scaled damage (`ReceiveOutcome::
    /// scaled_amount`, truncated), `health_after` the puppet's health after it. Hits that did
    /// not take anything off are the caller's to skip.
    pub fn record_hit(&mut self, amount: i32, health_after: i32) {
        if amount > 0 && self.hits.len() < MAX_PENDING_HITS {
            self.hits.push(PendingHit {
                amount,
                health_after,
            });
        }
    }

    /// Forget the hits waiting for a moment (a knocked-out puppet does not handle moments).
    pub fn discard_hits(&mut self) {
        self.hits.clear();
    }

    /// The puppet took an entity in its hand as a tool: the validity term `HasTool` answers yes
    /// for the generic tool, and the brain hears the `ToolPicked` moment (T09-175).
    pub fn note_tool_picked(&mut self) {
        self.holds_picked = true;
        self.tool_picked = true;
    }

    /// What the puppet picked up has left its hand.
    pub fn note_picked_tool_gone(&mut self) {
        self.holds_picked = false;
        self.tool_picked = false;
    }

    /// Whether the last [`Self::note_riding`] said it sits on a ride.
    pub(crate) fn sits(&self) -> bool {
        self.riding
    }

    /// Whether the puppet sits on a ride now (T09-523): a change from what it was raises
    /// `StartRiding` or `StopRiding` the next time the brain can hear it. A change back before it
    /// was heard cancels it.
    pub fn note_riding(&mut self, riding: bool) {
        if riding == self.riding {
            return;
        }
        self.riding = riding;
        self.ride_change = match self.ride_change {
            Some(_) => None,
            None => Some(riding),
        };
    }

    /// Getting on or off a ride waits for the brain to hear it (T09-523).
    #[must_use]
    pub fn hears_ride_change(&self) -> bool {
        self.ride_change.is_some()
    }

    /// `SetDesiredState`: the state the next think point switches to.
    pub fn request_state(&mut self, state: u16) {
        self.desired_state = Some(state);
    }

    /// The state asked for and not switched to yet.
    #[must_use]
    pub fn desired_state(&self) -> Option<u16> {
        self.desired_state
    }

    /// The puppet's foes all died: the next think tick raises `AllFoesDied` and the foe is
    /// lost.
    pub fn foes_died(&mut self) {
        self.foe_died = true;
    }

    /// Whether the next think tick raises `AllFoesDied` ([`Self::foes_died`] was called).
    #[must_use]
    pub fn foes_died_pending(&self) -> bool {
        self.foe_died
    }

    /// How many hits wait for their `Damage` moment.
    #[must_use]
    pub fn pending_hits(&self) -> usize {
        self.hits.len()
    }

    /// Whether `Born` and the first `BeginState` were raised.
    #[must_use]
    pub fn is_booted(&self) -> bool {
        self.booted
    }

    /// The health term's record at AI-clock time `now` for a puppet with `health` of `nominal`.
    #[must_use]
    pub fn health_record(&self, health: i32, nominal: i32, now: f32) -> HealthRecord {
        let in_burst = self.last_hit_at.is_some_and(|t| now - t <= BURST_SECONDS);
        HealthRecord {
            health,
            nominal,
            last_damage: self.last_damage,
            accumulated: if in_burst { self.accumulated } else { 0 },
            hit_this_instant: self.last_hit_at == Some(now),
        }
    }

    /// Fold one hit into the last-damage record at time `now`.
    fn apply_hit(&mut self, hit: PendingHit, now: f32) {
        if self.last_hit_at.is_some_and(|t| now - t > BURST_SECONDS) {
            self.accumulated = 0;
        }
        self.accumulated = self.accumulated.saturating_add(hit.amount);
        self.last_damage = hit.amount;
        self.last_hit_at = Some(now);
    }
}

/// What raising a moment needs to know about the tick (all of it already worked out by
/// [`crate::entities::GameplayWorld::think_ai`]).
#[derive(Clone, Copy, Debug)]
pub struct MomentEnv<'a> {
    /// The AI clock, seconds.
    pub now: f32,
    /// This tick's length.
    pub dt: f32,
    /// Horizontal distance to the foe's steer target, `None` without a foe.
    pub horizontal_distance: Option<f32>,
    /// How long a melee swing keeps the puppet busy (`AiProfile::attack_cooldown`).
    pub melee_busy: f32,
    /// The puppet's fixed random number.
    pub puppet_rnd: f32,
    /// The difficulty's `dif_fThinkFrequencyMultiplier` (T09-031b, [`brain::next_think`]).
    pub think_multiplier: f32,
    /// What the actions need to know (`brain::ExecContext`).
    pub exec: &'a ExecContext,
    /// Where the players are (the camera positions).
    pub players: &'a [Vec3],
    /// Where the puppet's foe is, while it is there.
    pub foe_position: Option<Vec3>,
    /// A player is in sight this tick (the foe candidates flag).
    pub candidate_seen: bool,
    /// The world-info entity's war-measure history.
    pub war: WarRing,
}

/// The situation record for `puppet` (`CacheAreaData`): `matched` is the band the lookup found,
/// the ratios follow `behavior-action-choice.md` section 1 (`-1` with no foe, `0` with a foe and
/// no band).
#[must_use]
pub fn build_situation(
    puppet: &PuppetRuntime,
    matched: Option<BandMatch<BandId>>,
    distance_ratio: f32,
    env: &MomentEnv<'_>,
) -> Situation {
    let board = &puppet.blackboard;
    let has_foe = board.foe.is_some();
    let (area_ratio, distance_ratio) = match (has_foe, matched) {
        (false, _) => (-1.0, -1.0),
        (true, None) => (0.0, 0.0),
        (true, Some(m)) => (m.area_ratio, distance_ratio),
    };
    let health_ratio = if puppet.max_health > 0.0 {
        (puppet.health / puppet.max_health).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // The foe at the position the engine tracks for it: live while it is there, else where it
    // was last seen.
    let foe_place = board
        .foe
        .map(|_| env.foe_position.unwrap_or(board.foe_last_seen));
    let facing = {
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let forward = rotation * Vec3::NEG_Z;
        (
            (-forward.x).atan2(-forward.z),
            forward.y.clamp(-1.0, 1.0).asin(),
        )
    };
    Situation {
        area: matched.map(|m| m.id.raw()),
        area_ratio,
        distance_ratio,
        health_ratio,
        state_duration: (env.now - board.state_started).max(0.0),
        health: puppet.moments.health_record(
            puppet.health as i32,
            puppet.max_health as i32,
            env.now,
        ),
        has_foe,
        has_foe_candidates: has_foe || env.candidate_seen,
        foe_is_player: board.foe.is_some_and(Foe::is_player),
        foe_in_knock_out: false,
        foe_melee_hit: false,
        foe_angle: foe_place.map(|p| foe_angle(facing.0, facing.1, p - puppet.position)),
        closest_player_distance: closest_index(puppet.position, env.players)
            .map(|i| env.players[i].distance(puppet.position)),
        tools: puppet
            .tools
            .tools
            .iter()
            .map(|t| t.spec.id.clone())
            .chain(
                puppet
                    .moments
                    .holds_picked
                    .then(|| PICKED_TOOL_ID.to_string()),
            )
            .collect(),
        war: env.war,
    }
}

/// Raise `moment` for `puppet` (module docs): rebuild the situation, search the instance, band,
/// state and behaviour-wide handlers, run what was chosen (a swing or a series of shots it
/// starts is a latent behaviour whose blows come from the runner, T09-087). `health` replaces the situation's health record (the `Damage` moment of
/// one hit). Answers whether an action started.
pub fn raise(
    puppet: &mut PuppetRuntime,
    moment: Moment,
    health: Option<HealthRecord>,
    env: &MomentEnv<'_>,
) -> bool {
    let Some(brain) = puppet.brain.take() else {
        return false;
    };
    let started = raise_with(puppet, &brain, moment, health, env);
    puppet.brain = Some(brain);
    started
}

fn raise_with(
    puppet: &mut PuppetRuntime,
    brain: &brain::PuppetBrain,
    moment: Moment,
    health: Option<HealthRecord>,
    env: &MomentEnv<'_>,
) -> bool {
    // A running generic behaviour clears the ability that lets moments be handled.
    if puppet.actions.is_busy() {
        return false;
    }
    let state = puppet.blackboard.state;
    let plan = brain::plan(
        brain,
        state,
        env.horizontal_distance,
        0.0,
        env.melee_busy,
        env.puppet_rnd,
        puppet.medium(),
    );
    let mut situation = build_situation(puppet, plan.matched, plan.distance_ratio, env);
    if let Some(h) = health {
        situation.health = h;
    }
    let handlers = brain::handlers(brain, state, &plan);
    let rng = puppet
        .blackboard
        .action_rng
        .get_or_insert_with(|| ActionRng::for_key(puppet.entity.to_u64()));
    let actions = &mut puppet.actions;
    let mut executed: Option<Executed> = None;
    let handled = handle_moment(
        handlers,
        moment,
        &situation,
        rng,
        &mut |action| match action {
            AttackAction::Behavior(index) => {
                executed = brain::execute_in(brain, *index, env.exec, actions, &situation);
                executed.is_some()
            }
            _ => true,
        },
    );
    if !handled.started() {
        return false;
    }
    // A swing or a series of shots an event started is a latent behaviour now: its blows and
    // shots come from the runner as the animation reaches them.
    if let Some(Executed::ChangeState(s)) = executed {
        puppet.moments.request_state(s);
    }
    // `ResetActionTime`: the next think point is a think period after this action.
    let area_ratio = plan.matched.map_or(-1.0, |m| m.area_ratio);
    puppet.ai.start_think(brain::next_think(
        &plan,
        area_ratio,
        env.puppet_rnd,
        env.think_multiplier,
        rng,
    ));
    true
}

/// `ExecuteAIMoment` (T09-020a): once the brain can handle moments, run the named moment of the
/// puppet's own handler. A name the handler does not have does nothing. Returns the clip the
/// moment started, if it started one (T09-020c: it may carry melee blasts).
pub fn raise_forced(puppet: &mut PuppetRuntime, env: &MomentEnv<'_>) -> Option<String> {
    if puppet.actions.is_busy() {
        return None;
    }
    let name = puppet.script.forced_moment.take()?;
    let (Some(mut brain), Some(instance)) = (puppet.brain.take(), puppet.script.instance.clone())
    else {
        return None;
    };
    if brain.def.named_moment(&name).is_none()
        && let Ok(def) = brain.def.with_instance(&instance)
    {
        brain.def = std::sync::Arc::new(def);
    }
    if let Some(handler) = brain.def.named_moment(&name) {
        let situation = build_situation(puppet, None, -1.0, env);
        let rng = puppet
            .blackboard
            .action_rng
            .get_or_insert_with(|| ActionRng::for_key(puppet.entity.to_u64()));
        let actions = &mut puppet.actions;
        let handlers = Handlers {
            instance: Some(handler),
            band: None,
            state: None,
            behaviour: None,
        };
        handle_moment(
            handlers,
            Moment::Action,
            &situation,
            rng,
            &mut |action| match action {
                AttackAction::Behavior(index) => {
                    brain::execute_in(&brain, *index, env.exec, actions, &situation).is_some()
                }
                _ => true,
            },
        );
    }
    puppet.brain = Some(brain);
    puppet.actions.plain_animation().map(str::to_string)
}

/// Everything the brain raises as an event this tick, in the order the original meets them
/// (module docs): the boot (`BeginState`, `Born`), the state change the last think point asked
/// for (`EndState`, `BeginState`), the death of the foe (`AllFoesDied`, then the foe is lost),
/// a new foe (`FoeAssigned`), and each hit (`Damage`). A puppet with no real behaviour raises
/// nothing.
pub fn raise_events(puppet: &mut PuppetRuntime, env: &MomentEnv<'_>) {
    if puppet.brain.is_none() {
        return;
    }
    if !puppet.moments.booted {
        puppet.moments.booted = true;
        raise(puppet, Moment::BeginState, None, env);
        raise(puppet, Moment::Born, None, env);
    }
    // T09-020f: a state asked for while a generic action runs is applied at the think point
    // that comes as soon as the action has finished (the brain thinks again when its behaviour
    // action ends), not a whole think period later: the Transformer of `6_5_bossarena`, hurt
    // while he shoots, turns `Flying` before his script's waiting tactic, one second on, has
    // walked him to the place under its first marker in the air.
    if puppet.moments.desired_state.is_some() && puppet.actions.is_busy() {
        puppet.moments.state_after_action = true;
    }
    // The think point applies a desired state first, when moments can be handled.
    if let Some(next) = puppet.moments.desired_state
        && (puppet.ai.attack_cooldown <= env.dt || puppet.moments.state_after_action)
        && !puppet.actions.is_busy()
    {
        puppet.moments.desired_state = None;
        puppet.moments.state_after_action = false;
        if next != puppet.blackboard.state {
            raise(puppet, Moment::EndState, None, env);
            brain::enter_state(&mut puppet.blackboard, next, env.now);
            raise(puppet, Moment::BeginState, None, env);
        }
    }
    if std::mem::take(&mut puppet.moments.foe_died) && puppet.blackboard.foe.is_some() {
        raise(puppet, Moment::AllFoesDied, None, env);
        puppet.blackboard.forget();
    }
    let foe = puppet.blackboard.foe;
    if foe != puppet.moments.known_foe {
        puppet.moments.known_foe = foe;
        if foe.is_some() {
            raise(puppet, Moment::FoeAssigned, None, env);
            if !std::mem::replace(&mut puppet.moments.had_foe, true) {
                // The first foe of the brain's life: its next think point is immediate.
                puppet.ai.attack_cooldown = 0.0;
                puppet.moments.think_at_once = true;
            }
        }
    }
    // T09-078: a brain with no foe thinks every 1 to 2 seconds (a period of `1 + u`, not shortened
    // by the difficulty's think frequency) and raises `Idle` each time, as long as it is free to
    // act: this is what makes the civilians' `ThrowItem` state walk up to the player, and what
    // starts the wandering and looking about of a puppet nobody has seen.
    if puppet.blackboard.foe.is_none() && !puppet.script.ai_disabled && !puppet.actions.is_busy() {
        puppet.moments.idle_in -= env.dt;
        if puppet.moments.idle_in <= 0.0 {
            let draw = puppet
                .blackboard
                .action_rng
                .get_or_insert_with(|| ActionRng::for_key(puppet.entity.to_u64()))
                .next_unit();
            puppet.moments.idle_in = idle_period(draw);
            raise(puppet, Moment::Idle, None, env);
        }
    }
    // T09-175: an entity was taken as a tool. **Stand-in**: the moment waits for the puppet to
    // be free (the original raises it when the tool is attached and a busy brain misses it).
    if puppet.moments.tool_picked && !puppet.actions.is_busy() {
        puppet.moments.tool_picked = false;
        raise(puppet, Moment::ToolPicked, None, env);
        // The think timer only runs for a puppet with a foe; the state this asked for is to be
        // applied at the next tick, as the first foe's think point is.
        if puppet.moments.desired_state.is_some() {
            puppet.ai.attack_cooldown = 0.0;
        }
    }
    // T09-523: the puppet got on a ride or off it (`OnStartRiding`, `OnStopRiding` of the brain).
    // **Stand-in**: like `ToolPicked`, it waits for the puppet to be free (the original queues a
    // moment it cannot handle).
    if !puppet.actions.is_busy()
        && let Some(started) = puppet.moments.ride_change.take()
    {
        let moment = if started {
            Moment::StartRiding
        } else {
            Moment::StopRiding
        };
        raise(puppet, moment, None, env);
        if puppet.moments.desired_state.is_some() {
            puppet.ai.attack_cooldown = 0.0;
        }
    }
    let hits = std::mem::take(&mut puppet.moments.hits);
    for hit in hits {
        puppet.moments.apply_hit(hit, env.now);
        let record =
            puppet
                .moments
                .health_record(hit.health_after, puppet.max_health as i32, env.now);
        raise(puppet, Moment::Damage, Some(record), env);
    }
}

#[cfg(test)]
#[path = "ai_moments_tests.rs"]
mod tests;
