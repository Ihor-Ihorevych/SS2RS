//! A puppet's brain on a real `.cb` behaviour (roadmap T09-063): which band and handlers apply at
//! a distance, what a chosen action does, and when the next think point is due.
//!
//! [`crate::behavior`] is the data (compiled from `ss2-format-cb`), [`crate::action_select`] the
//! weighted selection, [`crate::ai`] the band lookup and the pacing; this module joins them for one
//! puppet, so [`crate::entities::GameplayWorld::think_ai`] only asks questions.
//!
//! ## Which actions run
//!
//! [`resolve_action`] / [`execute`] run, of the 25 action classes the shipped files use:
//!
//! * `SBAChangeState`: the puppet's `.cb` state becomes the named one (`brain-classes.md`
//!   section 3.2: it is only *requested* here, and the next think point switches, raising
//!   `EndState` and `BeginState`: [`crate::ai_moments`], T09-079).
//! * Every other class but two goes to the puppet's [`ActionRunner`] ([`crate::action_run`],
//!   T09-086): animations, waits, local moves, `SBAList` groups (latent, they stop the brain
//!   thinking until they end), the instant ones (sounds, die, emotion, shield, crouch, foe and
//!   ability control ...) and, since T09-087, **`SBAMelee` and `SBAShoot`**: the swing and the
//!   series of shots are latent behaviours too ([`crate::attack_run`]), with the id naming the
//!   attack of the puppet's `.ep` (`ma_idName`, `sp_idName`, `enemy-runtime-behavior.md` section
//!   1). [`execute_in`] is the entry the think loop uses; [`execute`] answers only the state
//!   change.
//!
//! `SBARunOverFoe` and `SBALeapOntoFoe` run by their `.ep` records ([`crate::charge`]).
//!
//! An id the puppet's `.ep` does not know (`levitator.cb`'s `Kick`, `zumzum.cb`'s three shots,
//! `enemy-runtime-behavior.md` section 1) makes the action fail, as the original's console error
//! and "does nothing" do (`puppet-attacks.md` section 7).
//!
//! ## Pacing
//!
//! After every think point the next one is due after the band's period graph
//! ([`think_period`], `behavior-action-choice.md` section 7), randomised per puppet. A latent
//! behaviour (an animation, a swing, a series of shots, a list ...) stops the brain thinking while
//! it runs, and the action timer restarts when it ends ([`crate::action_run`]). A band with period
//! 0 (83 of 381) thinks every tick until something starts.

use std::sync::Arc;

use ss2_format_cb::{ActionKind, Medium, VelocityAdjuster};

use crate::action_run::{self, ActionRunner};
use crate::action_select::{BandTiming, Handlers, Situation, UnitRng, think_period};
use crate::ai::{AiState, BandId, BandMatch, Blackboard, Engagement, band_lookup};
use crate::behavior::{CompiledBand, CompiledBehavior};
use crate::enemy_attacks::{AttackAction, AttackTables, MeleeAttack, ShootAttack};
use crate::movers::MoverKind;
use crate::projectile::ProjectileClass;
use ss2_core::math::Vec3;

/// A puppet's behaviour and the attack records its action ids name.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PuppetBrain {
    /// The compiled `.cb` (shared by every puppet of the same file).
    pub def: Arc<CompiledBehavior>,
    /// The puppet's own `.ep` attacks by id.
    #[serde(default)]
    pub attacks: AttackTables,
}

