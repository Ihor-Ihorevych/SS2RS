//! AI framework (a) — roadmap T09-041 ("T09-010 split" in `docs/roadmap/T09-gameplay.md`):
//! sight perception, nearest-visible-player target choice and a minimal idle/chase/attack state
//! machine. T09-041 itself had **no navmesh, no bands, no movers, no tactics**; T09-042 added the
//! blackboard and distance-band lookup; **T09-043 adds the real mover catalogue
//! (`crate::movers`) and the mover-selection/keep rules**, replacing the original slice's
//! hard-coded straight-line chase; **T09-044 adds the real action selection**
//! (`crate::action_select`: weighted draw, validity terms, the three handler levels, the think
//! period), called from [`step_gated`] at every attack think point; **T09-063 feeds it the real
//! `.cb` behaviour** (`crate::behavior`, `crate::brain`): the per-state, per-medium band lists
//! for [`band_lookup`], the real handlers, and the band's own think period through
//! [`step_thinking`]; the two-band melee/shoot list built from the `.ep` record is only the
//! fallback for a puppet without a loadable `.cb`. **T09-045 adds the navigation mover**
//! (`crate::navigation`): a mover whose straight line to the foe is not free on the level's nav
//! mesh asks for navigation and the puppet walks a path over the mesh; without a mesh, or for a
//! puppet that may not navigate, every mover still walks straight at its own goal point.
//! **T09-046 adds tactics and patrols** (`crate::tactics`, `crate::patrol`, `crate::markers`): a
//! pending tactic replaces any mover, a tactic's marker mover walks the puppet along the level's
//! path markers, and the brain's own patrol walks one without a foe. Still missing: aggro/leash
//! across co-op players (T09-047).
//!
//! Runs once per tick from [`crate::play::PlaySession::update`], the `main-loop.md` think
//! queue's `Phase::Ai` slot mapped onto this crate's own flat, hand-sequenced update (there is no
//! `ss2_sim::Schedule` in play sessions yet; T09-017's `ai_budget` scheduler is for when there
//! are enough enemies to need staggering, T09-017b).
//!
//! ## Perception (`docs/re/brain-senses.md`)
//!
//! [`AiProfile::default`] uses the data's own **global** numbers: a 100 m standard see distance
//! and a 360 degree field of view (`min_cos = -1.0`: "360 degrees ... rejects nothing", section
//! 4) — through [`ss2_physics::visibility::Perception`], a ray cast that excludes the looker's
//! own collider and treats a clear hit on the target itself as seeing it. A puppet's forward
//! facing is not tracked yet (no steering exists before T09-043), so
//! [`GameplayWorld::think_ai`](crate::entities::GameplayWorld::think_ai) passes a fixed forward
//! vector; it has no effect at `min_cos = -1.0` (every direction is inside the cone), and a
//! future slice that narrows the field of view for a specific sensitivity must also add real
//! facing.
//!
//! ## Target choice
//!
//! The nearest player (by straight-line distance) seen in full (`Seen::Full`) by the puppet's
//! own [`Perception::look`]; a player not seen at all is skipped; ties keep the earlier index.
//! "Across co-op players" (T09-010's own line) here just means *try every position handed in and
//! keep the nearest visible one* — ranking foes by hostility and reassigning when one is lost is
//! T09-047's job.
//!
//! ## The state machine
//!
//! [`AiPhase::Idle`] (no visible foe) · [`AiPhase::Chase`] (visible, farther than
//! [`Engagement::engage_range`], the horizontal (X/Z) distance, `brain-movement.md` section
//! 2.1's own "horizontal distance to the foe, the vertical axis ignored"; no ground-following,
//! no gravity, that is T07-013/T09-045's navmesh job) · [`AiPhase::Attack`] (visible, within
//! range: pace one attack per [`Engagement::attack_cooldown`]). This phase split only paces
//! **attacks** now (T09-043): **movement** is [`crate::movers`]'s own job, selected and kept per
//! `brain-movement.md` section 3 ([`Blackboard::mover`]/[`Blackboard::observe_band`]) and run by
//! [`step`] every tick regardless of phase — a puppet in [`AiPhase::Attack`] still moves exactly
//! as much as its own mover (`DontMove`, `CircleAroundFoe`, ...) says, which is usually "not at
//! all", but is no longer hard-coded into `step` the way T09-041's straight-line chase was.
//! **Which** attack fires (melee or a ranged shot, T09-048's own per-enemy numbers,
//! `crate::enemy_attacks`) is decided by the caller
//! ([`crate::entities::GameplayWorld::think_ai`]) from the current distance, just before and just
//! after calling [`step`], since that decision needs the puppet's own resolved attack record,
//! which this module does not depend on (`crate::enemy_attacks` depends on this module's
//! [`AiProfile`] for its own fallback, so the dependency cannot run the other way).
//!
//! ## Perception stays shared; speed/range/damage no longer do
//!
//! [`AiProfile`] (sight range, field of view, eye height, and — **provisional**, labelled, none
//! of it measured — a fallback chase speed/attack range/damage/cooldown) is still the one shared
//! profile for **perception**, and the **fallback** attack numbers for a puppet whose own `.ep`
//! record does not resolve (`crate::enemy_attacks::EnemyAttackProfile::fallback`). A puppet that
//! *does* resolve its own record no longer uses [`AiProfile::chase_speed`]/`attack_range`/
//! `attack_damage` at all — [`Engagement`] carries whichever numbers actually apply to it this
//! tick (T09-048). [`AiProfile::attack_cooldown`] (1 s) and [`AiProfile::eye_height`] (1 m) have
//! no source at all: a placeholder pace and a person-sized guess. A puppet whose parameter file
//! is resolved has its eyes where its body record puts them, at its stretch
//! (`crate::entities::PuppetRuntime::eye_point`, T09-147).
//!
//! ## Damage
//!
//! An attack now actually hurts the player (T09-006): `crate::play::PlaySession::update` reads
//! each [`AttackEvent`]'s [`AttackKind`] — a melee hit goes through
//! `crate::player::PlayerVitals::receive` (T09-003's unified [`crate::damage::receive_damage`]
//! pipeline, exactly as T09-041 left it) directly; a ranged shot (T09-048) spawns a real
//! projectile into `crate::projectile::ProjectileWorld` instead, which then damages the player
//! once it arrives (`crate::play` module docs on why that is not a sweep-based touch like a
//! puppet's own).

use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, SpatialQuery};
use ss2_physics::visibility::{Perception, Seen, SightParams};
use ss2_sim::EntityId;

use crate::foe::Foe;

/// A puppet's minimal behaviour state (module docs). `Default` is a freshly spawned puppet:
/// idle, with no attack pacing debt (so its first attack, once in range, fires at once).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AiState {
    /// The current phase.
    pub phase: AiPhase,
    /// Seconds until the next attack may fire.
    pub attack_cooldown: f32,
    /// The whole delay the running countdown was set to ([`Self::start_think`]).
    pub think_span: f32,
    /// The state, medium and band a brain's countdown was timed for.
    pub think_area: Option<(u16, u8, Option<u32>)>,
}

impl AiState {
    /// Time the next think point `delay` seconds after the action-time reset.
    pub fn start_think(&mut self, delay: f32) {
        self.attack_cooldown = delay;
        self.think_span = delay;
    }

    /// Time a pending think point again with another `period`, still counted from the same
    /// action-time reset. A think point that is already due stays due.
    pub fn retime_think(&mut self, period: f32) {
        if self.attack_cooldown > 0.0 {
            let elapsed = self.think_span - self.attack_cooldown;
            self.attack_cooldown = (period - elapsed).max(0.0);
            self.think_span = period;
        }
    }
}

/// The minimal state machine (module docs): no bands, no movers, no tactics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AiPhase {
    /// No visible foe.
    #[default]
    Idle,
    /// Walking straight toward a visible foe, outside attack range.
    Chase,
    /// Within attack range of a visible foe.
    Attack,
}

// ---- T09-042: blackboard & distance-band lookup --------------------------------------------
//
// `brain-movement.md` section 2's own band lookup, and a per-puppet blackboard mirroring
// `brain-classes.md`'s `SBrainEntity`/`brain-movement.md`'s `en_mcd` (the movement record) and
// `en_asd` (the action-selection record `CacheAreaData` fills). **Scope**: this crate has no
// `.cb` behavior-file reader (`crate::enemy_attacks` module docs: "Scope"), so there is no real
// band *list* to walk — only the two attack kinds `crate::enemy_attacks::EnemyAttackProfile`
// already resolves (melee, shoot) stand in for bands, as [`BandId::Melee`]/[`BandId::Shoot`].
// [`band_lookup`] itself is written generically against the spec's own rule (section 2.2) and is
// exercised directly by this module's tests against `brain-movement.md`'s own Kleer worked
// example (5 real bands), so the lookup rule itself is not simplified — only the band *list* an
// enemy without a `.cb` reader can supply is.

/// One distance band (`brain-movement.md` section 2.2): `distance` is `cba_fDistance`, the band's
/// own outer edge. A band list must be in strictly ascending `distance` order (the data's own
/// invariant, section 2.4: "132 of 132 non-empty lists ascending") — [`band_lookup`] does not sort
/// or validate this; an unsorted list just gives a wrong (not panicking) answer.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Band<Id> {
    /// The band's own identifier (`cba_idArea`; section 2.5: compared by identity, not object).
    pub id: Id,
    /// `cba_fDistance`, metres.
    pub distance: f32,
}

/// A successful [`band_lookup`] (`brain-movement.md` section 2.2 steps 4-5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandMatch<Id> {
    /// The matched band's own identifier.
    pub id: Id,
    /// The band's inner edge (the previous band's distance, or `0.0` for the first band).
    pub start: f32,
    /// The band's outer edge (`cba_fDistance`).
    pub end: f32,
    /// `1 - (d - start) / (end - start)`: `1.0` at the inner edge, `0.0` at the outer edge
    /// (section 2.2 step 5).
    pub area_ratio: f32,
    /// The next band's distance (`en_asd`'s third band number), `None` for the last band of the
    /// list: [`crate::brain::plan`] puts the behaviour's active range there, as the original does.
    pub next: Option<f32>,
}

/// What `CMCAwayFromFoe` backs away by with a foe and no band: the original leaves the record's
/// next-band distance at a practically unlimited number, so only the direction matters. 1000 km
/// stands for it (a number whose square is still finite).
pub const NO_BAND_NEXT_DISTANCE: f32 = 1.0e6;

