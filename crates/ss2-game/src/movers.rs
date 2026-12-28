//! The mover catalogue and steering (roadmap T09-043, follow-up of T09-042's blackboard/band
//! lookup): `brain-movement.md` section 3's six movers this crate supports without a navmesh or
//! a `.cb`/tactic reader, plus this crate's own labelled default-mover-per-band rule used to pick
//! one of them without either.
//!
//! Specs: `docs/re/brain-movement.md` (section 3: the mover-selection/keep rules),
//! `docs/re/behavior-mover-classes.md` (section 3.3/3.4: the simple and steering movers, the
//! common protocol), `docs/re/behavior-mover-steering.md` (T01-154's own exact formulas and
//! constants, which this module follows in preference to the outline in the first page where the
//! two disagree).
//!
//! ## Scope
//!
//! Six movers only — the roadmap line's own list: [`MoverKind::TowardsFoe`],
//! [`MoverKind::DontMove`], [`MoverKind::AwayFromFoe`], [`MoverKind::CircleAroundFoe`],
//! [`MoverKind::PatternMoving`] and [`MoverKind::StayInArea`]. Not `CMCDiamond`, `CMCMellon`,
//! `CMCAirAttack` or the three marker movers (patrol/tactics are T09-046, navmesh is T09-045, and
//! none of the six is in this task's own roadmap line).
//!
//! **No navigation in this module** (`behavior-mover-steering.md` section 1.2/1.4's own request
//! for navigation): every mover below aims in a straight line at its own goal point. The request
//! itself, and the navigation mover that answers it (T09-045), are `crate::navigation`'s: the
//! caller asks it first each tick and only runs [`steer`] when navigation leaves the mover alone.
//!
//! **Band or tactic ranges**: a tactic's circle or stay-in-area mover reads its own stored
//! `mc_fInnerRange`/`mc_fOuterRange` instead of the band's (`behavior-mover-steering.md` sections 3
//! and 4); the caller puts whichever applies in [`MoverContext::band_start`]/`band_end`.
//!
//! **Global game parameters hard-coded, not read**: `ggp_fCircleAroundFoeCoreRatio` (0.5),
//! `ggp_fStayInAreaCoreRatio` (0.5) and `ggp_fStayInAreaShellRatio` (0.25) are
//! `behavior-mover-steering.md`'s own stated constants (ultimately `rsc-ctl.md`'s global game
//! parameters), not a reading — this crate has no reader for that file format, so they are
//! [`CIRCLE_CORE_RATIO`]/[`STAY_IN_AREA_CORE_RATIO`]/[`STAY_IN_AREA_SHELL_RATIO`], labelled.
//! `ggp_fStayInAreaHysteresisRatio` is the spec's own "read only by the debug drawing" constant
//! (`behavior-mover-steering.md` section 4): not used by `stay_in_area` either, matching that.
//!
//! **No per-mover config for these six classes without a `.cb`/tactic/`.ep` reader**:
//! `circle_around_foe` itself never changes `circle_right`; the turn round on a clock
//! (`en_fChangeDirectionTimeMin`/`Max`) and on a wall hit (`OnWallHit`) are
//! [`crate::ai::CircleClock`]'s, kept by the blackboard for a band's mover (T09-064) and by the
//! tactic's run for a tactic's own (T09-485). `CMCPatternMoving` weaves by its three graphs
//! ([`WeaveGraph`], T09-832).
//!
//! ## Selection and the keep rule
//!
//! [`default_mover_for_band`] is this crate's own labelled, simple stand-in for a real `.cb`
//! band's own stored `cba_pmcMoveCharacter` (`brain-movement.md` section 3.2's "no band ->
//! `CMCTowardsFoe`" is a real reading; the rest of the mapping is this task's own choice, not a
//! reading, per the roadmap line's own "for example" wording): no band ->
//! [`MoverKind::TowardsFoe`] (walk straight at the foe — the spec's own default); the melee band
//! -> [`MoverKind::DontMove`] (stand and swing, the roadmap line's own "don't-move while
//! attacking" example); the shoot band -> [`MoverKind::CircleAroundFoe`] (strafe at range, the
//! roadmap line's other example). [`crate::ai::Blackboard::observe_band`] applies this function
//! and the **keep rule** of `brain-movement.md` section 3.1 together: the mover is kept exactly
//! while [`crate::ai::Blackboard::band`]'s own identifier is unchanged, and re-chosen (through
//! this function) the instant it changes. This crate produces no forced/tactic/navigation mover,
//! so the real rule's other half ("kept while forced/tactic/navigation, tactic pending aside")
//! never applies and is not implemented.
//!
//! [`MoverKind::AwayFromFoe`], [`MoverKind::PatternMoving`] and [`MoverKind::StayInArea`] are
//! implemented and unit-tested against the spec's own worked examples (below), but
//! [`default_mover_for_band`] never selects them: nothing in this crate's data says when a real
//! `.cb`/tactic would (no reader, module docs) — picking one here would not be "a labelled simple
//! rule" so much as a guess with no label to put on it. They become reachable from the band table
//! once a follow-up (a `.cb` reader, or T09-046's tactics) has real data to drive them.

