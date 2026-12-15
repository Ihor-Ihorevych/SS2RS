//! AI framework (d) — roadmap T09-044: the brain's **action selection**: how a puppet picks what
//! to do at a think point from the action lists of a behaviour (`docs/re/behavior-action-choice.md`,
//! `docs/re/behavior-validity-terms.md`, `docs/re/behavior-action-classes.md` section 3).
//!
//! This module is pure data plus pure functions (no entities, no physics): a caller describes a
//! puppet's situation ([`Situation`]), hands over the action lists that apply ([`Handlers`]) and a
//! random source ([`UnitRng`]), and gets back which action started ([`Handled`]). What "executing"
//! an action means is the caller's business (a closure answering "did the puppet accept it?"), so
//! the same evaluator serves attack picking today and the whole action catalogue (animations,
//! state changes, sounds ...); the real `.cb` lists arrive through `crate::behavior` (T09-063).
//!
//! ## The rules implemented
//!
//! * **Three levels** ([`handle_moment`]): the puppet's own *instance* handler first, then the
//!   *band's* list, then the *state's*, then the *behaviour-wide* one; the first level whose list
//!   for the moment **starts** an action ends the search. A level is left for the next one when it
//!   has no list for the moment, when its list yields nothing, or when the chosen action's
//!   execution reports failure. The instance handler uses the random number drawn when the
//!   situation was built; the behaviour search uses a **second, fresh** draw (the brain draws one
//!   in the situation cache and again when it starts the character action).
//! * **One list** (`select_in_handler`): every action is evaluated, none skipped after a
//!   success. An action drops out when its validity term fails (`IsValid XOR vt_bNotTrue`) or when
//!   its weight is not above zero after the weight is multiplied by its optional health, distance
//!   and area-ratio graphs. A matching list that is empty, or whose survivors weigh nothing, ends
//!   the whole selection with "nothing" (later lists are not tried). Otherwise the first survivor
//!   whose running share `sum(w / total)` is **greater than** the draw `r` is chosen, executed
//!   exactly once, and the selection ends with whatever that execution returned (no second draw).
//! * **Special actions**: [`ActionKind::PassOn`] ("Pass on handling", the data's `CBADefaultAction`)
//!   always fails so the search moves to the next level; [`ActionKind::NoAction`] ("Do nothing",
//!   `CBANoAction`) always succeeds without doing anything, so the search stops and the puppet
//!   waits for its next think point.
//! * **Validity terms** ([`ValidityTerm`]): all twelve classes. The war-measure term reads the
//!   world-info entity's once-per-second 60-sample ring ([`WarRing`], T09-079; no stored `.cb` uses
//!   the term, `behavior-validity-terms.md` section 6). The negation flag is applied by the
//!   evaluator, a combiner evaluates both sub-terms (no short cut) and a missing sub-term makes
//!   it false.
//! * **Think period** ([`think_period`], [`think_delay`]): the "frequency over area ratio" graph of
//!   a band is the *time between two think points* in seconds, randomised per puppet and divided
//!   by the difficulty's think multiplier; the delay counts from the last started action or failed
//!   search and is never below [`MIN_THINK_DELAY`].
//!
//! ## Checked against the decompiled original
//!
//! The list selection, the three-level order, the draw order and the oscillator's period formula
//! were read in the decompiled game code and agree with `behavior-action-choice.md` on every rule
//! above, including the strict `r < running sum` test and "a matching list with no survivors ends
//! the selection". No disagreement with the spec was found in the selection itself. One existing
//! stand-in does differ from the code: the *distance ratio* is the distance divided by the
//! **behaviour's** own first range member, whereas `crate::ai::Blackboard` (T09-042) divides by
//! the band's outer edge for want of that member (see [`Situation::distance_ratio`]).
//!
//! ## Randomness
//!
//! The original draws from the engine's global generator; its sequence cannot be reproduced and
//! only its uniform distribution matters (`hitscan-shot.md` section 4). This module asks for any
//! [`UnitRng`]; [`ActionRng`] is the deterministic, per-puppet, seed-from-entity-id generator the
//! game uses, so a replay makes the same choices regardless of how many other puppets think.