/// The two attack kinds this crate can resolve without a `.cb` reader (module docs), standing in
/// for a real band's own identifier (`cba_idArea`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BandId {
    /// The melee blast's own band (`crate::enemy_attacks::MeleeAttack`).
    Melee,
    /// The shooting process's own band (`crate::enemy_attacks::ShootAttack`).
    Shoot,
    /// A band of a real `.cb` behaviour (T09-063): the index of its `cba_idArea` identifier in
    /// the behaviour's own interned name table (`crate::behavior::CompiledBehavior::area_name`),
    /// so two bands of different states or media with the same name are the **same area**
    /// (`brain-movement.md` section 2.5: the identifier is compared, not the band).
    Area(u16),
}

impl BandId {
    /// A stable number for the action-selection record's area id
    /// (`crate::action_select::Situation::area`): `0` and `1` for the two stand-in bands,
    /// `2 + index` for a real one.
    #[must_use]
    pub fn raw(self) -> u32 {
        match self {
            Self::Melee => 0,
            Self::Shoot => 1,
            Self::Area(i) => 2 + u32::from(i),
        }
    }
}

/// `MoveCharacter`'s own `MoverReason` (`brain-movement.md` section 1/3.1). Only
/// [`MoverReason::None`] and [`MoverReason::Area`] are ever set by this crate today — no
/// movers/tactics/navigation exist yet (T09-043's own job) — the rest are named here so that
/// slice can reuse [`Blackboard::mover_reason`] without a breaking change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MoverReason {
    /// `MR_NONE` (0): no mover, or no foe at all.
    #[default]
    None,
    /// `MR_AREA` (1): the band's own mover (or the default "towards the foe" with no band,
    /// section 3.2) — the only reason this crate's puppets ever have while chasing a foe.
    Area,
    /// `MR_FORCED` (2): not produced here (no `CBAForceMovingType`-equivalent).
    Forced,
    /// `MR_TACTIC` (3): not produced here (no tactics, T09-043+).
    Tactic,
    /// `MR_NAVIGATION` (4): the navigation mover is installed (`crate::navigation`, T09-045).
    Navigation,
    /// `MR_NAVIGATION_FAILED` (5): a plan failed and the puppet stands (`crate::navigation`).
    NavigationFailed,
}

/// `behavior-entity-classes.md` section 7.3's own "60 s" rule ("tracking state, hostility 2, foe
/// not seen for 60 s: `FoeLost`"), cited by `brain-senses.md` section 5.5 as the rule that
/// "applies when the foe is not seen". It is the foe *manager's* own number, not
/// `brain-movement.md`'s (which only says the movement record keeps the foe's last-seen position
/// and a seen flag, not a timeout) — used here anyway, labelled, since it is the only timed
/// number either spec gives for "how long before a puppet gives up on a foe it can no longer
/// see", and [`Blackboard::should_forget`]'s own doc names the source precisely.
pub const FOE_FORGET_TIME: f32 = 60.0;

/// Walk `bands` in file order and return the first whose [`Band::distance`] is **greater than**
/// `horizontal_distance` (`brain-movement.md` section 2.2 step 4: "a distance exactly equal to a
/// band's distance belongs to the next band"), or `None` with a negative distance (step 2: "no
/// foe"), an empty list, or a distance beyond every band (step 4). `bands` must already be sorted
/// ascending by distance (module docs).
#[must_use]
pub fn band_lookup<Id: Copy>(
    bands: &[Band<Id>],
    horizontal_distance: f32,
) -> Option<BandMatch<Id>> {
    if horizontal_distance < 0.0 {
        return None;
    }
    let mut start = 0.0;
    for (index, band) in bands.iter().enumerate() {
        if horizontal_distance < band.distance {
            let end = band.distance;
            let area_ratio = if horizontal_distance <= start {
                1.0
            } else {
                1.0 - (horizontal_distance - start) / (end - start)
            };
            return Some(BandMatch {
                id: band.id,
                start,
                end,
                area_ratio,
                next: bands.get(index + 1).map(|b| b.distance),
            });
        }
        start = band.distance;
    }
    None
}

/// The index of the player nearest to `from` at any distance (lowest index on a tie), `None`
/// with no player (`samGetClosestPlayer` with an unlimited radius).
#[must_use]
pub fn closest_index(from: Vec3, players: &[Vec3]) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, p) in players.iter().enumerate() {
        let d = p.distance_squared(from);
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// A per-puppet AI blackboard (module docs), mirroring `brain-classes.md`'s `SBrainEntity` and
/// `brain-movement.md`'s `en_mcd`/`en_asd`. Sim-safe: a flat struct of primitives, no
/// `HashMap`/`HashSet`, no wall-clock time — every time field is the caller's own running AI
/// clock (accumulated `dt`, `crate::entities::GameplayWorld::think_ai` module docs), never
/// `Instant`/`SystemTime`, so replay is deterministic.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Blackboard {
    /// The foe (`en_henFoe`): a player or another character ([`crate::foe`]); `None` when there
    /// is no foe at all (never acquired, or forgotten, [`Self::forget`]).
    pub foe: Option<Foe>,
    /// `en_vFoeLastSeenPos` (`brain-movement.md` section 1.1): the foe's last-seen position, zero
    /// when there has never been a foe.
    pub foe_last_seen: Vec3,
    /// `en_bFoeSeenOnLastTest` (section 1.1).
    pub foe_seen_on_last_test: bool,
    /// The current band's own identifier (`en_asd`'s area id, section 2.2 step 5), or `None` with
    /// no band (no foe, or the foe beyond every band).
    pub band: Option<BandId>,
    /// `en_mrMoverReason` (section 1/3.1).
    pub mover_reason: MoverReason,
    /// `en_tmMoverStarted`: this puppet's own AI-clock time the current mover (reason + band)
    /// started (section 3.4: "a mover that is re-chosen ... starts over"; [`Self::observe_band`]
    /// resets it exactly on a band-identifier change, section 3.1's own "kept" rule).
    pub mover_started: f32,
    /// The AI-clock time the current foe was assigned (`en_tmFoeAssigned`): the scream comes
    /// [`crate::senses::SCREAM_DELAY`] and the puppet's own draw after it.
    pub foe_assigned_at: f32,
    /// `en_bScreamed`: the puppet already told the others about this foe
    /// ([`crate::senses`] module docs, "The group scream"); cleared when a foe is assigned.
    pub screamed: bool,
    /// A foe a scream told this puppet about, taken the next
    /// time it looks; [`crate::senses::threat_sound_reaction`].
    pub heard_foe: Option<Foe>,
    /// The AI-clock time the foe was last seen (not itself a `brain-movement.md` member: that
    /// spec's own movement record keeps only the last-seen *position*, module docs' "Two
    /// corrections" — this is closer to the foe *manager's* own `en_tmFoeLastSeenTime`,
    /// `brain-senses.md` section 7's neighbour, kept here as a separate clock from
    /// [`Self::mover_started`] precisely so a band change while the foe is lost cannot disturb
    /// [`Self::should_forget`]'s own timing). Reset every tick the foe is seen; frozen the
    /// instant it is lost.
    pub last_seen_at: f32,
    /// `GetHealth / GetMaxHealth` (section 2.1), updated every tick regardless of whether there
    /// is a foe (unlike the band-derived ratios below).
    pub health_ratio: f32,
    /// The horizontal distance to the foe divided by the active band's own outer edge (section
    /// 2.2 step 5's "divided by one of the behavior's ranges", **medium-low** even in the spec
    /// itself about which range; this crate has no `cb_fActiveRange` to read, so the matched
    /// band's own outer edge stands in, labelled) — `-1.0` with no band (section 2.2 step 2).
    pub distance_ratio: f32,
    /// [`BandMatch::area_ratio`] of the current band, or `-1.0` with no band (section 2.2 step
    /// 2: "the five ratio members are set to -1").
    pub area_ratio: f32,
    /// The currently selected mover (`en_hmcCharacterMover`'s own kind, T09-043:
    /// `crate::movers` module docs "Selection and the keep rule"). Kept exactly while
    /// [`Self::band`] is unchanged (section 3.1); re-chosen by
    /// `crate::movers::default_mover_for_band` the instant it changes
    /// ([`Self::observe_band`]). Defaults to [`crate::movers::MoverKind::TowardsFoe`], matching
    /// the spec's own "no band" case.
    pub mover: crate::movers::MoverKind,
    /// This puppet's own action-selection random stream (T09-044,
    /// `crate::action_select::ActionRng`), created from its entity id on the first think point so a
    /// replay draws the same numbers however many other puppets think.
    pub action_rng: Option<crate::action_select::ActionRng>,
    /// The index of the puppet's current `.cb` state in its behaviour's state list
    /// (`en_idState`; T09-063, `crate::behavior`); `0` for a puppet with no behaviour. Set from
    /// the placed puppet's default state when the behaviour is attached and changed by a
    /// `SBAChangeState` action.
    pub state: u16,
    /// The AI-clock time the current `.cb` state began (`en_tmAIStateStarted`): what the
    /// `CBAVTCurrentStateDuration` term measures.
    pub state_started: f32,
    /// The brain deleted its mover (the navigation mover ended, `CMR_REPLACE_ME`): the band's
    /// mover is chosen again at the next band lookup, whatever the band is
    /// ([`Self::observe_band_with`]).
    pub rechoose_mover: bool,
    /// The running circling mover's own clocks (T09-064).
    pub circle: CircleClock,
    /// When the distance band was looked up last (T09-868).
    pub band_clock: BandClock,
    /// The goal its mover gave it last, of one whose mover is seldom asked (T09-877).
    pub held_goal: Option<crate::goal_point::HeldGoal>,
}

/// When a brain looks up which distance band its foe is in (`CacheAreaData`, T09-868): when it calls its mover, once in
/// a move period, and at a think point; not at each tick. A character at the border of a band that sends it away and
/// one that brings it back went to and fro by a hand's breadth many times a second.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BandClock {
    /// The AI-clock time of the next lookup.
    next: f32,
    /// The distance of the last one.
    distance: Option<f32>,
    /// Whose distance it was, in which `.cb` state and medium: another asks for a lookup at once.
    of: Option<(Foe, u16, u8)>,
}

impl BandClock {
    /// The distance to look the band up with: `measured` when it is time (`now`, a think point or something else than
    /// last time), else that of the last lookup. The next is a move `period` later.
    pub fn distance(
        &mut self,
        measured: Option<f32>,
        of: Option<(Foe, u16, u8)>,
        now: f32,
        period: f32,
        thinks: bool,
    ) -> Option<f32> {
        if thinks || now >= self.next || of != self.of || self.distance.is_none() {
            *self = Self {
                next: now + period,
                distance: measured,
                of,
            };
        }
        self.distance
    }
}

/// The minimum time between two turns of a circling mover caused by a wall, seconds
/// (`CMCCircleAroundFoe::OnWallHit`, `behavior-mover-steering.md` section 3).
pub const CIRCLE_WALL_HIT_DEBOUNCE: f32 = 1.0;