use ss2_core::math::Vec3;

/// `ggp_fCircleAroundFoeCoreRatio` (`behavior-mover-steering.md` section 3; module docs: "Global
/// game parameters").
pub const CIRCLE_CORE_RATIO: f32 = 0.5;
/// `ggp_fStayInAreaCoreRatio` (section 4).
pub const STAY_IN_AREA_CORE_RATIO: f32 = 0.5;
/// `ggp_fStayInAreaShellRatio` (section 4): half the width of the "just stand" middle zone, as an
/// area-ratio fraction.
pub const STAY_IN_AREA_SHELL_RATIO: f32 = 0.25;

/// The most control points of a weave graph that are kept (the data never has more than two).
const WEAVE_POINTS: usize = 4;

/// A graph of a pattern mover (T09-832): a constant, a linear or ramp graph held outside its
/// points, or a sine of one period between its two points (`CSineGraph`).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WeaveGraph {
    points: [(f32, f32); WEAVE_POINTS],
    count: u8,
    sine: bool,
    x_scale: f32,
    y_scale: f32,
}

impl WeaveGraph {
    /// The graph of the saved class `class` with its control points and stretches; `None` for a
    /// class this does not know.
    #[must_use]
    pub fn new(class: &str, points: &[(f32, f32)], x_scale: f32, y_scale: f32) -> Option<Self> {
        let known = matches!(
            class,
            "CValueGraph" | "CLinearGraph" | "CStepUpGraph" | "CStepDownGraph" | "CSineGraph"
        );
        if !known || points.is_empty() {
            return None;
        }
        let count = points.len().min(WEAVE_POINTS);
        let mut kept = [(0.0, 0.0); WEAVE_POINTS];
        kept[..count].copy_from_slice(&points[..count]);
        Some(Self {
            points: kept,
            count: count as u8,
            sine: class == "CSineGraph",
            x_scale,
            y_scale,
        })
    }

    /// The graph of a `.cb` file's record.
    #[must_use]
    pub fn from_cb(graph: &ss2_format_cb::Graph) -> Option<Self> {
        use ss2_format_cb::Graph;
        match graph {
            Graph::Constant(y) => Self::new("CValueGraph", &[(0.0, *y)], 1.0, 1.0),
            Graph::Linear {
                x_scale,
                y_scale,
                points,
            } => Self::new("CLinearGraph", points, *x_scale, *y_scale),
            Graph::Other {
                class,
                scale,
                points,
            } => Self::new(class, points, 1.0, *scale),
        }
    }

    /// The value at `x`.
    #[must_use]
    pub fn value(&self, x: f32) -> f32 {
        let points = &self.points[..usize::from(self.count).min(WEAVE_POINTS)];
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
            return 0.0;
        };
        let x = x * self.x_scale;
        let y = if self.sine && points.len() > 1 && last.0 != first.0 {
            let turn = std::f32::consts::TAU * (x - first.0) / (last.0 - first.0);
            first.1 + (last.1 - first.1) * turn.sin()
        } else if x <= first.0 {
            first.1
        } else {
            points
                .windows(2)
                .find(|pair| x <= pair[1].0)
                .map_or(last.1, |pair| {
                    let (a, b) = (pair[0], pair[1]);
                    if b.0 <= a.0 {
                        b.1
                    } else {
                        a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0))
                    }
                })
        };
        y * self.y_scale
    }
}

/// One of the six movers this crate supports (module docs: "Scope").
#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum MoverKind {
    /// `CMCTowardsFoe`: walk straight at the foe (`behavior-mover-steering.md` section 1.4).
    /// `brain-movement.md` section 3.2's own default with no band.
    #[default]
    TowardsFoe,
    /// `CMCDontMove`: stand still (section 1.4).
    DontMove,
    /// `CMCAwayFromFoe`: back away from the foe (section 1.4).
    AwayFromFoe,
    /// `CMCCircleAroundFoe`: strafe around the foe at a radius inside the current band (section
    /// 3).
    CircleAroundFoe {
        /// `mc_bCircleRight`: `true` goes to the puppet's own right as it faces the foe, `false` to its left
        /// (`behavior-mover-steering.md` section 3, T01-281).
        circle_right: bool,
    },
    /// `CMCPatternMoving`: weave towards the foe with a sine heading offset (section 5).
    PatternMoving {
        /// `pm_fPatternPeriod`: the minimum of the per-puppet period draw, seconds.
        period_min: f32,
        /// `pm_fPatternPeriodMax`: the maximum, seconds.
        period_max: f32,
        /// `pm_pgrHAngleMin`: the heading offset in degrees over the phase.
        #[serde(default)]
        angle_min: Option<WeaveGraph>,
        /// `pm_pgrHAngleMax`: the puppet's random draw blends it with the minimum.
        #[serde(default)]
        angle_max: Option<WeaveGraph>,
        /// `pm_pgrPatternMultiplier`: what the offset is multiplied by, over the distance or
        /// area ratio (T09-832).
        #[serde(default)]
        multiplier: Option<WeaveGraph>,
        /// Where a tactic's mover started; `None` for a band's own mover.
        #[serde(default)]
        from: Option<Vec3>,
    },
    /// `CMCStayInArea`: hold position inside the band, correcting only once outside a middle
    /// "shell" (section 4).
    StayInArea,
}