use ss2_core::math::Vec3;

/// A moment the brain raises (`behavior-action-choice.md` section 3). Only [`Moment::Action`]
/// exists per band; the others are state-level or behaviour-wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Moment {
    /// Raised at every think point while the puppet has a foe.
    Action,
    /// Raised at a think point with no foe.
    Idle,
    /// The puppet was hurt.
    Damage,
    /// A foe was assigned.
    FoeAssigned,
    /// A `.cb` state began.
    BeginState,
    /// A `.cb` state ended.
    EndState,
    /// The puppet was created.
    Born,
    /// Every foe died.
    AllFoesDied,
    /// A tool was picked up.
    ToolPicked,
    /// Riding started.
    StartRiding,
    /// Riding stopped.
    StopRiding,
    /// The empty moment id (three band lists in the data carry it; no stored file raises it).
    Empty,
}

/// What an action does when chosen (`behavior-action-choice.md` section 6).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ActionKind<A> {
    /// A real action; its execution is up to the caller.
    Act(A),
    /// `CBADefaultAction`, "Pass on handling": execution fails, the next level is tried.
    PassOn,
    /// `CBANoAction`, "Do nothing": execution succeeds and nothing happens.
    NoAction,
}

/// A weight multiplier graph (`ba_pgrWeightOver...Multiplier`, and a band's period graph).
/// All the stored weight graphs are null; the stored period graphs are all constants.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ValueGraph {
    /// `CValueGraph`: a constant.
    Constant(f32),
    /// Control points `(x, y)` in ascending `x`, linearly interpolated and held flat beyond the
    /// ends. An empty list is the constant 0.
    Points(Vec<(f32, f32)>),
}

impl ValueGraph {
    /// The graph's value at `x`.
    #[must_use]
    pub fn value(&self, x: f32) -> f32 {
        match self {
            Self::Constant(c) => *c,
            Self::Points(points) => {
                let (Some(first), Some(last)) = (points.first(), points.last()) else {
                    return 0.0;
                };
                if x <= first.0 {
                    return first.1;
                }
                if x >= last.0 {
                    return last.1;
                }
                for pair in points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if x <= b.0 {
                        let span = b.0 - a.0;
                        if span <= 0.0 {
                            return b.1;
                        }
                        return a.1 + (b.1 - a.1) * ((x - a.0) / span);
                    }
                }
                last.1
            }
        }
    }
}

/// One entry of an action list (`CBehaviorAction`: weight, optional term, three optional graphs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActionEntry<A> {
    /// What the entry does.
    pub kind: ActionKind<A>,
    /// `ba_fWeight`.
    pub weight: f32,
    /// `ba_pcValidityTerm`: `None` always holds.
    pub term: Option<ValidityTerm>,
    /// `ba_pgrWeightOverDistanceMultiplier`, evaluated at [`Situation::distance_ratio`].
    pub over_distance: Option<ValueGraph>,
    /// `ba_pgrWeightOverHealthMultiplier`, evaluated at [`Situation::health_ratio`].
    pub over_health: Option<ValueGraph>,
    /// `ba_pgrWeightOverAreaRatioMultiplier`, evaluated at [`Situation::area_ratio`].
    pub over_area: Option<ValueGraph>,
}

impl<A> ActionEntry<A> {
    /// A plain entry: weight, no term, no graphs (every stored `.cb` action but 104).
    #[must_use]
    pub fn new(kind: ActionKind<A>, weight: f32) -> Self {
        Self {
            kind,
            weight,
            term: None,
            over_distance: None,
            over_health: None,
            over_area: None,
        }
    }