/// What a [`crate::movers::MoverKind::CircleAroundFoe`] mover keeps besides its direction
/// (`mc_tmLastDirectionChange`, `mc_fCirclingRnd`, `mc_tmLastWallHitTime`; T09-064): the time of
/// its last turn round, the draw that sets the next one, and the time of the last wall hit. A
/// circling puppet turns round every `Min + (Max - Min) x draw` seconds (the mover gives the two
/// times) and when a wall stops it after more than a second without a hit.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CircleClock {
    /// The [`Blackboard::mover_started`] of the mover this clock belongs to; `None` before the
    /// mover's first step (`FirstTimeExecuted`), and when the mover is another one.
    pub for_mover: Option<f32>,
    /// `mc_tmLastDirectionChange`: the AI-clock time of the mover's start or last turn round.
    pub changed_at: f32,
    /// `mc_fCirclingRnd`: the draw in `[0, 1)` that places the next turn between the two times.
    pub draw: f32,
    /// `mc_tmLastWallHitTime`: when a wall last stopped the puppet, `None` before the first.
    pub wall_hit_at: Option<f32>,
}

impl CircleClock {
    /// One step of the turning clock of the mover that started at `started`
    /// (`CMCCircleAroundFoe::MoveCharacter`): the first step starts the clock and draws; later, once
    /// more than `Min + (Max - Min) x draw` seconds have passed since the last turn and both times
    /// are above zero (`flip`), `circle_right` flips, the clock restarts and a new draw is made.
    pub fn tick(
        &mut self,
        circle_right: &mut bool,
        started: f32,
        flip: Option<(f32, f32)>,
        now: f32,
        draw: &mut dyn FnMut() -> f32,
    ) {
        if self.for_mover != Some(started) {
            *self = Self {
                for_mover: Some(started),
                changed_at: now,
                draw: draw(),
                wall_hit_at: None,
            };
            return;
        }
        if let Some((min, max)) = flip
            && min > 0.0
            && max > 0.0
            && now - self.changed_at > min + (max - min) * self.draw
        {
            *circle_right = !*circle_right;
            self.changed_at = now;
            self.draw = draw();
        }
    }

    /// A wall stopped the puppet (`CMCCircleAroundFoe::OnWallHit`): `circle_right` flips when more
    /// than [`CIRCLE_WALL_HIT_DEBOUNCE`] seconds have passed since the previous wall hit (the first
    /// always flips). Every hit is remembered, so a puppet that stays against a wall turns once.
    pub fn wall_hit(&mut self, circle_right: &mut bool, now: f32) {
        if self
            .wall_hit_at
            .is_none_or(|at| now - at > CIRCLE_WALL_HIT_DEBOUNCE)
        {
            *circle_right = !*circle_right;
        }
        self.wall_hit_at = Some(now);
    }
}

impl Blackboard {
    /// One step of the turning clock of the brain's circling mover (T09-064,
    /// [`CircleClock::tick`]). Does nothing while the brain's mover is not a circling one.
    pub fn tick_circling(
        &mut self,
        flip: Option<(f32, f32)>,
        now: f32,
        rng: &mut dyn crate::action_select::UnitRng,
    ) {
        if let crate::movers::MoverKind::CircleAroundFoe { circle_right } = &mut self.mover {
            self.circle
                .tick(circle_right, self.mover_started, flip, now, &mut || {
                    rng.next_unit()
                });
        }
    }

    /// A wall stopped the puppet: the brain's circling mover takes it ([`CircleClock::wall_hit`]).
    /// Does nothing while the mover is not a circling one.
    pub fn circle_wall_hit(&mut self, now: f32) {
        if let crate::movers::MoverKind::CircleAroundFoe { circle_right } = &mut self.mover {
            self.circle.wall_hit(circle_right, now);
        }
    }
}

impl Blackboard {
    /// What the puppet's navigation says the brain's mover is now (T09-045, `crate::navigation`,
    /// `brain-movement.md` section 4.2): [`MoverReason::Navigation`] or
    /// [`MoverReason::NavigationFailed`] while the navigation mover or its failure fallback runs;
    /// when the mover ends the reason goes back to none and the band's mover is chosen again.
    pub fn set_navigation(&mut self, mode: crate::navigation::NavMode) {
        use crate::navigation::NavMode;
        match mode {
            NavMode::Navigating => self.mover_reason = MoverReason::Navigation,
            NavMode::Failed => self.mover_reason = MoverReason::NavigationFailed,
            NavMode::Released => self.release_mover(),
            NavMode::Off => {}
        }
    }

    /// Whether the brain's mover is the navigation mover or its failure fallback.
    #[must_use]
    pub fn is_navigating(&self) -> bool {
        matches!(
            self.mover_reason,
            MoverReason::Navigation | MoverReason::NavigationFailed
        )
    }

    /// A tactic's mover is the brain's mover now (T09-046, `brain-movement.md` 3.3): reason
    /// [`MoverReason::Tactic`], started at `now`. It replaces any mover, a forced or navigation
    /// one too, and is kept until it ends, whatever the band does.
    pub fn set_tactic(&mut self, now: f32) {
        self.mover_reason = MoverReason::Tactic;
        self.mover_started = now;
    }

    /// Whether the brain keeps its mover whatever the band does: the reason is not the area
    /// (`brain-movement.md` 3.1).
    #[must_use]
    pub fn keeps_mover(&self) -> bool {
        matches!(
            self.mover_reason,
            MoverReason::Navigation | MoverReason::NavigationFailed | MoverReason::Tactic
        )
    }

    /// `DeleteCurrentMover`: the reason goes back to none and the band's mover is chosen again at
    /// the next lookup.
    pub fn release_mover(&mut self) {
        self.mover_reason = MoverReason::None;
        self.rechoose_mover = true;
    }

    /// Record this tick's sight-perception result (module docs: "the movement record"). `foe` is
    /// `Some((index, live_position))` only when [`choose_target_indexed`] actually saw a player
    /// this tick; `None` otherwise (out of sight this tick — not necessarily forgotten,
    /// [`Self::should_forget`]). `now` is the puppet's own AI clock.
    pub fn observe_sight(&mut self, foe: Option<(Foe, Vec3)>, health_ratio: f32, now: f32) {
        self.health_ratio = health_ratio;
        match foe {
            Some((foe, position)) => {
                let reacquired = self.foe != Some(foe);
                self.foe = Some(foe);
                self.foe_last_seen = position;
                self.foe_seen_on_last_test = true;
                self.last_seen_at = now;
                if reacquired {
                    self.mover_started = now;
                    self.foe_assigned_at = now;
                    self.screamed = false;
                }
            }
            None => self.foe_seen_on_last_test = false,
        }
    }

    /// The position a mover should steer towards this tick (`brain-movement.md` section 1.1,
    /// corrected by that section: "a mover steers towards where the foe was last seen when the
    /// foe was not seen on the last line-of-sight test, and towards the foe's live position when
    /// it was"). `live` is where the foe is now, if it is there; `None` with no foe at all.
    #[must_use]
    pub fn steer_target(&self, live: Option<Vec3>) -> Option<Vec3> {
        self.foe?;
        if self.foe_seen_on_last_test {
            live
        } else {
            Some(self.foe_last_seen)
        }
    }

    /// Whether the foe should now be forgotten: it exists, was not seen on the last test, and
    /// [`FOE_FORGET_TIME`] has elapsed since [`Self::last_seen_at`] (module docs on
    /// [`FOE_FORGET_TIME`] for why that number, not a real `brain-movement.md` one, is used
    /// here).
    #[must_use]
    pub fn should_forget(&self, now: f32) -> bool {
        self.foe.is_some()
            && !self.foe_seen_on_last_test
            && (now - self.last_seen_at) >= FOE_FORGET_TIME
    }

    /// Give the foe up (module docs: "returns to idle"): clears the foe, its last-seen position
    /// and band, and resets the mover bookkeeping to [`MoverReason::None`], as if this puppet had
    /// never had a foe.
    pub fn forget(&mut self) {
        self.foe = None;
        self.foe_last_seen = Vec3::ZERO;
        self.foe_seen_on_last_test = false;
        self.band = None;
        // A tactic's mover goes on without a foe (a patrol is what it is for).
        if self.mover_reason != MoverReason::Tactic {
            self.mover_reason = MoverReason::None;
            self.rechoose_mover = false;
        }
        self.mover = crate::movers::MoverKind::default();
        self.circle = CircleClock::default();
    }

    /// Record this tick's [`band_lookup`] result (`en_asd`, section 2.2/3.1). `distance` is the
    /// horizontal distance [`Self::steer_target`] was tested at (`-1.0` with no foe, matching
    /// section 2.1's own "no foe" sentinel). `puppet_rnd` is the puppet's own fixed per-life
    /// random draw (`crate::movers::default_mover_for_band`'s own `ICD_RANDOM` draw for a fresh
    /// [`crate::movers::MoverKind::CircleAroundFoe`]). The mover's own start time
    /// ([`Self::mover_started`]) and [`Self::mover`] itself are reset/re-chosen only when the
    /// band **identifier** changes (section 3.1's "kept ... while the reason is `MR_AREA` and the
    /// area id has not changed"; T09-043: `crate::movers` module docs "Selection and the keep
    /// rule"); a kept band leaves both alone.
    pub fn observe_band(
        &mut self,
        matched: Option<BandMatch<BandId>>,
        distance: f32,
        now: f32,
        puppet_rnd: f32,
    ) {
        self.observe_band_with(matched, distance, now, puppet_rnd, None);
    }

    /// [`Self::observe_band`] with the mover supplied by a real behaviour (T09-063): `mover` is
    /// what the new band's own `cba_pmcMoveCharacter` maps to (`TowardsFoe` for a band without
    /// one or for no band, `brain-movement.md` section 3.2), used instead of
    /// [`crate::movers::default_mover_for_band`]'s stand-in rule exactly when the band
    /// identifier changes.
    pub fn observe_band_with(
        &mut self,
        matched: Option<BandMatch<BandId>>,
        distance: f32,
        now: f32,
        puppet_rnd: f32,
        mover: Option<crate::movers::MoverKind>,
    ) {
        let new_id = matched.map(|m| m.id);
        // A navigation mover is kept whatever the band does (`brain-movement.md` section 3.1:
        // only the area reason is re-chosen on an area change); its end asks for a fresh choice.
        if self.keeps_mover() {
            self.band = new_id;
        } else if new_id != self.band || self.rechoose_mover {
            self.rechoose_mover = false;
            self.band = new_id;
            self.mover_reason = if self.foe.is_some() {
                MoverReason::Area
            } else {
                MoverReason::None
            };
            self.mover_started = now;
            self.mover =
                mover.unwrap_or_else(|| crate::movers::default_mover_for_band(new_id, puppet_rnd));
            self.circle = CircleClock::default();
        }
        match matched {
            Some(m) if distance >= 0.0 => {
                self.area_ratio = m.area_ratio;
                self.distance_ratio = if m.end > 0.0 { distance / m.end } else { -1.0 };
            }
            _ => {
                self.area_ratio = -1.0;
                self.distance_ratio = -1.0;
            }
        }
    }
}