/// What [`resolve_action`] makes of a chosen action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resolved<'a> {
    /// A melee attack of the puppet's `.ep`.
    Melee(&'a MeleeAttack),
    /// A shooting process of the puppet's `.ep`.
    Shoot(&'a ShootAttack),
    /// Switch to the `.cb` state with this index.
    ChangeState(u16),
    /// An action class the puppet's [`ActionRunner`] runs ([`crate::action_run`]).
    Runner,
    /// An id the puppet's `.ep` (or the behaviour's state list) does not have: the action fails.
    Missing,
    /// An action class that is parsed but not executed yet.
    Unsupported(&'a str),
}

/// What an executed action means for the caller.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Executed {
    /// A melee blow of this raw damage (what a swing's `Melee blast` event does,
    /// [`crate::attack_run`]).
    Melee {
        /// `mb_slDamage`.
        damage: f32,
        /// The blow's geometry (T09-113).
        blow: crate::enemy_attacks::Blow,
    },
    /// A shot (what a series' `Shoot blast` event does).
    Shoot {
        /// The blast's projectile (`None`: a bullets-only blast, not modelled).
        projectile: Option<ProjectileClass>,
        /// How many to launch.
        blast_count: u32,
        /// How the blast is aimed and where it leaves from (T09-113).
        aim: crate::aim::ShotAim,
    },
    /// A shot of bullets (T09-112): what a series' `Shoot blast` event of a bullets blast does.
    Bullets {
        /// The blast's bullets.
        shot: crate::enemy_bullets::BulletShot,
        /// How the blast is aimed and where it leaves from (T09-113).
        aim: crate::aim::ShotAim,
    },
    /// The state changes.
    ChangeState(u16),
    /// The puppet's [`ActionRunner`] took the action (an instant one, already applied, or a
    /// latent behaviour that now runs).
    Handled,
    /// A leap touched somebody (T09-884).
    Touch {
        /// `la_slInflictedDamage`.
        damage: f32,
        /// Whom it touched.
        by: crate::foe::Foe,
        /// What it does to him.
        blow: crate::enemy_attacks::Blow,
    },
}

/// The geometry [`execute`] needs, and what the [`ActionRunner`]'s classes read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExecContext {
    /// Horizontal distance to the foe, `None` without one.
    pub horizontal_distance: Option<f32>,
    /// 3-D distance from the puppet's eye to the foe, only when the foe was seen this tick.
    pub reach_distance: Option<f32>,
    /// Slack added to a melee blast radius (the existing `MELEE_REACH_SLACK`).
    pub melee_slack: f32,
    /// The puppet's AI clock, seconds (what the auto-off times count from).
    pub now: f32,
    /// The player closest to the puppet at any distance (an index into the player list),
    /// `None` without a player (`CBAForcePlayerFoe` fails then).
    pub closest_player: Option<usize>,
    /// The brain's mover reason is `MR_AREA` (a local move may only start then).
    pub mover_is_area: bool,
    /// The brain's mover is a tactic's or the navigation's (mover reason neither `MR_NONE` nor
    /// `MR_AREA`): a shooting process then does not force its own mover on the puppet
    /// (`PrepareForCGS`, T09-020b).
    pub mover_held: bool,
    /// The pitch of a legged flier's look, radians, positive up (0 for an aircraft and for a
    /// walker; [`crate::air_pass`]).
    pub look_pitch: f32,
    /// The puppet is flying ([`Self::look_pitch`]).
    pub flies: bool,
    /// The puppet is a legged one (emotion and shield actions refuse otherwise; here: not a
    /// fixed mount).
    pub legged: bool,
    /// The puppet's facing, horizontal and unit.
    pub forward: Vec3,
    /// Unit horizontal direction from the puppet to the foe it steers at, `None` without one.
    pub foe_direction: Option<Vec3>,
    /// The puppet's nominal speed, metres per second (`GetCurrentNominalVelocity`).
    pub nominal_speed: f32,
    /// How long a swing lasts when its animation is not known ([`crate::ai::AiProfile::attack_cooldown`],
    /// the shared stand-in, [`crate::attack_run`]).
    pub melee_busy: f32,
    /// The puppet can see its foe (`CanSeeFoe(0)`: a line of sight to the foe itself, not the
    /// perception cone): what a melee swing and a shot need to start.
    pub foe_visible: bool,
    /// Distance from the puppet (the line from its feet to its eyes) to the foe's real position
    /// (whether or not it is seen now), `None` without a foe: what a swing's blow is measured
    /// by when it has no attachment geometry.
    pub foe_distance: Option<f32>,
    /// Seconds the puppet needs to turn from where it looks to the foe (`GetMatchDesiredLookTime`),
    /// 0 when it cannot turn or has no foe.
    pub turn_time: f32,
    /// How fast its look turns, radians per second (T09-868); 0 for one that turns its whole body.
    pub look_speed: f32,
    /// How its upper body is turned to what it looks at, and its barrels with it (T09-868).
    pub aiming: crate::spine_look::Aiming,
    /// The angle between the puppet's front and the direction to the foe, degrees, `None`
    /// without a foe (`sp_fStopAttackAngle`).
    pub foe_angle_deg: Option<f32>,
    /// The puppet's model-to-world transform with its stretch (what an attachment's model-space
    /// placement is taken through, T09-113, T09-147).
    pub model: ss2_core::math::Mat4,
    /// The foe's body (the player's capsule), `None` without a foe: what a blow is measured
    /// against from its attachment.
    pub foe_body: Option<crate::enemy_bullets::PlayerBody>,
    /// The puppet's own fixed random number in `[0, 1)` (`en_fRnd`'s stand-in): the circling
    /// direction a forced mover draws.
    pub puppet_rnd: f32,
    /// Where the puppet is.
    pub position: Vec3,
    /// The floor point under the foe it steers at, `None` without one.
    pub foe_point: Option<Vec3>,
    /// The puppet is in the air (a jump or a fall).
    pub airborne: bool,
    /// Whom the body of a leaping puppet touches ([`crate::charge::touched`]).
    pub touching: Option<crate::charge::Touch>,
    /// The shots its primary and secondary fire keys have left (`macSetPrimaryAmmo`, `macSetSecondaryAmmo`);
    /// `None`: no limit (T09-246).
    pub ammo: [Option<i64>; 2],
}