    /// The same entry with a validity term.
    #[must_use]
    pub fn with_term(mut self, term: ValidityTerm) -> Self {
        self.term = Some(term);
        self
    }

    /// The effective weight in `situation`: `ba_fWeight` times each set graph, never below 0
    /// (a NaN counts as 0).
    fn effective_weight(&self, situation: &Situation) -> f32 {
        let mut w = self.weight;
        if let Some(g) = &self.over_distance {
            w *= g.value(situation.distance_ratio);
        }
        if let Some(g) = &self.over_health {
            w *= g.value(situation.health_ratio);
        }
        if let Some(g) = &self.over_area {
            w *= g.value(situation.area_ratio);
        }
        if w > 0.0 { w } else { 0.0 }
    }
}

/// The actions a handler holds for one moment (`CBehaviorActionList`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActionList<A> {
    /// The moment the list answers.
    pub moment: Moment,
    /// The entries, in stored order (the order matters: the draw walks it).
    pub actions: Vec<ActionEntry<A>>,
}

/// A handler: lists for several moments (`CAIMomentHandler`). The data never repeats a moment in
/// one handler; only the first matching list can matter.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MomentHandler<A> {
    /// The lists, in stored order.
    pub lists: Vec<ActionList<A>>,
}

impl<A> Default for MomentHandler<A> {
    fn default() -> Self {
        Self { lists: Vec::new() }
    }
}

impl<A> MomentHandler<A> {
    /// A handler with one list.
    #[must_use]
    pub fn single(moment: Moment, actions: Vec<ActionEntry<A>>) -> Self {
        Self {
            lists: vec![ActionList { moment, actions }],
        }
    }
}

// ---- the war measure ----------------------------------------------------------------------------

/// How many one-second samples the world-info entity's war-measure history keeps.
pub const WAR_RING_LEN: usize = 60;

/// The world-info entity's war-measure history (`behavior-validity-terms.md` section 4): once per
/// second the number of puppets that have a foe is stored, the oldest of 60 samples being
/// overwritten. `GetMaxWarMeasureLately(period)` is the maximum of the most recent samples. The
/// initial contents were not read from the original; zeros here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WarRing {
    #[serde(with = "crate::serde_array")]
    samples: [u16; WAR_RING_LEN],
    /// Where the next sample goes.
    next: usize,
}

impl Default for WarRing {
    fn default() -> Self {
        Self {
            samples: [0; WAR_RING_LEN],
            next: 0,
        }
    }
}

impl WarRing {
    /// Store this second's count of puppets with a foe.
    pub fn push(&mut self, count: usize) {
        self.samples[self.next] = u16::try_from(count).unwrap_or(u16::MAX);
        self.next = (self.next + 1) % WAR_RING_LEN;
    }

    /// The most puppets that had a foe in the last `period` seconds: the period is truncated to a
    /// whole number and clamped to 1 to 60 (the original prints a complaint outside that range and
    /// computes with the clamp), and the maximum is taken over that many most recent samples.
    #[must_use]
    pub fn max_lately(&self, period: f32) -> i32 {
        // A NaN period truncates to 0 and so clamps to 1.
        let count = (period as i64).clamp(1, WAR_RING_LEN as i64) as usize;
        (1..=count)
            .map(|back| self.samples[(self.next + WAR_RING_LEN - back) % WAR_RING_LEN])
            .max()
            .map_or(0, i32::from)
    }
}

// ---- the situation record -----------------------------------------------------------------------

/// The numbers the last hit left on a puppet (`behavior-validity-terms.md` section 2), for the
/// health term. All integers, like the original's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HealthRecord {
    /// `GetHealth()`.
    pub health: i32,
    /// `GetNominalHealth()`.
    pub nominal: i32,
    /// The whole damage of the last hit (not the health lost: armour takes part of it).
    pub last_damage: i32,
    /// The damage added up over the current burst (hits less than 0.25 s apart).
    pub accumulated: i32,
    /// Whether the last hit happened at this very simulation instant (mode 2's time test).
    pub hit_this_instant: bool,
}