/// The shared, provisional numbers every puppet uses today (module docs: "Provisional
/// numbers").
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AiProfile {
    /// How far a puppet sees, metres (`brain-senses.md` section 3's global standard distance).
    pub sight_range: f32,
    /// The cosine of half the field of view (`ss2_physics::visibility::in_cone`); `-1.0` is the
    /// data's own global 360 degree default ("rejects nothing").
    pub min_cos: f32,
    /// Eye height above the placement of a puppet without a body record, metres at stretch 1
    /// (not read from data).
    pub eye_height: f32,
    /// Straight-line chase speed, metres/second (module docs: Kleer's own `pep_fSpeedMin`).
    pub chase_speed: f32,
    /// How close counts as "in range" to attack, metres (module docs: Kleer's `Slash` band).
    pub attack_range: f32,
    /// Damage logged per attack (module docs: Kleer's `Slash` melee blast).
    pub attack_damage: f32,
    /// Seconds between attacks (module docs: a placeholder pace, not a reading).
    pub attack_cooldown: f32,
}

impl Default for AiProfile {
    fn default() -> Self {
        Self {
            sight_range: 100.0,
            min_cos: -1.0,
            eye_height: 1.0,
            chase_speed: 8.5,
            attack_range: 3.0,
            attack_damage: 15.0,
            attack_cooldown: 1.0,
        }
    }
}

impl AiProfile {
    /// The [`Perception`] this profile looks with.
    #[must_use]
    pub fn perception(&self) -> Perception {
        Perception {
            min_cos: self.min_cos,
            sight: SightParams {
                max_distance: self.sight_range,
                // T07-062: who can be shot through the back of a wall can be seen through it.
                filter: ss2_physics::ballistics::ignore_collider(None),
                ..SightParams::default()
            },
        }
    }
}

/// One puppet's attack this tick (module docs: "Damage").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackEvent {
    /// The attacking puppet.
    pub attacker: EntityId,
    /// What kind of attack it is, and the data that kind needs.
    pub kind: AttackKind,
    /// Where it started and how it was aimed (T09-113).
    pub geometry: AttackGeometry,
}

/// Where an attack started and how it was aimed: what the attachment of its blast gave, and the
/// blast's aim members (T09-113). [`Self::None`] for the stand-in attacks of a puppet with no
/// resolved records: they start at the puppet's eye and are aimed at the foe.
// The shot's aim is the large variant; an event is made a few times a second at most and the
// type has to stay `Copy` (the events are passed by value through the tick).
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AttackGeometry {
    /// Nothing known: the stand-in rules of the caller.
    #[default]
    None,
    /// A melee blow that landed.
    Blow(crate::enemy_attacks::Blow),
    /// A leap that touched somebody (T09-884).
    Touch {
        /// Whom: its foe, another player or another puppet.
        by: crate::foe::Foe,
        /// What it does to him.
        blow: crate::enemy_attacks::Blow,
    },
    /// A shot (a projectile or bullets) that left.
    Shot(crate::aim::ShotAim),
}

/// Which attack fired (module docs: "Damage"; `crate::enemy_attacks` is where each kind's own
/// numbers are resolved from the puppet's `.ep` file, or from the fallback profile).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AttackKind {
    /// A melee blast: `mb_slDamage`, already resolved (T09-041's old shared number, or T09-048's
    /// own per-enemy `CMeleeBlast`).
    Melee {
        /// The raw damage (before any difficulty/armour split; module docs).
        damage: f32,
    },
    /// A shooting process's own blast(s) (T09-048): the projectile class to launch, at fire power
    /// 0 (`enemy-runtime-behavior.md` section 5), and how many blasts to launch at once (the CGS
    /// chain's own per-shot animation timing between them is not modelled, module docs).
    Shoot {
        /// The first blast's own projectile class (already resolved;
        /// `crate::enemy_attacks::ShootAttack::projectile`).
        projectile: crate::projectile::ProjectileClass,
        /// `crate::enemy_attacks::ShootAttack::blast_count`.
        blast_count: u32,
    },
    /// A blast of bullets (T09-112, [`crate::enemy_bullets`]): rays or a physical bullet, fired
    /// from the puppet at the foe by [`crate::play::PlaySession::update`].
    Bullets {
        /// What the blast fires.
        shot: crate::enemy_bullets::BulletShot,
    },
}

/// What [`step`] needs to move and pace one puppet this tick, resolved by the caller from either
/// its own `.ep` attack record or the fallback profile (module docs: "Perception stays shared").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Engagement {
    /// Straight-line chase speed, metres/second.
    pub chase_speed: f32,
    /// How close counts as "in range" to stop and attack, metres.
    pub engage_range: f32,
    /// Seconds between attacks, for whichever kind the caller is about to fire.
    pub attack_cooldown: f32,
}

/// Everything [`step`] needs to run `crate::movers::steer` this tick (T09-043, bundled so
/// [`step`]'s own signature does not grow a parameter per [`crate::movers::MoverContext`] field):
/// the caller's own [`Blackboard`] already carries all of it except [`Self::time_since_start`]
/// (`now - Blackboard::mover_started`, the caller's own AI clock subtraction) and
/// [`Self::puppet_rnd`] (`crate::enemy_attacks::deterministic_unit`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Steering {
    /// [`Blackboard::mover`].
    pub mover: crate::movers::MoverKind,
    /// [`Blackboard::foe_seen_on_last_test`].
    pub foe_seen_on_last_test: bool,
    /// The matched band's own inner edge, or `0.0` with no band.
    pub band_start: f32,
    /// The matched band's own outer edge, or `0.0` with no band.
    pub band_end: f32,
    /// How far `CMCAwayFromFoe` backs away: the next band's distance ([`BandMatch::next`]).
    pub next_band_distance: f32,
    /// [`Blackboard::area_ratio`].
    pub area_ratio: f32,
    /// The puppet's own fixed per-life random draw in `[0, 1)`.
    pub puppet_rnd: f32,
    /// `now - Blackboard::mover_started`.
    pub time_since_start: f32,
    /// The brain's move period, seconds: how far ahead a circling mover aims (T09-868). `None`: this tick's length.
    pub move_period: Option<f32>,
    /// T07-051: the caller's own nav-mesh waypoint, when the straight line to the real target is
    /// blocked and a usable nav mesh exists (`ss2_world::nav::NavGraph::find_path`) — `step`
    /// feeds this to [`crate::movers::MoverContext::destination`] in place of the real target,
    /// so the mover walks around the obstacle; the engage-range/attack-phase distance (`step`'s
    /// own `target_position`) is **not** affected, since a blocked line and "close enough to
    /// attack" are independent questions. `None` falls back to the straight line exactly as
    /// before (`crate::navigation`).
    pub movement_goal_override: Option<Vec3>,
    /// Whether this puppet may attack this tick (the caller's own answer, `GameplayWorld::
    /// think_ai`): `false` unless the foe was **seen this very tick** and, for a melee attack,
    /// within real 3-D reach. A puppet steering towards a foe's *last-seen* position is inside
    /// engage range of that point, not of the foe, and must not hit anyone from there. While
    /// `false`, [`step`] reports [`AiPhase::Chase`] and neither fires nor spends the attack
    /// cooldown; movement is unaffected. Defaults to `true` (a bare `Steering` is a puppet with a
    /// live foe, as before).
    pub attack_allowed: bool,
}

impl Default for Steering {
    /// [`crate::movers::MoverKind::TowardsFoe`], seen live, no band — a puppet with no blackboard
    /// at all behaves exactly as T09-041's old hard-coded chase did.
    fn default() -> Self {
        Self {
            mover: crate::movers::MoverKind::TowardsFoe,
            foe_seen_on_last_test: true,
            band_start: 0.0,
            band_end: 0.0,
            next_band_distance: 0.0,
            area_ratio: -1.0,
            puppet_rnd: 0.0,
            movement_goal_override: None,
            time_since_start: 0.0,
            move_period: None,
            attack_allowed: true,
        }
    }
}

/// The nearest visible player's position, if any of `player_positions` is seen in full from
/// `eye` (module docs: "Target choice"), by straight-line distance (a full 3-D sight test:
/// range, cone and line of sight all apply as they really are; the level's static collision and
/// every other moving collider block the ray). `own_collider` is excluded from the line of sight
/// so a puppet never blocks its own view of a player.
#[must_use]
pub fn choose_target<S: SpatialQuery>(
    perception: &Perception,
    eye: Vec3,
    forward: Vec3,
    own_collider: ColliderId,
    physics: &S,
    player_positions: &[Vec3],
) -> Option<Vec3> {
    choose_target_indexed(
        perception,
        eye,
        forward,
        own_collider,
        physics,
        player_positions,
    )
    .map(|(_, pos)| pos)
}

/// Like [`choose_target`], but also returns the winning position's own index into
/// `player_positions` (T09-042: [`Blackboard::foe`]'s own handle, a position-array index standing
/// in for a real per-player entity id — this engine has no co-op player id yet, `crate::play`
/// module docs).
#[must_use]
pub fn choose_target_indexed<S: SpatialQuery>(
    perception: &Perception,
    eye: Vec3,
    forward: Vec3,
    own_collider: ColliderId,
    physics: &S,
    player_positions: &[Vec3],
) -> Option<(usize, Vec3)> {
    // The looker's own body must not block its view (a ray leaving the eye can clip the body's
    // own sphere on a steep look): exclude it from the cast. It is deliberately **not** passed as
    // `look`'s `target`, which would count a first hit on it as "seen" and skip every wall behind.
    let mut perception = *perception;
    perception.sight.filter.exclude = Some(own_collider);
    let mut best: Option<(usize, Vec3, f32)> = None;
    for (index, &pos) in player_positions.iter().enumerate() {
        if !pos.is_finite() {
            continue;
        }
        if perception.look(physics, eye, forward, &[pos], None) != Seen::Full {
            continue;
        }
        let distance = (pos - eye).length();
        if best.is_none_or(|(_, _, best_distance)| distance < best_distance) {
            best = Some((index, pos, distance));
        }
    }
    best.map(|(index, pos, _)| (index, pos))
}