/// Look up what the action at `index` of the behaviour's table is.
#[must_use]
pub fn resolve_action(brain: &PuppetBrain, index: u32) -> Resolved<'_> {
    let Some(kind) = brain.def.action(index) else {
        return Resolved::Missing;
    };
    match kind {
        ActionKind::Melee { id } => brain
            .attacks
            .melee_named(id)
            .map_or(Resolved::Missing, Resolved::Melee),
        ActionKind::Shoot(s) => brain
            .attacks
            .shoot_named(&s.id)
            .map_or(Resolved::Missing, Resolved::Shoot),
        ActionKind::ChangeState { state } => brain
            .def
            .state_index(state)
            .and_then(|i| u16::try_from(i).ok())
            .map_or(Resolved::Missing, Resolved::ChangeState),
        other if action_run::handles(other) => Resolved::Runner,
        other => Resolved::Unsupported(other.class_name()),
    }
}

/// Whether the game layer executes this action class (module docs).
#[must_use]
pub fn is_executable(kind: &ActionKind) -> bool {
    matches!(kind, ActionKind::ChangeState { .. }) || action_run::handles(kind)
}

/// Run the action at `index` for the puppet, the whole set of classes: the three
/// [`execute`] answers itself, the rest through `runner` with `situation` the situation that chose
/// the action (a list tests its members' terms against it). `Some` when it started, `None`
/// when it was refused.
#[must_use]
pub fn execute_in(
    brain: &PuppetBrain,
    index: u32,
    ctx: &ExecContext,
    runner: &mut ActionRunner,
    situation: &Situation,
) -> Option<Executed> {
    match resolve_action(brain, index) {
        Resolved::Runner | Resolved::Melee(_) | Resolved::Shoot(_) => {
            runner.start(brain, index, ctx, situation)
        }
        _ => execute(brain, index, ctx),
    }
}

/// Run a state-change action at `index`: `Some` when it started, `None` when it was refused (or
/// is another class: [`execute_in`]).
#[must_use]
pub fn execute(brain: &PuppetBrain, index: u32, _ctx: &ExecContext) -> Option<Executed> {
    match resolve_action(brain, index) {
        Resolved::ChangeState(i) => Some(Executed::ChangeState(i)),
        _ => None,
    }
}

/// One puppet's band situation this tick (module docs of [`plan`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BrainPlan {
    /// What the pacing and the chase need: the real speed and no stopping distance (the
    /// band's mover decides how close to get; thinking happens in every band and beyond).
    pub engagement: Engagement,
    /// The matched band, `None` with no foe or beyond the last band.
    pub matched: Option<BandMatch<BandId>>,
    /// The mover the matched band selects (`TowardsFoe` with no band or no mover).
    pub mover: MoverKind,
    /// The distance divided by the behaviour's first range member (`brain-movement.md` section
    /// 2.2 step 5), `-1` without a band.
    pub distance_ratio: f32,
    /// The medium the lookup used (the puppet's: [`crate::motion::Motion::medium`]).
    pub medium: Medium,
    /// The matched band's think timing, `None` with no band.
    pub timing: Option<BandTiming>,
    /// The puppet's `en_ava` while this plan holds: the matched band's velocity adjuster, all
    /// ones with no band (`brain-movement.md` section 2.3). Its speed is already in
    /// [`Self::engagement`]; the rotation multipliers scale the turn rates ([`crate::facing`]).
    pub velocity: VelocityAdjuster,
    /// The matched band's mover's `mc_bLookAtFoe` (set with no band: the default mover's).
    pub look_at_foe: bool,
    /// The minimum and maximum time between two turns of a circling mover
    /// ([`CompiledBand::circle_flip`]), `None` when the band's mover does not circle or never
    /// turns round.
    pub circle_flip: Option<(f32, f32)>,
}