/// The brain's action-selection record (`CActionSelectionData`) as far as selection and the terms
/// read it. The caller fills what it knows; a field a term needs and the caller lacks makes that
/// term false, as in the original when there is no foe.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Situation {
    /// The current band's id, `None` with no band.
    pub area: Option<u32>,
    /// `1 - (d - start) / (end - start)`; `-1` with no foe, `0` with a foe but no band.
    pub area_ratio: f32,
    /// The horizontal distance divided by the **behaviour's** first range member; `-1` with no
    /// foe, `0` with a foe but no band. (The blackboard of `crate::ai` has no such member yet and
    /// substitutes the band's outer edge: labelled there, and unused by every stored weight.)
    pub distance_ratio: f32,
    /// Health divided by maximum health.
    pub health_ratio: f32,
    /// Seconds since the brain's `.cb` state began.
    pub state_duration: f32,
    /// The health record.
    pub health: HealthRecord,
    /// The brain's foe manager holds a foe.
    pub has_foe: bool,
    /// The foe manager's `en_bHasFoeCandidates`.
    pub has_foe_candidates: bool,
    /// The foe is a player puppet.
    pub foe_is_player: bool,
    /// The foe is a legged puppet in knock-out and not yet getting up.
    pub foe_in_knock_out: bool,
    /// The foe's last melee attack hit its own foe.
    pub foe_melee_hit: bool,
    /// `(heading, pitch)` of the foe in degrees relative to the puppet ([`foe_angle`]); `None`
    /// without a foe.
    pub foe_angle: Option<(f32, f32)>,
    /// Distance to the closest player puppet, `None` when there is none.
    pub closest_player_distance: Option<f32>,
    /// The ids of the tools the puppet has attached.
    pub tools: Vec<String>,
    /// The world-info entity's war-measure history.
    pub war: WarRing,
}

impl Default for Situation {
    /// A puppet with no foe: ratios `-1`, nothing attached.
    fn default() -> Self {
        Self {
            area: None,
            area_ratio: -1.0,
            distance_ratio: -1.0,
            health_ratio: 1.0,
            state_duration: 0.0,
            health: HealthRecord::default(),
            has_foe: false,
            has_foe_candidates: false,
            foe_is_player: false,
            foe_in_knock_out: false,
            foe_melee_hit: false,
            foe_angle: None,
            closest_player_distance: None,
            tools: Vec::new(),
            war: WarRing::default(),
        }
    }
}

/// Heading and pitch of the direction to the foe, relative to the puppet's own Euler heading and
/// pitch, in degrees (`behavior-validity-terms.md` section 3). `to_foe` is the world vector from
/// the puppet to its foe; `puppet_heading`/`puppet_pitch` are the puppet's Euler angles in
/// radians. Positive heading is a foe on the puppet's left; both are wrapped to `[-180, 180)`. A
/// direction within 0.99 of vertical gets heading 0 before the subtraction; a zero vector gives
/// heading -180 and pitch 0.
#[must_use]
pub fn foe_angle(puppet_heading: f32, puppet_pitch: f32, to_foe: Vec3) -> (f32, f32) {
    use std::f32::consts::{PI, TAU};
    let u = to_foe.try_normalize().unwrap_or(Vec3::ZERO);
    let pitch = u.y.clamp(-1.0, 1.0).asin();
    let heading = if u.y > 0.99 || u.y < -0.99 {
        0.0
    } else {
        (-u.x).atan2(-u.z)
    };
    let wrap = |a: f32| {
        let mut w = (a + PI) % TAU;
        if w < 0.0 {
            w += TAU;
        }
        w - PI
    };
    (
        wrap(heading - puppet_heading).to_degrees(),
        wrap(pitch - puppet_pitch).to_degrees(),
    )
}