/// Advance one puppet's [`AiState`] by `dt` seconds given its current `position`, the `target`
/// position [`choose_target`] found, and `steering` (the mover and band context, T09-043). The
/// **phase/attack-pacing** test is still the **horizontal** (X/Z) distance to `target`,
/// `brain-movement.md` section 2.1's own rule ("the horizontal distance to the foe ... the
/// vertical axis is ignored"): [`AiPhase::Attack`] once it is at most [`Engagement::engage_range`]
/// (paces one attack per [`Engagement::attack_cooldown`]), [`AiPhase::Chase`] otherwise. Movement
/// itself no longer stops at `engage_range` on its own (T09-041's old hard-coded chase): it is
/// whatever `steering.mover` (`crate::movers::steer`) says this tick, always clamped to at most
/// one `chase_speed * dt` step toward its own goal point so the puppet never overshoots in a
/// single tick — the real engine's movement step (T01-141, not modelled as a separate stage
/// here) does the equivalent bounding. A puppet only visibly "stops at range" because its own
/// mover is re-chosen to [`crate::movers::MoverKind::DontMove`]/`CircleAroundFoe` the moment its
/// band changes ([`Blackboard::observe_band`]), exactly mirroring the real brain: `step` itself
/// has no notion of bands. Returns the puppet's new position and whether an attack fired this
/// tick — **which** attack is the caller's own job (module docs), since this function only ever
/// sees the one [`Engagement`] already chosen for the current distance. `dt` must be finite and
/// positive, or nothing changes and no attack fires.
#[must_use]
pub fn step(
    state: &mut AiState,
    position: Vec3,
    target: Option<Vec3>,
    steering: &Steering,
    engagement: &Engagement,
    dt: f32,
) -> (Vec3, bool) {
    step_gated(
        state,
        position,
        target,
        steering,
        engagement,
        dt,
        &mut || true,
    )
}

/// [`step`] with the **think point** made explicit (T09-044): whenever the attack pacing says an
/// attack is due (in range, allowed, cooldown spent) `think` is called once — it is the brain's
/// action selection (`crate::action_select::handle_moment`) — and answers whether an action
/// *started*. `true` fires the attack; `false` (nothing chosen, "do nothing", a pass-on that found
/// nothing, a refusal) fires nothing. Either way the pacing timer restarts, as in the original,
/// where a failed search only restarts the action timer (`behavior-action-choice.md` section 2).
/// The restart uses [`Engagement::attack_cooldown`] as the think period: **provisional** for the
/// stand-in bands; a puppet with a real `.cb` behaviour paces itself with the band's own period
/// graph through [`step_thinking`] (T09-063).
#[must_use]
pub fn step_gated(
    state: &mut AiState,
    position: Vec3,
    target: Option<Vec3>,
    steering: &Steering,
    engagement: &Engagement,
    dt: f32,
    think: &mut dyn FnMut() -> bool,
) -> (Vec3, bool) {
    step_thinking(
        state,
        position,
        target,
        steering,
        engagement,
        dt,
        &mut || ThinkResult {
            started: think(),
            next_think: None,
        },
    )
}

/// What a think point answers to [`step_thinking`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThinkResult {
    /// An action started (`HandleAIMoment`'s answer): the attack fires.
    pub started: bool,
    /// Seconds until the next think point, when the caller knows better than
    /// [`Engagement::attack_cooldown`] (T09-063: the band's own think period, or a started
    /// action's duration). `None` keeps the engagement's provisional cooldown.
    pub next_think: Option<f32>,
}

/// [`step_gated`] whose think point also says when the next one is due (T09-063; the band's
/// real period graph, `behavior-action-choice.md` section 7).
#[must_use]
pub fn step_thinking(
    state: &mut AiState,
    position: Vec3,
    target: Option<Vec3>,
    steering: &Steering,
    engagement: &Engagement,
    dt: f32,
    think: &mut dyn FnMut() -> ThinkResult,
) -> (Vec3, bool) {
    let out = step_moving(state, position, target, steering, engagement, dt, think);
    (out.position, out.fired)
}

/// What [`step_moving`] decided this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepOutcome {
    /// Where the mover would put the puppet (its own position when it stands).
    pub position: Vec3,
    /// Whether an attack fired.
    pub fired: bool,
    /// The unit horizontal direction the mover walks in, `None` when it stands (a mover that
    /// stops, a goal point already reached, no foe): what the puppet's body turns by
    /// (T09-097, `crate::facing`). The caller may hold the puppet back (it is not facing its way).
    pub heading: Option<Vec3>,
}

impl Steering {
    /// Hold the mover's goal to the puppet's allowed moving range
    /// ([`crate::movers::within_range`], `(centre, range)`): a goal outside is cut to the range,
    /// and a puppet with nowhere to go does not move. `target`, `speed` and `dt` are what
    /// [`step_moving`] is given. `true` when the goal is now the range's own, which is still the
    /// mover's goal and no marker a script sends the puppet to.
    pub fn confine(
        &mut self,
        position: Vec3,
        target: Option<Vec3>,
        speed: f32,
        dt: f32,
        (centre, range): (Vec3, f32),
    ) -> bool {
        let goal = match (self.movement_goal_override, target) {
            (Some(goal), _) => goal,
            (None, Some(target)) => {
                let out = crate::movers::steer(
                    &self.mover,
                    &self.mover_context(position, target, speed, dt),
                );
                if out.stop {
                    return false;
                }
                out.goal
            }
            (None, None) => return false,
        };
        match crate::movers::within_range(position, goal, centre, range) {
            crate::movers::RangedGoal::Keep => {}
            crate::movers::RangedGoal::Clipped(point) => {
                self.mover = crate::movers::MoverKind::TowardsFoe;
                self.movement_goal_override = Some(point);
                return true;
            }
            crate::movers::RangedGoal::Stop => {
                self.mover = crate::movers::MoverKind::DontMove;
                self.movement_goal_override = None;
            }
        }
        false
    }

    fn mover_context(
        &self,
        position: Vec3,
        target: Vec3,
        speed: f32,
        dt: f32,
    ) -> crate::movers::MoverContext {
        crate::movers::MoverContext {
            position,
            destination: self.movement_goal_override.unwrap_or(target),
            foe_seen_on_last_test: self.foe_seen_on_last_test,
            band_start: self.band_start,
            band_end: self.band_end,
            next_band_distance: self.next_band_distance,
            area_ratio: self.area_ratio,
            speed,
            period: self.move_period.unwrap_or(dt),
            puppet_rnd: self.puppet_rnd,
            time_since_start: self.time_since_start,
        }
    }
}

/// [`step_thinking`], also answering which way the mover walks (T09-097).
#[must_use]
pub fn step_moving(
    state: &mut AiState,
    position: Vec3,
    target: Option<Vec3>,
    steering: &Steering,
    engagement: &Engagement,
    dt: f32,
    think: &mut dyn FnMut() -> ThinkResult,
) -> StepOutcome {
    let stands = |fired| StepOutcome {
        position,
        fired,
        heading: None,
    };
    if !dt.is_finite() || dt <= 0.0 || !position.is_finite() {
        return stands(false);
    }
    let Some(target_position) = target else {
        state.phase = AiPhase::Idle;
        // A goal handed by a tactic's mover or a patrol (T09-046) is walked without a foe.
        return match steering.movement_goal_override {
            Some(goal) => walk_to(position, goal, engagement.chase_speed, dt),
            None => stands(false),
        };
    };
    let delta = Vec3::new(
        target_position.x - position.x,
        0.0,
        target_position.z - position.z,
    );
    let distance = delta.length();
    let mut fired = false;
    if distance <= engagement.engage_range && steering.attack_allowed {
        state.phase = AiPhase::Attack;
        state.attack_cooldown -= dt;
        if state.attack_cooldown <= 0.0 {
            state.start_think(engagement.attack_cooldown);
            let result = think();
            if let Some(next) = result.next_think {
                state.start_think(next);
            }
            fired = result.started;
        }
    } else {
        state.phase = AiPhase::Chase;
    }

    let mover_ctx = steering.mover_context(position, target_position, engagement.chase_speed, dt);
    let out = crate::movers::steer(&steering.mover, &mover_ctx);
    if out.stop {
        return stands(fired);
    }
    let mut moved = walk_to(position, out.goal, engagement.chase_speed, dt);
    moved.fired = fired;
    moved
}