/// The band lookup of `brain`'s current state (`brain-movement.md` section 2.2) for a foe at
/// `horizontal_distance` (`None`: no foe), with the matching mover, speed and timing.
///
/// `chase_speed` is the puppet's nominal speed times its own multipliers
/// ([`crate::motion::puppet_speed_multiplier`]); it is scaled by the band's share
/// ([`CompiledBand::speed_factor`]: velocity adjuster and mover). `medium` is the puppet's own
/// ([`crate::motion::Motion::medium`]). `attack_cooldown` is the provisional pacing the
/// engagement carries until a think point replaces it.
#[must_use]
pub fn plan(
    brain: &PuppetBrain,
    state: u16,
    horizontal_distance: Option<f32>,
    chase_speed: f32,
    attack_cooldown: f32,
    puppet_rnd: f32,
    medium: Medium,
) -> BrainPlan {
    let def = &brain.def;
    let state_index = usize::from(state);
    let matched = def
        .states
        .get(state_index)
        .and_then(|s| horizontal_distance.and_then(|d| band_lookup(s.lookup(medium), d)));
    let band: Option<&CompiledBand> = matched.and_then(|m| {
        def.states
            .get(state_index)
            .and_then(|s| s.band(medium, m.id))
    });
    let distance_ratio = match (matched, horizontal_distance) {
        (Some(_), Some(d)) if def.active_range > 0.0 => d / def.active_range,
        _ => -1.0,
    };
    // The last band's "next band distance" is the behaviour's active range.
    let matched = matched.map(|m| BandMatch {
        next: m.next.or(Some(def.active_range)),
        ..m
    });
    BrainPlan {
        engagement: Engagement {
            chase_speed: chase_speed * band.map_or(1.0, CompiledBand::speed_factor),
            engage_range: f32::INFINITY,
            attack_cooldown,
        },
        matched,
        mover: band.map_or(MoverKind::TowardsFoe, |b| b.mover_kind(puppet_rnd)),
        distance_ratio,
        medium,
        timing: band.map(|b| b.timing.clone()),
        velocity: band.map_or_else(VelocityAdjuster::default, |b| b.velocity),
        look_at_foe: band.is_none_or(CompiledBand::look_at_foe),
        circle_flip: band.and_then(CompiledBand::circle_flip),
    }
}

/// The handlers that apply to the `Action` moment now: the matched band's, the state's and the
/// behaviour-wide one, before them all the puppet's own (`behavior-action-choice.md` section 3). The event moments of [`crate::ai_moments`] use the same levels.
#[must_use]
pub fn handlers<'a>(
    brain: &'a PuppetBrain,
    state: u16,
    plan: &BrainPlan,
) -> Handlers<'a, AttackAction> {
    let state = brain.def.states.get(usize::from(state));
    Handlers {
        instance: brain.def.instance(),
        band: plan
            .matched
            .and_then(|m| state.and_then(|s| s.band(plan.medium, m.id)))
            .map(|b| &b.handler),
        state: state.map(|s| &s.handler),
        behaviour: Some(&brain.def.handler),
    }
}

/// The delay to the next think point (`behavior-action-choice.md` section 7), at least
/// [`crate::action_select::MIN_THINK_DELAY`]. A fresh draw is taken from `rng` only when the
/// formula needs one (no band, or a band without a graph). `think_multiplier` is the
/// difficulty's `dif_fThinkFrequencyMultiplier` (T09-031b): the period is divided by it.
pub fn next_think(
    plan: &BrainPlan,
    area_ratio: f32,
    puppet_rnd: f32,
    think_multiplier: f32,
    rng: &mut dyn UnitRng,
) -> f32 {
    let needs_draw = plan.timing.as_ref().is_none_or(|t| t.period.is_none());
    let u = if needs_draw { rng.next_unit() } else { 0.0 };
    // `think_delay(now, period, now)`: the delay is counted from the action just started.
    crate::action_select::think_delay(
        0.0,
        think_period(
            plan.timing.as_ref(),
            area_ratio,
            puppet_rnd,
            think_multiplier,
            u,
        ),
        0.0,
    )
}

/// The think-point entity's answer to the foe (or the brain) changing band, medium or state
/// (`behavior-entity-classes.md` section 6): the pending think point is timed again with the new
/// band's period, so walking into a band that thinks at once makes it think at once.
///
/// `behaviour_running`: a generic behaviour has taken the oscillator's place; nothing is pending.
pub fn retime_think(
    ai: &mut AiState,
    plan: &BrainPlan,
    state: u16,
    behaviour_running: bool,
    period: impl FnOnce() -> f32,
) {
    let area = (state, plan.medium as u8, plan.matched.map(|m| m.id.raw()));
    let changed = ai.think_area.replace(area).is_some_and(|old| old != area);
    if changed && !behaviour_running {
        ai.retime_think(period());
    }
}

/// Attach `state` to a puppet's blackboard (`en_idDefaultState`, `now` the state's start).
pub fn enter_state(board: &mut Blackboard, state: u16, now: f32) {
    board.state = state;
    board.state_started = now;
}

#[cfg(test)]
#[path = "brain_tests.rs"]
mod tests;