// ---- validity terms -----------------------------------------------------------------------------

/// `HealthObservation` (`vth_hoObservation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HealthMode {
    /// 0: `h < v`.
    Below,
    /// 1: `v < h`.
    Above,
    /// 2: the hit at this instant took health from above `v` to below it.
    DroppedBelow,
    /// 3: `v < h` and `v < h + d`.
    HealedAbove,
    /// 4: a new whole multiple of `v` of the nominal health was lost (or, accumulating, the burst
    /// damage is above `v`).
    DroppedEvery,
    /// 5: the last hit crossed a multiple of `v` downward.
    HealedEvery,
}

/// How a combiner joins its two sub-terms (`TC_AND` 0, `TC_OR` 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CombineOp {
    /// Both.
    And,
    /// Either.
    Or,
}

/// The term classes (`behavior-action-classes.md` section 3).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TermKind {
    /// `CBAVTHealth`.
    Health {
        /// The observation.
        mode: HealthMode,
        /// `vth_slValue`.
        value: i32,
        /// `vth_bAccumulative` (mode 4 only).
        accumulative: bool,
    },
    /// `CBAVTCurrentStateDuration`: the state is older than the value.
    CurrentStateDuration(f32),
    /// `CBAVTFoeAngle`: heading and pitch of the foe inside the (inclusive) ranges, degrees.
    FoeAngle {
        /// `fa_fHeadingMin`.
        heading_min: f32,
        /// `fa_fHeadingMax`.
        heading_max: f32,
        /// `fa_fPitchMin`.
        pitch_min: f32,
        /// `fa_fPitchMax`.
        pitch_max: f32,
    },
    /// `CBAVTFoeIsPlayer`.
    FoeIsPlayer,
    /// `CBAVTHasTool`: the puppet has an attached tool with this id.
    HasTool(String),
    /// `CBAVTPlayerDistance`: a player is within this distance (a closest-player query with that
    /// radius: taken as `<=`, **labelled**: the spec gives no boundary rule).
    PlayerDistance(f32),
    /// `CBAVTCurrentArea`: the current band's id equals this one.
    CurrentArea(u32),
    /// `CBAVTHasFoe`.
    HasFoe,
    /// `CBAVTHasFoeCandidate`.
    HasFoeCandidate,
    /// `CBAVTKnockOut`: the foe is in knock-out.
    KnockOut,
    /// `CBAVTMeleeSuccess`: the foe's last melee attack hit.
    MeleeSuccess,
    /// `CBAVTWarMeasure`: `measure <= GetMaxWarMeasureLately(past_period)`.
    WarMeasure {
        /// `wm_iWarMeasure`.
        measure: i32,
        /// `wm_fPastPeriod`, seconds.
        past_period: f32,
    },
    /// `CBAVTTermCombiner`; a missing sub-term makes it false.
    Combiner {
        /// `tc_pTermA`.
        a: Option<Box<ValidityTerm>>,
        /// `tc_pTermB`.
        b: Option<Box<ValidityTerm>>,
        /// `vtr_tcTermCombineOperation`.
        op: CombineOp,
    },
}

/// A validity term: a class plus the negation flag every term carries (`vt_bNotTrue`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ValidityTerm {
    /// `vt_bNotTrue`, applied by whoever evaluates the term, never by the class itself.
    pub not_true: bool,
    /// The class and its members.
    pub kind: TermKind,
}

impl ValidityTerm {
    /// A term that is not negated.
    #[must_use]
    pub fn new(kind: TermKind) -> Self {
        Self {
            not_true: false,
            kind,
        }
    }

    /// The same term with `vt_bNotTrue` set.
    #[must_use]
    pub fn negated(mut self) -> Self {
        self.not_true = true;
        self
    }

    /// Whether the term holds: `IsValid XOR vt_bNotTrue`.
    #[must_use]
    pub fn holds(&self, s: &Situation) -> bool {
        self.is_valid(s) != self.not_true
    }