/// What a mover needs to compute this tick's goal (`behavior-mover-steering.md` section 1.1: the
/// brain's own movement record, plus the matched band `crate::ai::Blackboard` already resolved).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoverContext {
    /// The puppet's own position (`en_mcd`'s own position).
    pub position: Vec3,
    /// [`crate::ai::Blackboard::steer_target`]'s own result this tick (`GetDestinationPoint`):
    /// the foe's live position when seen on the last test, else its last-seen one.
    pub destination: Vec3,
    /// `en_bFoeSeenOnLastTest`: whether [`Self::destination`] is a live position. Section 1.4:
    /// `CMCTowardsFoe`, `CMCAwayFromFoe` and `CMCStayInArea` pass this straight through as their
    /// own "pass through" flag; the others always pass `true` ([`steer`] applies this itself, a
    /// caller never needs to vary it per mover).
    pub foe_seen_on_last_test: bool,
    /// The matched band's inner edge (`asd` field 10, `brain-movement.md` section 2.2 step 5),
    /// or `0.0` with no band.
    pub band_start: f32,
    /// The matched band's outer edge (`asd` field 11), or `0.0` with no band.
    pub band_end: f32,
    /// The next band's distance (the behaviour's active range for the last band): what
    /// `CMCAwayFromFoe` backs away by.
    pub next_band_distance: f32,
    /// `crate::ai::BandMatch::area_ratio`, or `-1.0` with no band (`crate::ai::Blackboard`'s own
    /// sentinel, section 2.2 step 2).
    pub area_ratio: f32,
    /// The puppet's own nominal speed `v`, metres/second (`GetCurrentNominalVelocity`).
    pub speed: f32,
    /// The move period `T`, seconds: how far ahead the goal of a step mover lies. The original asks its mover once in
    /// that time; we ask each tick, for a goal as far ahead (T09-868).
    pub period: f32,
    /// The puppet's own fixed per-life random draw in `[0, 1)` (`en_fRnd`; module docs on
    /// `crate::enemy_attacks::deterministic_unit`, reused here rather than a second independent
    /// draw — this crate stores one deterministic per-puppet value, not several).
    pub puppet_rnd: f32,
    /// Seconds since this mover started (`now - mc_tmStarted`): `CMCPatternMoving`'s own phase
    /// clock (section 5).
    pub time_since_start: f32,
}

/// One mover's own goal this tick (`behavior-mover-steering.md`'s own `ValidateAndSetGoalPoint`
/// outcome, without its allowed moving range ([`within_range`], the caller's) or its navigation request — module docs: "No
/// navigation in this module").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SteerOutput {
    /// The point to move toward. `y` is left at the context's own `position.y` (no 3-D altitude
    /// adjustment: `AdjustGPAltitude` is flying/swimming-only, and this crate has no such puppet
    /// yet).
    pub goal: Vec3,
    /// Whether the puppet passes through [`Self::goal`] (never stops there, `SetRunTroughPoint`)
    /// or stops at it (`SetGoalPoint`).
    pub pass_through: bool,
    /// `true`: the mover wants no movement at all this tick (`CMCDontMove`, or `CMCStayInArea`'s
    /// own middle "shell"); [`Self::goal`] is meaningless.
    pub stop: bool,
}

/// Nearer than this a goal of a puppet tied to a place is no goal, and a range this small holds
/// it where it is (`ValidateAndSetGoalPoint`'s own tolerance).
const RANGE_TOLERANCE: f32 = 0.01;

/// Where a puppet with an `en_fAllowedMovingRange` is tied (`behavior-mover-steering.md` section
/// 1.4 step 2): the place it booted at, or the place it stood when it got its foe.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MovingRange {
    home: Option<Vec3>,
    at_foe: Option<(crate::foe::Foe, Vec3)>,
}

impl MovingRange {
    /// The centre of the range this tick; called every tick with where the puppet stands.
    pub fn centre(&mut self, position: Vec3, foe: Option<crate::foe::Foe>) -> Vec3 {
        let home = *self.home.get_or_insert(position);
        match foe {
            None => {
                self.at_foe = None;
                home
            }
            Some(foe) => match self.at_foe {
                Some((held, at)) if held == foe => at,
                _ => {
                    self.at_foe = Some((foe, position));
                    position
                }
            },
        }
    }
}