/// One step of at most `speed * dt` straight towards `goal` in the horizontal plane, landing on
/// it when it is nearer than a step.
fn walk_to(position: Vec3, goal: Vec3, speed: f32, dt: f32) -> StepOutcome {
    let to_goal = Vec3::new(goal.x - position.x, 0.0, goal.z - position.z);
    let to_goal_distance = to_goal.length();
    if to_goal_distance <= 1e-6 {
        return StepOutcome {
            position,
            fired: false,
            heading: None,
        };
    }
    let step_len = (speed * dt).min(to_goal_distance);
    StepOutcome {
        position: position + to_goal * (step_len / to_goal_distance),
        fired: false,
        heading: Some(to_goal / to_goal_distance),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movers::MoverKind;
    use ss2_physics::query::{DynamicCollider, PhysMaterialId, QueryWorld, Shape};
    use ss2_physics::spatial::{Layers, TriMesh};

    fn wall_at(z: f32) -> QueryWorld {
        let v = [
            Vec3::new(-50.0, -50.0, z),
            Vec3::new(50.0, -50.0, z),
            Vec3::new(50.0, 50.0, z),
            Vec3::new(-50.0, 50.0, z),
        ];
        let mut w = QueryWorld::new();
        w.set_static(
            TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap(),
            vec![PhysMaterialId(0); 2],
        )
        .unwrap();
        w
    }

    fn own_body(id: u64, at: Vec3) -> DynamicCollider {
        DynamicCollider {
            id: ColliderId(id),
            layers: Layers::ALL,
            shape: Shape::Sphere { radius: 0.6 },
            position: at,
            material: PhysMaterialId(0),
        }
    }

    // ---- perception ------------------------------------------------------------------------

    #[test]
    fn a_wide_field_of_view_sees_in_every_direction_but_a_narrow_one_does_not() {
        let empty = QueryWorld::new();
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let behind = Vec3::new(0.0, 1.0, 10.0); // forward is -Z, so +Z is behind
        let wide = Perception {
            min_cos: -1.0,
            sight: SightParams::default(),
        };
        assert_eq!(
            choose_target(&wide, eye, Vec3::NEG_Z, ColliderId(0), &empty, &[behind]),
            Some(behind),
            "a 360-degree field of view sees behind too"
        );
        let narrow = Perception {
            min_cos: 0.9, // a tight forward cone
            sight: SightParams::default(),
        };
        assert_eq!(
            choose_target(&narrow, eye, Vec3::NEG_Z, ColliderId(0), &empty, &[behind]),
            None,
            "outside a narrow cone is not seen"
        );
        let ahead = Vec3::new(0.0, 1.0, -10.0);
        assert_eq!(
            choose_target(&narrow, eye, Vec3::NEG_Z, ColliderId(0), &empty, &[ahead]),
            Some(ahead),
            "inside the same cone, straight ahead, is seen"
        );
    }

    #[test]
    fn a_wall_blocks_line_of_sight_even_inside_range_and_cone() {
        let wall = wall_at(-5.0);
        let perception = Perception {
            min_cos: -1.0,
            sight: SightParams::default(),
        };
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let behind_wall = Vec3::new(0.0, 1.0, -10.0);
        assert_eq!(
            choose_target(
                &perception,
                eye,
                Vec3::NEG_Z,
                ColliderId(0),
                &wall,
                &[behind_wall]
            ),
            None,
            "the wall at z=-5 blocks a target at z=-10"
        );
        let in_front_of_wall = Vec3::new(0.0, 1.0, -4.0);
        assert_eq!(
            choose_target(
                &perception,
                eye,
                Vec3::NEG_Z,
                ColliderId(0),
                &wall,
                &[in_front_of_wall]
            ),
            Some(in_front_of_wall),
            "a target in front of the wall is still visible"
        );
    }

    /// `Perception::look`'s `target` argument means "a first hit on this collider counts as seeing
    /// the target"; passing the looker's own collider there let any ray that clipped the looker's
    /// own body see through every wall behind it. The own collider is excluded instead.
    #[test]
    fn a_ray_that_clips_the_looker_s_own_body_still_stops_at_a_wall_behind_it() {
        let perception = Perception {
            min_cos: -1.0,
            sight: SightParams::default(),
        };
        // Body sphere (r 0.6) at the origin, eye 1 m above it; the foe is far below and ahead,
        // so the line leaves the eye steeply down through the body, then meets the wall at
        // z = -0.9.
        let mut w = wall_at(-0.9);
        w.set_dynamic(vec![own_body(7, Vec3::ZERO)]);
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let foe = Vec3::new(0.0, -3.0, -1.0);
        assert_eq!(
            choose_target(&perception, eye, Vec3::NEG_Z, ColliderId(7), &w, &[foe]),
            None,
            "the wall behind the looker's own body blocks the view"
        );
        // Without the wall the same line is clear (the body does not block its own view).
        let mut open = QueryWorld::new();
        open.set_dynamic(vec![own_body(7, Vec3::ZERO)]);
        assert_eq!(
            choose_target(&perception, eye, Vec3::NEG_Z, ColliderId(7), &open, &[foe]),
            Some(foe)
        );
    }

    /// T09-868: the band is looked up once in a move period, at a think point, and at once for another foe or state.
    #[test]
    fn the_distance_band_is_looked_up_at_the_pace_of_the_mover() {
        let mut clock = BandClock::default();
        let of = |player, state| Some((Foe::Player(player), state, 0));
        let mut look = |d, of, now, thinks| clock.distance(Some(d), of, now, 0.25, thinks);
        assert_eq!(look(20.1, of(0, 0), 1.0, false), Some(20.1));
        assert_eq!(look(19.9, of(0, 0), 1.2, false), Some(20.1), "not yet");
        assert_eq!(look(19.8, of(0, 0), 1.26, false), Some(19.8));
        assert_eq!(look(19.7, of(0, 0), 1.3, true), Some(19.7), "it thinks");
        assert_eq!(look(5.0, of(1, 0), 1.31, false), Some(5.0), "another foe");
        assert_eq!(look(5.1, of(1, 2), 1.32, false), Some(5.1), "another state");
        assert_eq!(clock.distance(None, None, 1.33, 0.25, false), None);
    }

    #[test]
    fn a_think_point_that_starts_nothing_fires_nothing_and_restarts_the_pacing_timer() {
        let p = profile();
        let target = Vec3::new(0.0, 0.0, -2.0);
        let steering = Steering {
            mover: MoverKind::DontMove,
            ..Steering::default()
        };
        let mut state = AiState::default();
        let mut thinks = 0;
        // 0.5 s ticks, 1 s period: the first think point is the first tick (no cooldown debt);
        // it declines, so the next one is a full period later and not the very next tick.
        let mut fired_at = Vec::new();
        for tick in 0..6 {
            let (_, fired) = step_gated(
                &mut state,
                Vec3::ZERO,
                Some(target),
                &steering,
                &p,
                0.5,
                &mut || {
                    thinks += 1;
                    thinks % 2 == 0 // decline the 1st, 3rd ... think point, accept the others
                },
            );
            if fired {
                fired_at.push(tick);
            }
        }
        assert_eq!(thinks, 3, "one think point per period, fired or not");
        assert_eq!(fired_at, vec![2], "the declined think points fire nothing");
        assert_eq!(state.phase, AiPhase::Attack);
    }

    #[test]
    fn a_puppet_may_not_attack_while_attack_is_disallowed_and_keeps_its_cooldown() {
        let p = profile();
        let mut state = AiState::default();
        let target = Vec3::new(0.0, 0.0, -2.0);
        let steering = Steering {
            mover: MoverKind::DontMove,
            attack_allowed: false,
            ..Steering::default()
        };
        for _ in 0..10 {
            let (_, fired) = step(&mut state, Vec3::ZERO, Some(target), &steering, &p, 0.5);
            assert!(!fired);
            assert_eq!(state.phase, AiPhase::Chase);
        }
        let allowed = Steering {
            attack_allowed: true,
            ..steering
        };
        let (_, fired) = step(&mut state, Vec3::ZERO, Some(target), &allowed, &p, 0.5);
        assert!(fired, "no cooldown was spent while it could not attack");
    }

    #[test]
    fn out_of_range_is_not_seen_and_the_nearest_of_several_wins_ties_to_the_earlier_index() {
        let empty = QueryWorld::new();
        let perception = Perception {
            min_cos: -1.0,
            sight: SightParams {
                max_distance: 20.0,
                ..SightParams::default()
            },
        };
        let eye = Vec3::ZERO;
        let far = Vec3::new(0.0, 0.0, -30.0);
        assert_eq!(
            choose_target(&perception, eye, Vec3::NEG_Z, ColliderId(0), &empty, &[far]),
            None
        );
        let near = Vec3::new(0.0, 0.0, -5.0);
        let nearer = Vec3::new(0.0, 0.0, -2.0);
        assert_eq!(
            choose_target(
                &perception,
                eye,
                Vec3::NEG_Z,
                ColliderId(0),
                &empty,
                &[near, nearer, far]
            ),
            Some(nearer),
            "the nearest visible one wins, regardless of its position in the slice"
        );
    }

    #[test]
    fn the_puppet_s_own_collider_never_blocks_its_own_sight() {
        let mut w = QueryWorld::new();
        w.set_dynamic(vec![own_body(7, Vec3::new(0.0, 1.0, -1.0))]);
        let perception = Perception {
            min_cos: -1.0,
            sight: SightParams::default(),
        };
        let target = Vec3::new(0.0, 1.0, -20.0);
        assert_eq!(
            choose_target(
                &perception,
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::NEG_Z,
                ColliderId(7),
                &w,
                &[target]
            ),
            Some(target)
        );
    }

    // ---- the state machine ------------------------------------------------------------------

    fn profile() -> Engagement {
        Engagement {
            chase_speed: 10.0,
            engage_range: 3.0,
            attack_cooldown: 1.0,
        }
    }

    #[test]
    fn idle_with_no_target_never_moves_or_attacks() {
        let mut state = AiState::default();
        let (pos, fired) = step(
            &mut state,
            Vec3::ZERO,
            None,
            &Steering::default(),
            &profile(),
            1.0 / 60.0,
        );
        assert_eq!(pos, Vec3::ZERO);
        assert!(!fired);
        assert_eq!(state.phase, AiPhase::Idle);
    }

    /// T09-043: `step` itself no longer clamps movement to [`Engagement::engage_range`] (module
    /// docs on `step`) — that clamp was T09-041's own hard-coded chase, which this task replaces.
    /// With [`MoverKind::TowardsFoe`] the puppet instead walks straight at the live target every
    /// tick, same as before, confirmed here over a span that stays in [`AiPhase::Chase`]
    /// throughout.
    #[test]
    fn chase_with_towards_foe_walks_straight_at_the_target_every_tick() {
        let p = Engagement {
            chase_speed: 10.0,
            engage_range: 3.0,
            attack_cooldown: 1.0,
        };
        let mut state = AiState::default();
        let mut position = Vec3::ZERO;
        let target = Vec3::new(0.0, 0.0, -20.0);
        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            let (new_position, fired) = step(
                &mut state,
                position,
                Some(target),
                &Steering::default(),
                &p,
                dt,
            );
            assert!(!fired, "still well outside engage range");
            assert_eq!(state.phase, AiPhase::Chase);
            let before = (target - position).length();
            let after = (target - new_position).length();
            assert!(after < before, "every tick must close the distance");
            position = new_position;
        }
    }

    /// `brain-movement.md` section 3's own mover-selection/keep rule, run through `step` exactly
    /// as `crate::entities::GameplayWorld::think_ai` does: the band lookup re-chooses the mover
    /// (`crate::movers::default_mover_for_band`) every tick the band's own identifier changes,
    /// and [`MoverKind::DontMove`] — not an `engage_range` clamp inside `step` — is what actually
    /// stops the chase once the puppet enters the band (T09-043; replaces the old direct-`step`
    /// "stops exactly at the attack range" test, which asserted a clamp this task removes from
    /// `step` itself).
    #[test]
    fn mover_selection_and_the_keep_rule_stop_a_towards_foe_chase_once_a_band_is_entered() {
        let bands = [Band {
            id: BandId::Melee,
            distance: 3.0,
        }];
        let engagement = Engagement {
            chase_speed: 10.0,
            engage_range: 3.0,
            attack_cooldown: 1.0,
        };
        let mut state = AiState::default();
        let mut bb = Blackboard::default();
        let target = Vec3::new(0.0, 0.0, -20.0);
        let mut position = Vec3::ZERO;
        let dt = 1.0 / 60.0;
        let mut saw_towards_foe = false;
        for i in 0..1200 {
            let now = i as f32 * dt;
            bb.observe_sight(Some((Foe::Player(0), target)), 1.0, now);
            let horizontal_distance = (target - position).length();
            let matched = band_lookup(&bands, horizontal_distance);
            bb.observe_band(matched, horizontal_distance, now, 0.0);
            if bb.mover == MoverKind::TowardsFoe {
                saw_towards_foe = true;
            }
            let steering = Steering {
                mover: bb.mover,
                foe_seen_on_last_test: bb.foe_seen_on_last_test,
                band_start: matched.map(|m| m.start).unwrap_or(0.0),
                band_end: matched.map(|m| m.end).unwrap_or(0.0),
                next_band_distance: 0.0,
                area_ratio: bb.area_ratio,
                puppet_rnd: 0.0,
                time_since_start: now - bb.mover_started,
                move_period: None,
                movement_goal_override: None,
                attack_allowed: true,
            };
            let (new_position, _) = step(
                &mut state,
                position,
                Some(target),
                &steering,
                &engagement,
                dt,
            );
            position = new_position;
        }
        assert!(saw_towards_foe, "started the chase with no band at all");
        assert_eq!(
            bb.mover,
            MoverKind::DontMove,
            "re-chosen to the melee band's own default mover (section 3.2)"
        );
        let final_distance = (target - position).length();
        assert!(
            final_distance <= 3.0 + 1e-3,
            "stopped inside the band: {final_distance}"
        );
        assert!(
            final_distance >= 3.0 - engagement.chase_speed * dt - 1e-3,
            "froze at most one tick's step past the band edge: {final_distance}"
        );

        // The keep rule (section 3.1): run a few more ticks at a frozen position; the band
        // identifier never changes, so the mover must stay exactly `DontMove`, never recomputed.
        let kept_mover = bb.mover;
        for _ in 0..10 {
            let now = bb.mover_started; // irrelevant to the keep rule itself
            let horizontal_distance = (target - position).length();
            let matched = band_lookup(&bands, horizontal_distance);
            bb.observe_band(matched, horizontal_distance, now, 0.0);
            assert_eq!(
                bb.mover, kept_mover,
                "kept: the band identifier did not change"
            );
        }
    }

    /// Once the puppet's own band is `Melee`, [`default_mover_for_band`] gives
    /// [`MoverKind::DontMove`] (the roadmap line's own "don't-move while attacking" example) —
    /// this is what actually keeps an attacking puppet still now, not a `step`-level clamp
    /// (module docs on `step`; T09-043 replaces the old test of the same name, which asserted
    /// that clamp directly).
    #[test]
    fn attack_paces_itself_on_the_cooldown_and_does_not_move_with_the_dont_move_mover() {
        let p = profile();
        let mut state = AiState::default();
        let position = Vec3::ZERO;
        let target = Vec3::new(0.0, 0.0, -2.0); // already inside the 3 m attack range
        let steering = Steering {
            mover: MoverKind::DontMove,
            ..Steering::default()
        };
        let dt = 0.5;
        let (pos1, fired1) = step(&mut state, position, Some(target), &steering, &p, dt);
        assert_eq!(pos1, position, "`DontMove` never moves the puppet");
        assert!(fired1, "the first attack fires immediately (fresh state)");
        let (_, fired2) = step(&mut state, position, Some(target), &steering, &p, dt);
        assert!(!fired2, "half the cooldown has not fired a second attack");
        let (_, fired3) = step(&mut state, position, Some(target), &steering, &p, dt);
        assert!(fired3, "the cooldown (1 s) has now elapsed");
        assert_eq!(state.phase, AiPhase::Attack);
    }

    #[test]
    fn an_invalid_dt_changes_nothing() {
        let p = profile();
        let mut state = AiState::default();
        let target = Vec3::new(0.0, 0.0, -10.0);
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let (pos, fired) = step(
                &mut state,
                Vec3::ZERO,
                Some(target),
                &Steering::default(),
                &p,
                bad,
            );
            assert_eq!(pos, Vec3::ZERO);
            assert!(!fired);
        }
    }

    #[test]
    fn stepping_is_deterministic() {
        let p = profile();
        let target = Vec3::new(1.0, 0.0, -17.0);
        let run = || {
            let mut state = AiState::default();
            let mut position = Vec3::new(-3.0, 0.0, 2.0);
            let mut fired_ticks = Vec::new();
            for i in 0..300 {
                let (new_position, fired) = step(
                    &mut state,
                    position,
                    Some(target),
                    &Steering::default(),
                    &p,
                    1.0 / 60.0,
                );
                position = new_position;
                if fired {
                    fired_ticks.push(i);
                }
            }
            (position, fired_ticks, state)
        };
        let a = run();
        let b = run();
        assert_eq!(a, b, "identical input must give an identical trace");
    }

    // ---- T09-042: band lookup ----------------------------------------------------------------

    /// `brain-movement.md`'s own worked example (test vectors): `Kleer.cb`, state `Default`,
    /// land bands (distance, id) = (3, `Slash`), (6, `Jump`), (25, `Close`), (70, `Middle`), (500,
    /// `Far`).
    fn kleer_bands() -> [Band<&'static str>; 5] {
        [
            Band {
                id: "Slash",
                distance: 3.0,
            },
            Band {
                id: "Jump",
                distance: 6.0,
            },
            Band {
                id: "Close",
                distance: 25.0,
            },
            Band {
                id: "Middle",
                distance: 70.0,
            },
            Band {
                id: "Far",
                distance: 500.0,
            },
        ]
    }

    #[test]
    fn band_lookup_matches_the_spec_s_kleer_worked_example() {
        let bands = kleer_bands();
        assert_eq!(band_lookup(&bands, -1.0), None, "no foe: no band");
        assert_eq!(band_lookup(&bands, 0.0).map(|m| m.id), Some("Slash"));
        assert_eq!(band_lookup(&bands, 2.99).map(|m| m.id), Some("Slash"));
        assert_eq!(
            band_lookup(&bands, 3.0).map(|m| m.id),
            Some("Jump"),
            "exactly equal to a band's distance belongs to the next band"
        );
        assert_eq!(band_lookup(&bands, 3.01).map(|m| m.id), Some("Jump"));
        assert_eq!(band_lookup(&bands, 499.0).map(|m| m.id), Some("Far"));
        assert_eq!(
            band_lookup(&bands, 500.0),
            None,
            "beyond the last band: no band"
        );
        assert_eq!(band_lookup(&bands, 600.0), None);
    }

    #[test]
    fn band_lookup_s_area_ratio_matches_the_spec_s_worked_example() {
        let bands = kleer_bands();
        // "Area ratio at d = 4.5 in `Jump`: start 3, end 6: `1 - (4.5-3)/(6-3)` = 0.5."
        let m = band_lookup(&bands, 4.5).expect("4.5 is inside Jump");
        assert_eq!(m.id, "Jump");
        assert_eq!(m.start, 3.0);
        assert_eq!(m.end, 6.0);
        assert!((m.area_ratio - 0.5).abs() < 1e-6);
        // Right at the inner edge: ratio 1.0.
        let inner = band_lookup(&bands, 3.0).expect("3.0 is inside Jump");
        assert_eq!(inner.area_ratio, 1.0);
    }

    #[test]
    fn band_lookup_is_deterministic() {
        let bands = kleer_bands();
        let run = |d: f32| band_lookup(&bands, d);
        for d in [-1.0, 0.0, 3.0, 4.5, 70.0, 499.0, 500.0] {
            assert_eq!(
                run(d),
                run(d),
                "identical input must give an identical answer"
            );
        }
    }

    #[test]
    fn band_lookup_hands_over_the_next_band_s_distance() {
        let bands = kleer_bands();
        let jump = band_lookup(&bands, 4.5).expect("in Jump");
        assert_eq!(jump.next, Some(bands[2].distance));
        let last = band_lookup(&bands, 499.0).expect("in Far");
        assert_eq!(last.next, None, "the last band has no next one");
    }

    // ---- T09-042: blackboard ------------------------------------------------------------------

    #[test]
    fn the_blackboard_updates_on_sight_and_records_the_live_position() {
        let mut bb = Blackboard::default();
        assert_eq!(bb.foe, None);
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(1.0, 0.0, 2.0))), 1.0, 0.0);
        assert_eq!(bb.foe, Some(Foe::Player(0)));
        assert_eq!(bb.foe_last_seen, Vec3::new(1.0, 0.0, 2.0));
        assert!(bb.foe_seen_on_last_test);
        assert_eq!(
            bb.mover_started, 0.0,
            "freshly acquired: the mover starts now"
        );
        // Still seen next tick, at a new position: last-seen tracks the live one, no new start.
        bb.observe_sight(
            Some((Foe::Player(0), Vec3::new(5.0, 0.0, 2.0))),
            1.0,
            1.0 / 60.0,
        );
        assert_eq!(bb.foe_last_seen, Vec3::new(5.0, 0.0, 2.0));
        assert!(bb.foe_seen_on_last_test);
        assert_eq!(bb.mover_started, 0.0, "the same foe: the mover is kept");
    }

    #[test]
    fn the_blackboard_updates_on_losing_sight_and_keeps_the_last_seen_position() {
        let mut bb = Blackboard::default();
        bb.observe_sight(Some((Foe::Player(2), Vec3::new(10.0, 0.0, 0.0))), 1.0, 0.0);
        bb.observe_sight(None, 1.0, 1.0 / 60.0);
        assert_eq!(
            bb.foe,
            Some(Foe::Player(2)),
            "the foe is not cleared just because it is out of sight"
        );
        assert_eq!(
            bb.foe_last_seen,
            Vec3::new(10.0, 0.0, 0.0),
            "the last-seen position is kept"
        );
        assert!(!bb.foe_seen_on_last_test);
    }

    #[test]
    fn the_puppet_steers_towards_the_last_seen_position_once_out_of_sight() {
        let mut bb = Blackboard::default();
        let live = [Vec3::new(10.0, 0.0, 0.0)];
        bb.observe_sight(Some((Foe::Player(0), live[0])), 1.0, 0.0);
        assert_eq!(
            bb.steer_target(Some(live[0])),
            Some(live[0]),
            "seen: steers to the live position"
        );
        bb.observe_sight(None, 1.0, 1.0);
        assert_eq!(
            bb.steer_target(Some(Vec3::new(999.0, 0.0, 0.0))),
            Some(Vec3::new(10.0, 0.0, 0.0)),
            "lost: steers to the last-seen position, not wherever the live slice now says"
        );
    }

    #[test]
    fn the_foe_is_forgotten_only_after_the_spec_s_60_second_timeout() {
        let mut bb = Blackboard::default();
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(10.0, 0.0, 0.0))), 1.0, 0.0);
        bb.observe_sight(None, 1.0, 0.0); // lost at t = 0
        assert!(
            !bb.should_forget(59.9),
            "not yet: under 60 s since it was lost"
        );
        assert!(bb.should_forget(60.0), "the spec's own 60 s rule");
        bb.forget();
        assert_eq!(bb.foe, None);
        assert_eq!(bb.steer_target(Some(Vec3::new(10.0, 0.0, 0.0))), None);
        assert_eq!(bb.band, None);
        assert_eq!(bb.mover_reason, MoverReason::None);
    }

    #[test]
    fn re_seeing_the_foe_before_the_timeout_cancels_the_forget() {
        let mut bb = Blackboard::default();
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(10.0, 0.0, 0.0))), 1.0, 0.0);
        // Seen continuously up to t = 10 (`last_seen_at` tracks the live tick, not the
        // acquisition tick), then lost.
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(10.0, 0.0, 0.0))), 1.0, 10.0);
        bb.observe_sight(None, 1.0, 10.0 + 1.0 / 60.0);
        assert!(
            !bb.should_forget(69.9),
            "under 60 s since it was last seen (t = 10)"
        );
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(11.0, 0.0, 0.0))), 1.0, 70.0);
        assert!(
            !bb.should_forget(200.0),
            "seen again: never forgotten while still seen"
        );
    }

    #[test]
    fn the_blackboard_s_band_observation_matches_the_spec_s_kept_rule() {
        let mut bb = Blackboard::default();
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(5.0, 0.0, 0.0))), 0.5, 0.0);
        let bands = [
            Band {
                id: BandId::Melee,
                distance: 3.0,
            },
            Band {
                id: BandId::Shoot,
                distance: 20.0,
            },
        ];
        let m1 = band_lookup(&bands, 5.0);
        bb.observe_band(m1, 5.0, 0.0, 0.0);
        assert_eq!(bb.band, Some(BandId::Shoot));
        assert_eq!(bb.mover_reason, MoverReason::Area);
        assert_eq!(bb.mover_started, 0.0);
        assert!(bb.area_ratio > 0.0 && bb.area_ratio <= 1.0);
        assert_eq!(bb.health_ratio, 0.5);
        assert_eq!(
            bb.mover,
            MoverKind::CircleAroundFoe {
                circle_right: false
            },
            "T09-043: the shoot band's own default mover (`puppet_rnd` 0.0 -> `circle_right` false)"
        );

        // Same band (area id unchanged) at a later tick: the mover is kept, start time untouched
        // (section 3.1's keep rule) even though `puppet_rnd` now differs — a changed `puppet_rnd`
        // must not itself re-choose the mover.
        let m2 = band_lookup(&bands, 6.0);
        bb.observe_band(m2, 6.0, 1.0, 1.0);
        assert_eq!(bb.band, Some(BandId::Shoot));
        assert_eq!(bb.mover_started, 0.0, "kept: the area id did not change");
        assert_eq!(
            bb.mover,
            MoverKind::CircleAroundFoe {
                circle_right: false
            },
            "kept: still `circle_right: false` from the first draw, not re-rolled"
        );

        // The band changes (Shoot -> Melee): the mover is re-chosen, start time resets.
        let m3 = band_lookup(&bands, 2.0);
        bb.observe_band(m3, 2.0, 2.0, 1.0);
        assert_eq!(bb.band, Some(BandId::Melee));
        assert_eq!(bb.mover_started, 2.0, "re-chosen: the area id changed");
        assert_eq!(
            bb.mover,
            MoverKind::DontMove,
            "T09-043: the melee band's own default mover"
        );

        // No band (beyond every one, or no foe): the ratios are the spec's own -1 sentinel, and
        // the mover reverts to `CMCTowardsFoe` (section 3.2's own default).
        bb.observe_band(None, -1.0, 3.0, 1.0);
        assert_eq!(bb.area_ratio, -1.0);
        assert_eq!(bb.distance_ratio, -1.0);
        assert_eq!(bb.mover, MoverKind::TowardsFoe);
    }

    /// `brain-movement.md` section 3.1 and 4.2 (T09-045): a navigation mover is kept whatever the
    /// band does, and when it ends the band's own mover is chosen again at the next lookup.
    #[test]
    fn a_navigation_mover_is_kept_across_band_changes_and_replaced_by_the_bands_own_when_it_ends() {
        use crate::navigation::NavMode;
        let bands = [
            Band {
                id: BandId::Melee,
                distance: 3.0,
            },
            Band {
                id: BandId::Shoot,
                distance: 20.0,
            },
        ];
        let mut bb = Blackboard::default();
        bb.observe_sight(Some((Foe::Player(0), Vec3::new(5.0, 0.0, 0.0))), 1.0, 0.0);
        bb.observe_band(band_lookup(&bands, 10.0), 10.0, 0.0, 0.0);
        assert_eq!(bb.mover_reason, MoverReason::Area);
        let shoot_mover = bb.mover;

        bb.set_navigation(NavMode::Navigating);
        assert_eq!(bb.mover_reason, MoverReason::Navigation);
        assert!(bb.is_navigating());
        // The band changes while navigating: the band is tracked, the mover and its start are not
        // re-chosen.
        bb.observe_band(band_lookup(&bands, 2.0), 2.0, 5.0, 0.0);
        assert_eq!(bb.band, Some(BandId::Melee));
        assert_eq!(bb.mover_reason, MoverReason::Navigation);
        assert_eq!(bb.mover, shoot_mover);
        assert_eq!(bb.mover_started, 0.0);

        // A failed plan is the same: kept.
        bb.set_navigation(NavMode::Failed);
        assert_eq!(bb.mover_reason, MoverReason::NavigationFailed);
        bb.observe_band(band_lookup(&bands, 10.0), 10.0, 6.0, 0.0);
        assert_eq!(bb.mover_reason, MoverReason::NavigationFailed);

        // The mover ends: the next lookup chooses the current band's mover, even though the band
        // did not change since the last lookup.
        bb.set_navigation(NavMode::Released);
        assert_eq!(bb.mover_reason, MoverReason::None);
        bb.observe_band(band_lookup(&bands, 10.0), 10.0, 7.0, 0.0);
        assert_eq!(bb.mover_reason, MoverReason::Area);
        assert_eq!(
            bb.mover_started, 7.0,
            "a fresh copy of the mover starts over"
        );
        assert_eq!(bb.mover, shoot_mover);
        assert!(!bb.rechoose_mover);
    }

    #[test]
    fn choose_target_indexed_reports_the_winning_index() {
        let empty = QueryWorld::new();
        let perception = Perception {
            min_cos: -1.0,
            sight: SightParams::default(),
        };
        let eye = Vec3::ZERO;
        let near = Vec3::new(0.0, 0.0, -2.0);
        let far = Vec3::new(0.0, 0.0, -10.0);
        assert_eq!(
            choose_target_indexed(
                &perception,
                eye,
                Vec3::NEG_Z,
                ColliderId(0),
                &empty,
                &[far, near]
            ),
            Some((1, near)),
            "the nearer one wins, and its own index (not the nearer-first slice position) is reported"
        );
    }

    /// A fixed draw for the circling tests.
    struct Draw(f32);
    impl crate::action_select::UnitRng for Draw {
        fn next_unit(&mut self) -> f32 {
            self.0
        }
    }

    fn circling(right: bool) -> Blackboard {
        Blackboard {
            mover: MoverKind::CircleAroundFoe {
                circle_right: right,
            },
            mover_started: 2.0,
            ..Blackboard::default()
        }
    }

    fn right_of(bb: &Blackboard) -> bool {
        match bb.mover {
            MoverKind::CircleAroundFoe { circle_right } => circle_right,
            other => panic!("not circling: {other:?}"),
        }
    }

    #[test]
    fn a_circling_mover_turns_round_between_its_two_times() {
        // The sci-fi grunt's mover: every 4 to 9 s; with a draw of 0.5 the first turn is 6.5 s
        // after the mover's first step (the draw is made then).
        let mut bb = circling(true);
        let flip = Some((4.0, 9.0));
        let mut draw = Draw(0.5);
        bb.tick_circling(flip, 2.0, &mut draw);
        assert!(right_of(&bb), "the first step only starts the clock");
        bb.tick_circling(flip, 8.4, &mut draw);
        assert!(right_of(&bb), "6.4 s: not yet");
        bb.tick_circling(flip, 8.6, &mut draw);
        assert!(!right_of(&bb), "6.6 s: turned round");
        bb.tick_circling(flip, 15.0, &mut draw);
        assert!(!right_of(&bb), "6.4 s after the turn: not yet again");
        bb.tick_circling(flip, 15.2, &mut draw);
        assert!(right_of(&bb), "6.6 s after the turn: back the first way");
    }

    #[test]
    fn a_circling_mover_with_no_times_never_turns_round() {
        for flip in [None, Some((0.0, 9.0)), Some((4.0, 0.0))] {
            let mut bb = circling(false);
            let mut draw = Draw(0.0);
            bb.tick_circling(flip, 0.0, &mut draw);
            bb.tick_circling(flip, 1000.0, &mut draw);
            assert!(!right_of(&bb), "{flip:?}");
        }
    }

    #[test]
    fn a_new_circling_mover_starts_its_clock_again() {
        let mut bb = circling(true);
        let flip = Some((4.0, 4.0));
        let mut draw = Draw(0.0);
        bb.tick_circling(flip, 2.0, &mut draw);
        bb.tick_circling(flip, 6.5, &mut draw);
        assert!(!right_of(&bb));
        // The band changes and the mover is chosen again, at 10 s.
        bb.mover = MoverKind::CircleAroundFoe { circle_right: true };
        bb.mover_started = 10.0;
        bb.circle = CircleClock::default();
        bb.tick_circling(flip, 10.0, &mut draw);
        bb.tick_circling(flip, 13.9, &mut draw);
        assert!(right_of(&bb), "3.9 s after its start: not yet");
        bb.tick_circling(flip, 14.1, &mut draw);
        assert!(!right_of(&bb));
    }

    #[test]
    fn a_wall_turns_a_circling_mover_round_at_most_once_a_second() {
        let mut bb = circling(true);
        bb.circle_wall_hit(5.0);
        assert!(!right_of(&bb), "the first hit always turns it");
        bb.circle_wall_hit(5.5);
        assert!(!right_of(&bb), "half a second later: ignored");
        bb.circle_wall_hit(6.1);
        assert!(
            !right_of(&bb),
            "0.6 s after the last hit: still the same contact"
        );
        bb.circle_wall_hit(7.2);
        assert!(
            right_of(&bb),
            "more than a second without a hit: turned again"
        );
    }

    #[test]
    fn the_circling_clocks_leave_other_movers_alone() {
        let mut bb = Blackboard::default();
        let mut draw = Draw(0.3);
        bb.tick_circling(Some((1.0, 2.0)), 50.0, &mut draw);
        bb.circle_wall_hit(50.0);
        assert_eq!(bb.mover, MoverKind::TowardsFoe);
        assert_eq!(bb.circle, CircleClock::default());
    }

    #[test]
    fn a_save_without_the_circling_clocks_still_loads() {
        #[derive(serde::Serialize)]
        struct Older {
            state: u16,
            mover: MoverKind,
        }
        let bytes = rmp_serde::to_vec_named(&Older {
            state: 3,
            mover: MoverKind::CircleAroundFoe { circle_right: true },
        })
        .expect("encodes");
        let bb: Blackboard = rmp_serde::from_slice(&bytes).expect("an older save loads");
        assert_eq!(bb.state, 3);
        assert!(right_of(&bb));
        assert_eq!(bb.circle, CircleClock::default());
    }
}