    fn is_valid(&self, s: &Situation) -> bool {
        match &self.kind {
            TermKind::Health {
                mode,
                value,
                accumulative,
            } => health_term(&s.health, *mode, *value, *accumulative),
            TermKind::CurrentStateDuration(d) => *d < s.state_duration,
            TermKind::FoeAngle {
                heading_min,
                heading_max,
                pitch_min,
                pitch_max,
            } => {
                s.has_foe
                    && s.foe_angle.is_some_and(|(h, p)| {
                        *heading_min <= h && h <= *heading_max && *pitch_min <= p && p <= *pitch_max
                    })
            }
            TermKind::FoeIsPlayer => s.has_foe && s.foe_is_player,
            TermKind::HasTool(id) => s.tools.iter().any(|t| t == id),
            TermKind::PlayerDistance(d) => s.closest_player_distance.is_some_and(|c| c <= *d),
            TermKind::CurrentArea(id) => s.area == Some(*id),
            TermKind::HasFoe => s.has_foe,
            TermKind::HasFoeCandidate => s.has_foe_candidates,
            TermKind::KnockOut => s.has_foe && s.foe_in_knock_out,
            TermKind::MeleeSuccess => s.has_foe && s.foe_melee_hit,
            TermKind::WarMeasure {
                measure,
                past_period,
            } => *measure <= s.war.max_lately(*past_period),
            TermKind::Combiner { a, b, op } => match (a, b) {
                // Both sub-terms are always evaluated (no short cut), each by its own flag.
                (Some(a), Some(b)) => {
                    let (a, b) = (a.holds(s), b.holds(s));
                    match op {
                        CombineOp::And => a && b,
                        CombineOp::Or => a || b,
                    }
                }
                _ => false,
            },
        }
    }
}

/// `CBAVTHealth::IsValid` (`behavior-validity-terms.md` section 2), integer arithmetic. Modes 4
/// (not accumulating) and 5 divide by `value`; the original raises a processor fault on 0, here it
/// is simply false.
fn health_term(r: &HealthRecord, mode: HealthMode, value: i32, accumulative: bool) -> bool {
    let h = i64::from(r.health);
    let v = i64::from(value);
    let before = h + i64::from(r.last_damage);
    let nominal = i64::from(r.nominal);
    match mode {
        HealthMode::Below => h < v,
        HealthMode::Above => v < h,
        HealthMode::DroppedBelow => r.hit_this_instant && h < v && v < before,
        HealthMode::HealedAbove => v < h && v < before,
        HealthMode::DroppedEvery => {
            if accumulative {
                v < i64::from(r.accumulated)
            } else if nominal == before || v == 0 {
                false
            } else {
                (nominal - h) / v > (nominal - before) / v
            }
        }
        HealthMode::HealedEvery => v != 0 && h % v > before % v,
    }
}

// ---- randomness ---------------------------------------------------------------------------------

/// A source of uniform numbers in `[0, 1)`.
pub trait UnitRng {
    /// The next draw.
    fn next_unit(&mut self) -> f32;
}

/// A small deterministic generator (splitmix64, top 24 bits), seeded per puppet from its entity
/// id. It is `Copy` so it can sit in the AI blackboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ActionRng(u64);