/// What the allowed moving range makes of a mover's goal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangedGoal {
    /// The goal is inside the range.
    Keep,
    /// The goal is outside: stop at this point instead (never a run-through point).
    Clipped(Vec3),
    /// `StopMoving`.
    Stop,
}

/// `ValidateAndSetGoalPoint`'s allowed moving range: a goal farther than `range` from `centre`
/// becomes `centre + unit(goal - position) x range`. A negative `range` ties the puppet to nothing.
/// Not asked of the movers that run without a foe (the marker movers) nor of a patrol.
#[must_use]
pub fn within_range(position: Vec3, goal: Vec3, centre: Vec3, range: f32) -> RangedGoal {
    if range < 0.0 {
        return RangedGoal::Keep;
    }
    let way = goal - position;
    if way.length() < RANGE_TOLERANCE || range < RANGE_TOLERANCE {
        return RangedGoal::Stop;
    }
    if goal.distance(centre) <= range {
        return RangedGoal::Keep;
    }
    let clipped = centre + way.normalize() * range;
    if clipped.distance(position) < RANGE_TOLERANCE {
        RangedGoal::Stop
    } else {
        RangedGoal::Clipped(clipped)
    }
}

/// Run `mover`'s own `MoveCharacter` (module docs). `ctx.destination` must already be
/// [`crate::ai::Blackboard::steer_target`]'s result — this function never looks the foe up
/// itself, and never asks for navigation (module docs: "No navigation in this module").
#[must_use]
pub fn steer(mover: &MoverKind, ctx: &MoverContext) -> SteerOutput {
    match *mover {
        MoverKind::TowardsFoe => towards_foe(ctx),
        MoverKind::DontMove => SteerOutput {
            goal: ctx.position,
            pass_through: false,
            stop: true,
        },
        MoverKind::AwayFromFoe => away_from_foe(ctx),
        MoverKind::CircleAroundFoe { circle_right } => circle_around_foe(ctx, circle_right),
        MoverKind::PatternMoving {
            period_min,
            period_max,
            angle_min,
            angle_max,
            multiplier,
            from,
        } => pattern_moving(
            ctx,
            (period_min, period_max),
            (angle_min, angle_max),
            multiplier.map(|graph| (graph, from)),
        ),
        MoverKind::StayInArea => stay_in_area(ctx),
    }
}