impl ActionRng {
    /// A generator for the puppet identified by `key` (any value; the same key always gives the
    /// same sequence, different keys give unrelated ones).
    #[must_use]
    pub fn for_key(key: u64) -> Self {
        // One round of the mixer so that neighbouring ids do not start on neighbouring states.
        let mut g = Self(key ^ 0xA076_1D64_78BD_642F);
        let _ = g.next_u64();
        g
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl UnitRng for ActionRng {
    fn next_unit(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / (1u64 << 24) as f32
    }
}

// ---- selection ----------------------------------------------------------------------------------

/// Which level of the search started the action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandlerLevel {
    /// The puppet's own handler.
    Instance,
    /// The current band's list.
    Band,
    /// The current `.cb` state's list.
    State,
    /// The behaviour-wide list.
    Behaviour,
}

/// What the search ended with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome<'a, A> {
    /// The chosen action was executed and accepted.
    Action(&'a A),
    /// "Do nothing" was chosen: the moment is handled, nothing happens.
    NoAction,
    /// Nothing started (no list, no survivor, a pass-on, or the puppet refused).
    Nothing,
}

/// The result of [`handle_moment`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handled<'a, A> {
    /// What started, if anything.
    pub outcome: Outcome<'a, A>,
    /// The level that started it; `None` for [`Outcome::Nothing`].
    pub level: Option<HandlerLevel>,
}

impl<A> Handled<'_, A> {
    /// Whether an action started: what `HandleAIMoment` returns. When it does the brain restarts
    /// its action timer and marks the puppet non-idle; when it does not, the think point still
    /// restarts the timer.
    #[must_use]
    pub fn started(&self) -> bool {
        !matches!(self.outcome, Outcome::Nothing)
    }
}

/// The handlers that apply to one moment (`behavior-action-choice.md` section 3). The band and
/// state handlers are `None` when the puppet has no current band/state object.
#[derive(Debug)]
pub struct Handlers<'a, A> {
    /// The puppet's own handler, tried first.
    pub instance: Option<&'a MomentHandler<A>>,
    /// The current band's handler.
    pub band: Option<&'a MomentHandler<A>>,
    /// The current state's handler.
    pub state: Option<&'a MomentHandler<A>>,
    /// The behaviour-wide handler.
    pub behaviour: Option<&'a MomentHandler<A>>,
}

impl<A> Clone for Handlers<'_, A> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<A> Copy for Handlers<'_, A> {}

impl<A> Default for Handlers<'_, A> {
    fn default() -> Self {
        Self {
            instance: None,
            band: None,
            state: None,
            behaviour: None,
        }
    }
}

enum Picked<'a, A> {
    Act(&'a A),
    NoAction,
}

/// The list selection on one handler (`behavior-action-choice.md` section 4): `Some` when an
/// action started, `None` otherwise. `r` is the draw in `[0, 1]`.
fn select_in_handler<'a, A>(
    handler: &'a MomentHandler<A>,
    moment: Moment,
    situation: &Situation,
    r: f32,
    execute: &mut dyn FnMut(&A) -> bool,
) -> Option<Picked<'a, A>> {
    for list in &handler.lists {
        if list.moment != moment {
            continue;
        }
        // A matching list with no action ends the whole selection.
        if list.actions.is_empty() {
            return None;
        }
        // Every action is evaluated; the weights are summed in list order in f32.
        let survives = |e: &ActionEntry<A>| e.term.as_ref().is_none_or(|t| t.holds(situation));
        let mut total = 0.0_f32;
        for e in list.actions.iter().filter(|e| survives(e)) {
            total += e.effective_weight(situation);
        }
        // No survivor with weight ends the selection too (later lists are not tried).
        if total <= 0.0 || total.is_nan() {
            return None;
        }
        let mut running = 0.0_f32;
        for e in list.actions.iter().filter(|e| survives(e)) {
            let w = e.effective_weight(situation);
            if w <= 0.0 {
                continue;
            }
            running += w / total;
            if r < running {
                // Chosen: executed once, and the selection ends with its answer.
                return match &e.kind {
                    ActionKind::Act(a) => execute(a).then_some(Picked::Act(a)),
                    ActionKind::PassOn => None,
                    ActionKind::NoAction => Some(Picked::NoAction),
                };
            }
        }
        // Only reachable by float rounding when `r` is within ~1e-7 of 1: try the next list.
    }
    None
}