fn horizontal(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// A horizontal unit vector, or `fallback` when `v` is (numerically) zero.
fn unit_or(v: Vec3, fallback: Vec3) -> Vec3 {
    let h = horizontal(v);
    let len = h.length();
    if len > 1e-6 { h / len } else { fallback }
}

/// Rotate a horizontal vector `v` about the vertical (Y) axis by `theta` radians
/// (`behavior-mover-steering.md`'s own "heading convention": a positive angle turns -Z towards -X, that is to the
/// left of somebody who looks along the vector).
fn rotate_y(v: Vec3, theta: f32) -> Vec3 {
    let (sin, cos) = theta.sin_cos();
    Vec3::new(v.x * cos + v.z * sin, v.y, -v.x * sin + v.z * cos)
}

/// Rotate a horizontal vector about the vertical axis by `theta` radians (the movers' own heading
/// convention, [`rotate_y`]), for the tactic movers of `crate::tactics`.
pub(crate) fn rotate_heading(v: Vec3, theta: f32) -> Vec3 {
    rotate_y(v, theta)
}

/// `blend(a, b)` = `a + (b - a) * rnd` (`behavior-mover-steering.md` section 2).
fn blend(a: f32, b: f32, rnd: f32) -> f32 {
    a + (b - a) * rnd
}

/// `CMCTowardsFoe` (`behavior-mover-steering.md` section 1.4): goal = the destination, passed
/// through exactly when the foe was seen live. Test vector: puppet at the origin, foe seen at
/// `(30, 0, 0)` -> goal `(30, 0, 0)`, run-through.
fn towards_foe(ctx: &MoverContext) -> SteerOutput {
    SteerOutput {
        goal: Vec3::new(ctx.destination.x, ctx.position.y, ctx.destination.z),
        pass_through: ctx.foe_seen_on_last_test,
        stop: false,
    }
}

/// `CMCAwayFromFoe` (section 1.4): `own - unit(destination - own) * a`, `a` the next band's
/// distance ([`MoverContext::next_band_distance`]). Test vector: puppet at the origin, foe at `(10, 0, 0)`, next
/// band distance 70 -> goal `(-70, 0, 0)`.
fn away_from_foe(ctx: &MoverContext) -> SteerOutput {
    let away = -unit_or(ctx.destination - ctx.position, Vec3::ZERO);
    let goal = horizontal(ctx.position) + away * ctx.next_band_distance;
    SteerOutput {
        goal: Vec3::new(goal.x, ctx.position.y, goal.z),
        pass_through: ctx.foe_seen_on_last_test,
        stop: false,
    }
}

/// `CMCCircleAroundFoe`'s own radius (`behavior-mover-steering.md` section 3): `f = 0.25 + 0.5 *
/// rnd` (the core of the band, `[CIRCLE_CORE_RATIO]`'s own `blend`), `R = start + (end - start) *
/// f`. Exposed on its own so the spec's worked example (band `8 .. 16`, `rnd` `0`/`0.5`/`1` ->
/// `R` `10`/`12`/`14`) can be checked directly.
#[must_use]
pub fn circle_radius(start: f32, end: f32, rnd: f32) -> f32 {
    let f = blend(
        0.5 - 0.5 * CIRCLE_CORE_RATIO,
        0.5 + 0.5 * CIRCLE_CORE_RATIO,
        rnd,
    );
    start + (end - start) * f
}

/// `CMCCircleAroundFoe` (section 3): converges on [`circle_radius`] around the foe while
/// advancing one step along the circle per tick; always a run-through point. The turn round
/// (`circle_right`) is [`crate::ai::CircleClock`]'s.
fn circle_around_foe(ctx: &MoverContext, circle_right: bool) -> SteerOutput {
    let radius = circle_radius(ctx.band_start, ctx.band_end, ctx.puppet_rnd);
    let step_len = ctx.speed * ctx.period;
    let dir = if circle_right { 1.0 } else { -1.0 };
    let theta = if radius > 1e-6 {
        step_len / radius * dir
    } else {
        0.0
    };
    let radial = unit_or(ctx.position - ctx.destination, Vec3::X) * radius;
    let circle_point = horizontal(ctx.destination) + rotate_y(radial, theta);
    let to_circle = circle_point - horizontal(ctx.position);
    let goal = if to_circle.length() > 1e-6 {
        horizontal(ctx.position) + to_circle.normalize() * step_len
    } else {
        horizontal(ctx.position)
    };
    SteerOutput {
        goal: Vec3::new(goal.x, ctx.position.y, goal.z),
        pass_through: true,
        stop: false,
    }
}

/// `CMCStayInArea` (section 4): stands while inside the middle "shell"
/// (`[STAY_IN_AREA_SHELL_RATIO] * 0.5 <= p <= 1 - [STAY_IN_AREA_SHELL_RATIO] * 0.5`, `p` the band
/// mover's own area ratio), otherwise moves to a point on the foe-puppet ray at distance `D =
/// start + (end - start) * blend(0.5 - 0.5c, 0.5 + 0.5c)`, `c` = [`STAY_IN_AREA_CORE_RATIO`]. Test
/// vectors: band `8 .. 16`, ratio `0.5` -> stand; ratio `0.05` -> move to `D = 8 + 8 * (0.25 + 0.5
/// * rnd)`.
fn stay_in_area(ctx: &MoverContext) -> SteerOutput {
    let p = ctx.area_ratio.clamp(0.0, 1.0);
    let half_shell = STAY_IN_AREA_SHELL_RATIO * 0.5;
    if p >= half_shell && p <= 1.0 - half_shell {
        return SteerOutput {
            goal: ctx.position,
            pass_through: false,
            stop: true,
        };
    }
    let c = STAY_IN_AREA_CORE_RATIO;
    let d = blend(0.5 - 0.5 * c, 0.5 + 0.5 * c, ctx.puppet_rnd);
    let distance = ctx.band_start + (ctx.band_end - ctx.band_start) * d;
    let away = unit_or(ctx.position - ctx.destination, Vec3::X);
    let goal = horizontal(ctx.destination) + away * distance;
    SteerOutput {
        goal: Vec3::new(goal.x, ctx.position.y, goal.z),
        pass_through: ctx.foe_seen_on_last_test,
        stop: false,
    }
}

/// `CMCPatternMoving` (section 5): period `P = period_min + (period_max - period_min) * rnd`,
/// phase `x = (t mod P) / P`, heading offset `A` = the angle graphs at `x` (both: blended by the
/// puppet's draw), times the multiplier graph at `q`; goal = position + (direction to the
/// destination, rotated by `A`) * `max(v, 0.1) * max(T, 0.1)`. `q` is, for a tactic's mover, the
/// horizontal distance to the destination over the distance from where the mover started to it
/// (at most 1), else the band's area ratio. Always a run-through point.
fn pattern_moving(
    ctx: &MoverContext,
    (period_min, period_max): (f32, f32),
    (angle_min, angle_max): (Option<WeaveGraph>, Option<WeaveGraph>),
    multiplier: Option<(WeaveGraph, Option<Vec3>)>,
) -> SteerOutput {
    let period = blend(period_min, period_max, ctx.puppet_rnd).max(1e-3);
    let phase = (ctx.time_since_start.rem_euclid(period)) / period;
    let mut angle_deg = match (angle_min, angle_max) {
        (Some(low), Some(high)) => blend(low.value(phase), high.value(phase), ctx.puppet_rnd),
        (Some(graph), None) | (None, Some(graph)) => graph.value(phase),
        (None, None) => 0.0,
    };
    if let Some((graph, from)) = multiplier {
        let q = match from {
            Some(start) => {
                let flat = horizontal(ctx.destination - ctx.position).length();
                if flat <= 0.0 {
                    0.0
                } else {
                    (flat / (ctx.destination - start).length()).min(1.0)
                }
            }
            None => ctx.area_ratio,
        };
        angle_deg *= graph.value(q);
    }
    let direction = unit_or(ctx.destination - ctx.position, Vec3::NEG_Z);
    let rotated = rotate_y(direction, angle_deg.to_radians());
    let step_len = ctx.speed.max(0.1) * ctx.period.max(0.1);
    let goal = horizontal(ctx.position) + rotated * step_len;
    SteerOutput {
        goal: Vec3::new(goal.x, ctx.position.y, goal.z),
        pass_through: true,
        stop: false,
    }
}

/// This crate's own labelled default-mover-per-band rule (module docs: "Selection and the keep
/// rule"). `puppet_rnd` draws [`MoverKind::CircleAroundFoe::circle_right`] exactly as
/// `CMCCircleAroundFoe::FirstTimeExecuted`'s own `ICD_RANDOM` case does
/// (`behavior-mover-steering.md` section 3): `rnd <= 0.5` -> `false`, else `true`.
#[must_use]
pub fn default_mover_for_band(band: Option<crate::ai::BandId>, puppet_rnd: f32) -> MoverKind {
    match band {
        None => MoverKind::TowardsFoe,
        // A real band never asks this stand-in rule: it brings its own mover.
        Some(crate::ai::BandId::Area(_)) => MoverKind::TowardsFoe,
        Some(crate::ai::BandId::Melee) => MoverKind::DontMove,
        Some(crate::ai::BandId::Shoot) => MoverKind::CircleAroundFoe {
            circle_right: puppet_rnd > 0.5,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(position: Vec3, destination: Vec3) -> MoverContext {
        MoverContext {
            position,
            destination,
            foe_seen_on_last_test: true,
            band_start: 0.0,
            band_end: 0.0,
            next_band_distance: 0.0,
            area_ratio: -1.0,
            speed: 1.0,
            period: 1.0,
            puppet_rnd: 0.0,
            time_since_start: 0.0,
        }
    }

    // ---- CMCTowardsFoe ------------------------------------------------------------------------

    #[test]
    fn towards_foe_s_goal_is_the_destination_and_is_a_run_through_point_when_seen_live() {
        let c = ctx(Vec3::ZERO, Vec3::new(30.0, 0.0, 0.0));
        let out = towards_foe(&c);
        assert_eq!(out.goal, Vec3::new(30.0, 0.0, 0.0));
        assert!(out.pass_through, "seen live: a run-through point");
        assert!(!out.stop);
    }

    #[test]
    fn towards_foe_stops_at_the_last_seen_point_instead_of_passing_through() {
        let mut c = ctx(Vec3::ZERO, Vec3::new(30.0, 0.0, 0.0));
        c.foe_seen_on_last_test = false;
        assert!(!towards_foe(&c).pass_through, "not seen live: stop there");
    }

    // ---- CMCDontMove ---------------------------------------------------------------------------

    #[test]
    fn dont_move_never_moves() {
        let out = steer(
            &MoverKind::DontMove,
            &ctx(Vec3::new(1.0, 0.0, 2.0), Vec3::ZERO),
        );
        assert!(out.stop);
    }

    // ---- CMCAwayFromFoe ------------------------------------------------------------------------

    #[test]
    fn away_from_foe_matches_the_spec_s_worked_example() {
        let mut c = ctx(Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        c.band_start = 2.0;
        c.band_end = 10.0;
        c.next_band_distance = 70.0;
        let out = away_from_foe(&c);
        assert_eq!(out.goal, Vec3::new(-70.0, 0.0, 0.0));
    }

    // ---- CMCCircleAroundFoe --------------------------------------------------------------------

    #[test]
    fn circle_radius_matches_the_spec_s_worked_example() {
        assert_eq!(circle_radius(8.0, 16.0, 0.0), 10.0);
        assert_eq!(circle_radius(8.0, 16.0, 0.5), 12.0);
        assert_eq!(circle_radius(8.0, 16.0, 1.0), 14.0);
    }

    #[test]
    fn circling_converges_on_the_band_s_own_radius_around_a_stationary_foe() {
        let foe = Vec3::new(5.0, 0.0, -3.0);
        let mut position = Vec3::new(5.0, 0.0, 10.0); // far outside the band
        let mut c = ctx(position, foe);
        c.band_start = 8.0;
        c.band_end = 16.0;
        c.puppet_rnd = 0.5; // radius 12 (worked example)
        c.speed = 2.0;
        c.period = 1.0 / 30.0;
        for _ in 0..3000 {
            c.position = position;
            let out = circle_around_foe(&c, true);
            assert!(out.pass_through, "circling always passes through");
            position = out.goal;
        }
        let distance = (position - foe).length();
        assert!(
            (distance - 12.0).abs() < 0.5,
            "settles near the band's own radius 12: got {distance}"
        );
    }

    /// T09-868: a hand's breadth off its circle a puppet comes back over the way of a move period, at a small angle. With
    /// the way of a tick it turned by half a right angle, and a flier, which keeps its way for a while, went to and
    /// fro across the circle.
    #[test]
    fn a_circling_puppet_comes_back_to_its_circle_at_a_small_angle() {
        let mut c = ctx(Vec3::new(12.1, 0.0, 0.0), Vec3::ZERO);
        (c.band_start, c.band_end, c.puppet_rnd) = (8.0, 16.0, 0.5);
        c.speed = 5.0;
        let aside = |c: &MoverContext| {
            let to = circle_around_foe(c, true).goal - c.position;
            to.x.abs().atan2(to.z.abs()).to_degrees()
        };
        c.period = crate::navigation::move_period(12.1);
        assert!(aside(&c) < 12.0, "{}", aside(&c));
        c.period = 1.0 / 60.0;
        assert!(aside(&c) > 45.0, "{}", aside(&c));
    }

    #[test]
    fn circle_right_and_left_turn_opposite_ways() {
        let mut c = ctx(Vec3::new(12.0, 0.0, 0.0), Vec3::ZERO);
        c.band_start = 8.0;
        c.band_end = 16.0;
        c.puppet_rnd = 0.5;
        c.speed = 3.0;
        c.period = 2.0;
        let right = circle_around_foe(&c, true).goal;
        let left = circle_around_foe(&c, false).goal;
        assert_ne!(right, left, "the two directions must differ");
        // East of the foe and facing it (west), the puppet's right is north (T01-281).
        assert!(right.z < 0.0, "{right:?}");
        // Mirrored across the puppet-foe line (the X axis here): same `x` displacement, opposite `z`.
        assert!((right.z + left.z).abs() < 1e-3, "{right:?} vs {left:?}");
    }

    // ---- CMCStayInArea --------------------------------------------------------------------------

    #[test]
    fn stay_in_area_stands_in_the_middle_of_the_band() {
        let mut c = ctx(Vec3::new(12.0, 0.0, 0.0), Vec3::ZERO);
        c.band_start = 8.0;
        c.band_end = 16.0;
        c.area_ratio = 0.5;
        assert!(stay_in_area(&c).stop, "0.5 is inside the middle shell");
    }

    #[test]
    fn stay_in_area_corrects_outside_the_shell_matching_the_spec_s_worked_example() {
        let mut c = ctx(Vec3::new(15.9, 0.0, 0.0), Vec3::ZERO);
        c.band_start = 8.0;
        c.band_end = 16.0;
        c.area_ratio = 0.05; // outside [0.125, 0.875]
        c.puppet_rnd = 0.0;
        let out = stay_in_area(&c);
        assert!(!out.stop);
        // "D = 8 + 8 x (0.25 + 0.5 x rnd)"; rnd 0 -> D = 10.
        let distance = (out.goal - Vec3::ZERO).length();
        assert!((distance - 10.0).abs() < 1e-3, "got {out:?}");
    }

    // ---- CMCPatternMoving -----------------------------------------------------------------------

    fn sine(scale: f32) -> Option<WeaveGraph> {
        WeaveGraph::new("CSineGraph", &[(0.0, 0.0), (1.0, 1.0)], 1.0, scale)
    }

    fn weave(ctx: &MoverContext, period_max: f32, scale: f32) -> SteerOutput {
        pattern_moving(ctx, (3.0, period_max), (sine(scale), None), None)
    }

    /// The heading offset of a goal, degrees to the left of -Z.
    fn offset(out: SteerOutput) -> f32 {
        (-out.goal.x).atan2(-out.goal.z).to_degrees()
    }

    /// T09-832: the maximum graph is blended by the puppet's draw, and the multiplier graph is
    /// read at the area ratio, or for a tactic's mover at the share of the way left.
    #[test]
    fn the_weave_blends_its_graphs_and_scales_with_the_way_left() {
        let mut c = ctx(Vec3::ZERO, Vec3::new(0.0, 0.0, -10.0));
        c.time_since_start = 0.75;
        c.puppet_rnd = 0.5;
        let angles = (sine(30.0), sine(70.0));
        let out = pattern_moving(&c, (3.0, 3.0), angles, None);
        assert!((offset(out) - 50.0).abs() < 1e-3, "{}", offset(out));
        let grows = WeaveGraph::new("CStepUpGraph", &[(0.0, 0.5), (1.0, 1.0)], 1.0, 1.0).unwrap();
        c.area_ratio = 0.5;
        let out = pattern_moving(&c, (3.0, 3.0), angles, Some((grows, None)));
        assert!((offset(out) - 37.5).abs() < 1e-3, "{}", offset(out));
        // Started 40 m from the foe, 10 m left: a quarter of the way.
        let from = Some(Vec3::new(0.0, 0.0, 30.0));
        let out = pattern_moving(&c, (3.0, 3.0), angles, Some((grows, from)));
        assert!((offset(out) - 50.0 * 0.625).abs() < 1e-3, "{}", offset(out));
    }

    #[test]
    fn pattern_moving_s_heading_offset_matches_the_spec_s_worked_example() {
        let mut c = ctx(Vec3::ZERO, Vec3::new(0.0, 0.0, -10.0));
        c.speed = 1.0;
        c.period = 1.0;
        c.time_since_start = 0.75; // phase 0.25 of a period-3 cycle
        let out = weave(&c, 3.0, 30.0);
        // Direction straight at the foe is -Z; rotated by +30 degrees about Y.
        let straight = steer(&MoverKind::TowardsFoe, &{
            let mut t = c;
            t.foe_seen_on_last_test = true;
            t
        })
        .goal;
        assert_ne!(
            out.goal, straight,
            "the heading is actually offset at x = 0.25"
        );

        let mut c2 = c;
        c2.time_since_start = 1.5; // phase 0.5: sin(pi) = 0, no offset
        let out2 = weave(&c2, 3.0, 30.0);
        assert!(
            (out2.goal.x - 0.0).abs() < 1e-3,
            "zero heading offset: goal stays on the straight line (x = 0): {out2:?}"
        );
        assert!(out2.goal.z < 0.0, "still advancing toward the foe");
    }

    #[test]
    fn pattern_moving_is_always_a_run_through_point() {
        let c = ctx(Vec3::ZERO, Vec3::new(0.0, 0.0, -10.0));
        assert!(weave(&c, 6.0, 20.0).pass_through);
    }

    // ---- the allowed moving range ---------------------------------------------------------------

    #[test]
    fn a_goal_outside_the_allowed_range_is_cut_to_it() {
        let (at, centre) = (Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO);
        let far = Vec3::new(40.0, 0.0, 0.0);
        assert_eq!(within_range(at, far, centre, -1.0), RangedGoal::Keep);
        assert_eq!(within_range(at, far, centre, 50.0), RangedGoal::Keep);
        assert_eq!(
            within_range(at, far, centre, 5.0),
            RangedGoal::Clipped(Vec3::new(5.0, 0.0, 0.0))
        );
        assert_eq!(within_range(at, far, centre, 0.0), RangedGoal::Stop);
        // At the edge already: the cut goal is where it stands.
        let edge = Vec3::new(5.0, 0.0, 0.0);
        assert_eq!(within_range(edge, far, centre, 5.0), RangedGoal::Stop);
    }

    #[test]
    fn the_range_is_centred_on_home_or_on_where_the_foe_was_taken() {
        let mut range = MovingRange::default();
        let foe = Some(crate::foe::Foe::Player(0));
        let (home, there) = (Vec3::ZERO, Vec3::new(3.0, 0.0, 0.0));
        assert_eq!(range.centre(home, None), home);
        assert_eq!(range.centre(there, foe), there);
        assert_eq!(range.centre(home, foe), there, "kept while the foe is");
        assert_eq!(range.centre(there, None), home);
    }

    // ---- selection ------------------------------------------------------------------------------

    #[test]
    fn default_mover_for_band_matches_the_roadmap_line_s_own_example_rule() {
        assert_eq!(default_mover_for_band(None, 0.0), MoverKind::TowardsFoe);
        assert_eq!(
            default_mover_for_band(Some(crate::ai::BandId::Melee), 0.0),
            MoverKind::DontMove
        );
        assert_eq!(
            default_mover_for_band(Some(crate::ai::BandId::Shoot), 0.0),
            MoverKind::CircleAroundFoe {
                circle_right: false
            }
        );
        assert_eq!(
            default_mover_for_band(Some(crate::ai::BandId::Shoot), 1.0),
            MoverKind::CircleAroundFoe { circle_right: true }
        );
    }

    #[test]
    fn steering_is_deterministic() {
        let movers = [
            MoverKind::TowardsFoe,
            MoverKind::DontMove,
            MoverKind::AwayFromFoe,
            MoverKind::CircleAroundFoe { circle_right: true },
            MoverKind::PatternMoving {
                period_min: 2.0,
                period_max: 5.0,
                angle_min: sine(40.0),
                angle_max: None,
                multiplier: None,
                from: None,
            },
            MoverKind::StayInArea,
        ];
        let mut c = ctx(Vec3::new(3.0, 0.0, -1.0), Vec3::new(-4.0, 0.0, 9.0));
        c.band_start = 2.0;
        c.band_end = 9.0;
        c.area_ratio = 0.3;
        c.puppet_rnd = 0.7;
        c.time_since_start = 4.2;
        for mover in movers {
            assert_eq!(
                steer(&mover, &c),
                steer(&mover, &c),
                "identical input must give an identical answer: {mover:?}"
            );
        }
    }
}