/// `HandleAIMoment` (`behavior-action-choice.md` sections 2 and 3): draw the situation's random
/// number, try the instance handler with it, then draw a fresh number and search band, state and
/// behaviour-wide in that order. `execute` runs the chosen action and answers whether the puppet
/// accepted it; it is called at most once.
pub fn handle_moment<'a, A>(
    handlers: Handlers<'a, A>,
    moment: Moment,
    situation: &Situation,
    rng: &mut dyn UnitRng,
    execute: &mut dyn FnMut(&A) -> bool,
) -> Handled<'a, A> {
    let to_handled = |picked: Option<Picked<'a, A>>, level| match picked {
        Some(Picked::Act(a)) => Some(Handled {
            outcome: Outcome::Action(a),
            level: Some(level),
        }),
        Some(Picked::NoAction) => Some(Handled {
            outcome: Outcome::NoAction,
            level: Some(level),
        }),
        None => None,
    };
    // The situation cache's own draw: used by the instance handler only.
    let r_cache = rng.next_unit();
    if let Some(h) = handlers.instance {
        let picked = select_in_handler(h, moment, situation, r_cache, execute);
        if let Some(done) = to_handled(picked, HandlerLevel::Instance) {
            return done;
        }
    }
    // The behaviour search draws again.
    let r = rng.next_unit();
    for (handler, level) in [
        (handlers.band, HandlerLevel::Band),
        (handlers.state, HandlerLevel::State),
        (handlers.behaviour, HandlerLevel::Behaviour),
    ] {
        if let Some(h) = handler {
            let picked = select_in_handler(h, moment, situation, r, execute);
            if let Some(done) = to_handled(picked, level) {
                return done;
            }
        }
    }
    Handled {
        outcome: Outcome::Nothing,
        level: None,
    }
}

// ---- the think period ----------------------------------------------------------------------------

/// The shortest delay between two think points, seconds.
pub const MIN_THINK_DELAY: f32 = 1e-5;

/// A band's timing (`cba_pgrActionFrequencyOverAreaRatio`, `cba_fActionPeriodRandomizeMultiplier`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BandTiming {
    /// The period in seconds over the area ratio. All 381 stored graphs are constants, 0 to 20 s
    /// (0 means "as fast as the engine allows").
    pub period: Option<ValueGraph>,
    /// `cba_fActionPeriodRandomizeMultiplier` (0.25 in 337 of 381 bands).
    pub randomize: f32,
}

/// The time after the last started action (or failed search) at which the next think point is due
/// (`behavior-action-choice.md` section 7).
///
/// * No band (no foe, or a foe beyond the last band): `1 + u` seconds, `u` a fresh draw.
/// * A band: its graph at `area_ratio` when it has one (else `1 + u`), times `1 + 2k` with
///   `k = (puppet_rnd - 0.5) * randomize` (fixed per puppet), divided by the difficulty's think
///   frequency multiplier (`think_multiplier`, above 0; anything else counts as 1).
#[must_use]
pub fn think_period(
    timing: Option<&BandTiming>,
    area_ratio: f32,
    puppet_rnd: f32,
    think_multiplier: f32,
    u: f32,
) -> f32 {
    let mut x = 1.0 + u;
    if let Some(t) = timing {
        if let Some(graph) = &t.period {
            x = graph.value(area_ratio);
        }
        let k = (puppet_rnd - 0.5) * t.randomize;
        x *= 1.0 + 2.0 * k;
        x /= if think_multiplier > 0.0 {
            think_multiplier
        } else {
            1.0
        };
    }
    x
}

/// The delay from `now` to the next think point: `last_action + period - now`, never below
/// [`MIN_THINK_DELAY`]. A brain with its "think immediately" flag set uses [`MIN_THINK_DELAY`]
/// directly instead.
#[must_use]
pub fn think_delay(last_action: f32, period: f32, now: f32) -> f32 {
    (last_action + period - now).max(MIN_THINK_DELAY)
}

#[cfg(test)]
#[path = "action_select_tests.rs"]
mod tests;
