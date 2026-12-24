//! Tactics and the movers they hold (roadmap T09-046): a tactic ties one mover to a path marker
//! for a puppet, and the mover walks the puppet along markers, towards its foe in a diamond, round
//! it in a swing, or like a band mover does.
//!
//! Specs: `docs/re/behavior-marker-movers.md` (the three marker movers, every rule below),
//! `behavior-mover-steering.md` sections 6 and 7 (the diamond and the "Mellon" movers),
//! `brain-movement.md` 3.3 and 4.2 (how the brain takes a tactic and ends it),
//! `behavior-mover-classes.md` section 5 (the tactic's members). **Read in the decompiled game
//! code**: the marker movers' `MoveCharacter`, `FirstTimeExecuted`, `OnGoalPointReached`,
//! `ReachMarker`, `ContinueMarkersReaching`, `ChangeMovingDirection`, `CacheBestMarker`,
//! `SendCharacterAlongBestPath` and the diamond's `MoveCharacter`; they agree with the specs on
//! every rule used.
//!
//! ## What is here
//!
//! * [`TacticDef`] and [`MoverSpec`]: what the world stores (`STacticEntity` and its mover
//!   object), read from records ([`TacticDef::from_record`], [`MoverSpec::from_record`]).
//! * [`TacticRun`]: the run-time copy the brain makes when it takes a tactic (`SetCurrentMover`
//!   copies the stored mover, so its run-time members start over). [`TacticRun::step`] is the
//!   mover's `MoveCharacter` and [`TacticRun::on_goal_point_reached`] its `OnGoalPointReached`;
//!   both answer what the puppet is to do next ([`Order`]), the macro events they send, and
//!   whether the mover ends ([`MoverResult`]).
//!
//! The movers the band lists use (towards, away from, around the foe, a pattern, staying in an
//! area, standing still) keep their own steering in [`crate::movers`]: a tactic that holds one of
//! them is a [`TacticMoverKind::Steer`] run that [`crate::movers::steer`] steers; a tactic's circle
//! and stay-in-area movers read their **own** inner and outer ranges instead of the band's
//! (`behavior-mover-steering.md` sections 3 and 4).
//!
//! ## Labelled stand-ins
//!
//! * **Random numbers** come from [`MoverRng`], a stream of the puppet's own key, not the engine's
//!   global generator, so a replay draws the same numbers.
//! * **`CMCAirAttack`** (one tactic in the data, T09-121) flies [`crate::air_pass`]'s passes at
//!   its foe's height (it stores no altitude graph); a puppet that does not fly walks at him.
//! * **The marker's position** is its primitive's, not read from the 51 markers whose primitive
//!   is elsewhere ([`crate::markers`]).
//! * **"The puppet reached its goal point"** is the caller's report ([`GOAL_REACHED_RADIUS`]);
//!   the puppet's own movement step is T01-141.

use ss2_core::math::Vec3;
use ss2_sim::EntityId;
use ss2_sim::record::{MemberKey, Record, RecordValue};

use crate::ai::CircleClock;
use crate::goal_point::RunThrough;
use crate::markers::Markers;
use crate::movers::{MoverKind, WeaveGraph};

/// How near, horizontally, a puppet has to be to a goal point to have reached it (module docs).
/// The engine's step lands exactly on a goal it is a step away from.
pub const GOAL_REACHED_RADIUS: f32 = 0.005;

/// `-100.0` seconds: the "long ago" the marker movers start their clocks at.
const LONG_AGO: f32 = -100.0;

// ---- random numbers --------------------------------------------------------------------------

/// A puppet's own stream of uniform numbers in `[0, 1)` for its movers (module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MoverRng {
    key: u64,
    drawn: u64,
}

impl MoverRng {
    /// A stream for the puppet whose key is `key`.
    #[must_use]
    pub fn new(key: u64) -> Self {
        Self { key, drawn: 0 }
    }

    /// The next number, in `[0, 1)`.
    pub fn next_unit(&mut self) -> f32 {
        self.drawn += 1;
        let bits = crate::ai_budget::mix(self.key ^ self.drawn.wrapping_mul(0xA24B_AED4_963E_E407));
        (bits >> 40) as f32 / (1_u64 << 24) as f32
    }
}

// ---- what the world stores ------------------------------------------------------------------

/// `InitialMarkersDirection`: `IMD_FORWARD` 0, `IMD_BACKWARD` 1, `IMD_RANDOM` 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InitialDirection {
    /// Towards the next marker.
    Forward,
    /// Towards the back marker.
    Backward,
    /// A coin.
    Random,
}

/// `BehaviorOnLastMarker`: 0 go back, 1 stop using the tactic, 2 stay forever, 3 disappear, 4 die.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OnLastMarker {
    /// `BOLM_GO_BACK`: turn round.
    GoBack,
    /// `BOLM_DESTROY_MOVER`: the mover ends (and the tactic with it).
    StopUsingTactic,
    /// `BOLM_STAY_FOREVER`.
    StayForever,
    /// `BOLM_DISAPPEAR`.
    Disappear,
    /// `BOLM_DIE`.
    Die,
}

/// The patrol mover's members (`CMCMarkersMovingOrdered`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OrderedParams {
    /// `mm_imdInitMarkersDir`.
    pub initial: InitialDirection,
    /// `mm_fChangeDirectionPeriod`: above 0 turns the puppet round that often.
    pub change_period: f32,
    /// `mm_fWaitOnMarkerMin`.
    pub wait_min: f32,
    /// `mm_fWaitOnMarkerMax`.
    pub wait_max: f32,
    /// `mm_bolmBehaviorOnLastMarker`.
    pub on_last: OnLastMarker,
}

/// The closest-to-foe mover's members (`CMCMarkersMovingClosestToFoe`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClosestParams {
    /// `mmctf_bTestLOS`: only a marker that sees the foe is a candidate.
    pub test_los: bool,
    /// `mmctf_bMustFollowPath`: walk marker by marker along the chain.
    pub must_follow: bool,
    /// `mmctf_fBestMarkerCheckPeriod`.
    pub check_period: f32,
}

/// The diamond mover's members (`CMCDiamond`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiamondParams {
    /// `mc_amdAllovedMovingDirections`: 0 left, 1 right, 2 both.
    pub allowed: u32,
    /// `mc_fMinOffset`.
    pub min_offset: f32,
    /// `mc_fMaxOffset`.
    pub max_offset: f32,
    /// `mc_fRandomOffset`.
    pub random_offset: f32,
    /// `mc_fRandomizeOffsetPeriod`.
    pub randomize_period: f32,
    /// `mc_fDispersionDistance`.
    pub dispersion: f32,
    /// `mc_fFocusingDistance`.
    pub focusing: f32,
}

/// The "Mellon" mover's members (`CMCMellon`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MellonParams {
    /// `mc_amdAllovedMovingDirections`.
    pub allowed: u32,
    /// `mc_fMinAngle`, degrees.
    pub min_angle: f32,
    /// `mc_fMaxAngle`, degrees.
    pub max_angle: f32,
    /// `mc_bFadeOutOnTimer`.
    pub fade_on_timer: bool,
    /// `mc_bFadeOutOnDistance`.
    pub fade_on_distance: bool,
}

/// A steering mover of the band lists, held by a tactic.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SteerSpec {
    /// The mover.
    pub mover: MoverKind,
    /// Its own inner and outer range (a circle's or a stay-in-area's): used **instead of** the
    /// band's.
    pub ranges: Option<(f32, f32)>,
    /// `CMCAirAttack`: its altitude factor, freeze distance and fly-away limit
    /// ([`crate::air_pass::AirPass::flat`]).
    #[serde(default)]
    pub air: Option<(f32, f32, f32)>,
    /// `CMCCircleAroundFoe`: the minimum and maximum time between two turns
    /// (`en_fChangeDirectionTimeMin`/`Max`); a time of 0 means it never turns round.
    #[serde(default)]
    pub circle_flip: Option<(f32, f32)>,
    /// `CMCCircleAroundFoe`: `ICD_RANDOM`, the way round is drawn at the mover's first step.
    #[serde(default)]
    pub random_direction: bool,
}

/// Which mover a tactic holds.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TacticMoverKind {
    /// `CMCMarkersMovingOrdered`.
    Ordered(OrderedParams),
    /// `CMCMarkersMovingRandom`: `(wait_min, wait_max)`.
    Random(f32, f32),
    /// `CMCMarkersMovingClosestToFoe`.
    ClosestToFoe(ClosestParams),
    /// `CMCDiamond`.
    Diamond(DiamondParams),
    /// `CMCMellon`.
    Mellon(MellonParams),
    /// One of the band lists' movers.
    Steer(SteerSpec),
}

/// A tactic's mover with the members every mover has.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MoverSpec {
    /// Which mover and its own members.
    pub kind: TacticMoverKind,
    /// `mc_fSpeedMultiplier`.
    pub speed_multiplier: f32,
    /// `mc_bLookAtFoe`.
    pub look_at_foe: bool,
}

fn find<'a>(record: &'a Record, owner: &str, name: &str) -> Option<&'a RecordValue> {
    record.find(&MemberKey::named(owner, name))
}

fn float(record: &Record, owner: &str, name: &str, default: f32) -> f32 {
    match find(record, owner, name) {
        Some(RecordValue::Float(v)) => *v as f32,
        Some(RecordValue::Int(v)) => *v as f32,
        _ => default,
    }
}

/// The graph the pattern mover `record` names in its member `name`, among the objects `graphs`
/// (T09-832).
fn weave_graph(
    record: &Record,
    name: &str,
    graphs: &std::collections::BTreeMap<u32, Record>,
) -> Option<WeaveGraph> {
    let RecordValue::Ref(Some(id)) = find(record, "CMCPatternMoving", name)? else {
        return None;
    };
    let graph = graphs.get(id)?;
    let class = graph.class.as_str();
    let inside = |value: &RecordValue, name: &str| match value {
        RecordValue::Struct(members) => members
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.value.clone()),
        _ => None,
    };
    let number = |value: Option<RecordValue>| match value {
        Some(RecordValue::Float(v)) => Some(v as f32),
        Some(RecordValue::Int(v)) => Some(v as f32),
        _ => None,
    };
    let point = |value: &RecordValue| {
        let at = inside(value, "3")?;
        Some((number(inside(&at, "1"))?, number(inside(&at, "2"))?))
    };
    let (list, x_scale) = match class {
        "CLinearGraph" => (
            find(graph, class, "2"),
            float(graph, class, "1", 1.0),
        ),
        _ => (find(graph, class, "1"), 1.0),
    };
    let points: Vec<(f32, f32)> = match list? {
        RecordValue::List(list) => list.iter().filter_map(point).collect(),
        one => point(one).into_iter().collect(),
    };
    WeaveGraph::new(class, &points, x_scale, float(graph, "CGraph", "7", 1.0))
}

fn int(record: &Record, owner: &str, name: &str, default: i64) -> i64 {
    match find(record, owner, name) {
        Some(RecordValue::Int(v)) => *v,
        Some(RecordValue::Float(v)) => *v as i64,
        _ => default,
    }
}

fn flag(record: &Record, owner: &str, name: &str) -> bool {
    int(record, owner, name, 0) != 0
}

impl MoverSpec {
    /// Read a mover object (`ss2_sim::wld_records::mover_objects`) as a tactic's mover. `graphs`
    /// are the objects of the same file that members point at (a pattern mover's sine graph).
    /// `None` for a class this crate does not know.
    #[must_use]
    pub fn from_record(
        record: &Record,
        graphs: &std::collections::BTreeMap<u32, Record>,
    ) -> Option<Self> {
        let class = record.class.as_str();
        let own = |name: &str, default: f32| float(record, class, name, default);
        let kind = match class {
            "CMCMarkersMovingOrdered" => TacticMoverKind::Ordered(OrderedParams {
                initial: match int(record, class, "mm_imdInitMarkersDir", 0) {
                    1 => InitialDirection::Backward,
                    2 => InitialDirection::Random,
                    _ => InitialDirection::Forward,
                },
                change_period: own("mm_fChangeDirectionPeriod", -1.0),
                wait_min: own("mm_fWaitOnMarkerMin", 0.0),
                wait_max: own("mm_fWaitOnMarkerMax", 0.0),
                on_last: match int(record, class, "mm_bolmBehaviorOnLastMarker", 2) {
                    0 => OnLastMarker::GoBack,
                    1 => OnLastMarker::StopUsingTactic,
                    3 => OnLastMarker::Disappear,
                    4 => OnLastMarker::Die,
                    _ => OnLastMarker::StayForever,
                },
            }),
            "CMCMarkersMovingRandom" => TacticMoverKind::Random(
                own("mmr_fWaitOnMarkerMin", 1.0),
                own("mmr_fWaitOnMarkerMax", 2.0),
            ),
            "CMCMarkersMovingClosestToFoe" => TacticMoverKind::ClosestToFoe(ClosestParams {
                test_los: flag(record, class, "mmctf_bTestLOS"),
                must_follow: flag(record, class, "mmctf_bMustFollowPath"),
                check_period: own("mmctf_fBestMarkerCheckPeriod", 2.0),
            }),
            "CMCDiamond" => TacticMoverKind::Diamond(DiamondParams {
                allowed: int(record, class, "mc_amdAllovedMovingDirections", 2) as u32,
                min_offset: own("mc_fMinOffset", 0.0),
                max_offset: own("mc_fMaxOffset", 0.0),
                random_offset: own("mc_fRandomOffset", 0.0),
                randomize_period: own("mc_fRandomizeOffsetPeriod", -1.0),
                dispersion: own("mc_fDispersionDistance", 0.0),
                focusing: own("mc_fFocusingDistance", 0.0),
            }),
            "CMCMellon" => TacticMoverKind::Mellon(MellonParams {
                allowed: int(record, class, "mc_amdAllovedMovingDirections", 2) as u32,
                min_angle: own("mc_fMinAngle", 0.0),
                max_angle: own("mc_fMaxAngle", 0.0),
                fade_on_timer: flag(record, class, "mc_bFadeOutOnTimer"),
                fade_on_distance: flag(record, class, "mc_bFadeOutOnDistance"),
            }),
            "CMCTowardsFoe" | "CMCAirAttack" | "SMoveCharacter" => {
                TacticMoverKind::Steer(SteerSpec {
                    mover: MoverKind::TowardsFoe,
                    ranges: None,
                    air: (class == "CMCAirAttack").then(|| {
                        (
                            own("mc_fAltitudeCorrectingFactor", 0.5),
                            own("mc_fFreezeDirectionDistance", 20.0),
                            own("mc_fMaxFlyAwayDistanceDistance", -1.0),
                        )
                    }),
                    circle_flip: None,
                    random_direction: false,
                })
            }
            "CMCDontMove" | "CMCDummy" => TacticMoverKind::Steer(SteerSpec {
                mover: MoverKind::DontMove,
                ranges: None,
                air: None,
                circle_flip: None,
                random_direction: false,
            }),
            "CMCAwayFromFoe" => TacticMoverKind::Steer(SteerSpec {
                mover: MoverKind::AwayFromFoe,
                ranges: None,
                air: None,
                circle_flip: None,
                random_direction: false,
            }),
            "CMCCircleAroundFoe" => {
                // `ICD_RANDOM` 0 draws; `ICD_LEFT` 1 and `ICD_RIGHT` 2 are fixed; the unaltered 3
                // keeps the constructor's right.
                let direction = int(record, class, "en_icdInitialDirection", 0);
                TacticMoverKind::Steer(SteerSpec {
                    mover: MoverKind::CircleAroundFoe {
                        circle_right: direction >= 2,
                    },
                    ranges: Some((own("mc_fInnerRange", 8.0), own("mc_fOuterRange", 16.0))),
                    air: None,
                    circle_flip: Some((
                        own("en_fChangeDirectionTimeMin", 0.0),
                        own("en_fChangeDirectionTimeMax", 0.0),
                    )),
                    random_direction: direction == 0,
                })
            }
            "CMCStayInArea" => TacticMoverKind::Steer(SteerSpec {
                mover: MoverKind::StayInArea,
                ranges: Some((own("mc_fInnerRange", 8.0), own("mc_fOuterRange", 16.0))),
                air: None,
                circle_flip: None,
                random_direction: false,
            }),
            "CMCPatternMoving" => {
                TacticMoverKind::Steer(SteerSpec {
                    mover: MoverKind::PatternMoving {
                        period_min: own("pm_fPatternPeriod", 5.0),
                        period_max: own("pm_fPatternPeriodMax", 5.0),
                        angle_min: weave_graph(record, "pm_pgrHAngleMin", graphs),
                        angle_max: weave_graph(record, "pm_pgrHAngleMax", graphs),
                        multiplier: weave_graph(record, "pm_pgrPatternMultiplier", graphs),
                        from: None,
                    },
                    ranges: None,
                    air: None,
                    circle_flip: None,
                    random_direction: false,
                })
            }
            _ => return None,
        };
        Some(Self {
            kind,
            speed_multiplier: float(record, "SMoveCharacter", "mc_fSpeedMultiplier", 1.0),
            look_at_foe: flag(record, "SMoveCharacter", "mc_bLookAtFoe"),
        })
    }

    /// `CanOperateWithoutTargetEntity`: the three marker movers (`brain-movement.md` 4.1).
    #[must_use]
    pub fn can_operate_without_foe(&self) -> bool {
        matches!(
            self.kind,
            TacticMoverKind::Ordered(_)
                | TacticMoverKind::Random(..)
                | TacticMoverKind::ClosestToFoe(_)
        )
    }

    /// `UsesNavigation` for the base mover's request for navigation: not the movers that run
    /// without a foe (the request needs a foe) and not `CMCDontMove`.
    #[must_use]
    pub fn uses_navigation(&self) -> bool {
        match self.kind {
            TacticMoverKind::Steer(s) => s.mover != MoverKind::DontMove,
            TacticMoverKind::Diamond(_) | TacticMoverKind::Mellon(_) => true,
            _ => false,
        }
    }
}

/// What the world stores of a tactic (`STacticEntity`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TacticDef {
    /// The mover (`en_hmcCharacterMover`; null in 3 of 993 tactics).
    pub mover: Option<MoverSpec>,
    /// `en_fAutoOffTime`: the tactic ends after this many seconds; -1 never.
    pub auto_off_time: f32,
    /// `en_fAutoOffDistance`: the tactic ends when the foe is nearer; -1 never.
    pub auto_off_distance: f32,
    /// `en_bStopTacticWhenHasFoe`.
    pub stop_when_has_foe: bool,
    /// `en_henNextTactic`: the tactic that follows when this one ends.
    pub next: Option<EntityId>,
    /// `en_henTacticMarker`: where the tactic starts.
    pub marker: Option<EntityId>,
}

impl TacticDef {
    /// Read a tactic record. `entity_of` resolves a record id (what the references hold) to the
    /// spawned entity; `movers` and `graphs` are the file's mover and graph objects.
    #[must_use]
    pub fn from_record(
        record: &Record,
        entity_of: &dyn Fn(u32) -> Option<EntityId>,
        movers: &std::collections::BTreeMap<u32, Record>,
    ) -> Self {
        let reference = |name: &str| match find(record, "STacticEntity", name) {
            Some(RecordValue::Ref(Some(id))) => Some(*id),
            _ => None,
        };
        let mover = reference("en_hmcCharacterMover")
            .and_then(|id| movers.get(&id))
            .and_then(|object| MoverSpec::from_record(object, movers));
        Self {
            mover,
            auto_off_time: float(record, "STacticEntity", "en_fAutoOffTime", -1.0),
            auto_off_distance: float(record, "STacticEntity", "en_fAutoOffDistance", -1.0),
            stop_when_has_foe: flag(record, "STacticEntity", "en_bStopTacticWhenHasFoe"),
            next: reference("en_henNextTactic").and_then(entity_of),
            marker: reference("en_henTacticMarker").and_then(entity_of),
        }
    }
}

// ---- running a mover -------------------------------------------------------------------------

/// What the puppet is told to do (`ValidateAndSetGoalPoint`, `StopMoving`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Order {
    /// `StopMoving`.
    Stop,
    /// A goal point; `pass_through` makes it a run-through point the puppet does not stop at.
    Goto {
        /// Where to.
        point: Vec3,
        /// `SetRunTroughPoint` rather than `SetGoalPoint`.
        pass_through: bool,
    },
}

/// `CharacterMoverResult` as far as a tactic mover answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoverResult {
    /// `CMR_OK`.
    Ok,
    /// `CMR_REPLACE_ME`: the mover is done and the brain deletes it (`TacticEnded`).
    ReplaceMe,
}

/// What a patrol does to the puppet itself at its last marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PuppetCommand {
    /// `BOLM_DISAPPEAR`: `DoDisappear`.
    Disappear,
    /// `BOLM_DIE`: lethal damage.
    Die,
}

/// The puppet's marker members a patrol mover reads and writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PuppetMarkers {
    /// `en_henCurrentPathMarker`.
    pub current: Option<EntityId>,
    /// `en_henLastReachedMarker`.
    pub last_reached: Option<EntityId>,
}

/// What a mover reads of the world and the puppet this call.
pub struct MoverEnv<'a> {
    /// The level's markers.
    pub markers: &'a Markers,
    /// The AI clock.
    pub now: f32,
    /// The puppet's own position.
    pub position: Vec3,
    /// The destination point (the foe's live position when seen on the last test, else the last
    /// seen one); `None` without a foe.
    pub destination: Option<Vec3>,
    /// The brain has a foe.
    pub has_foe: bool,
    /// The brain's horizontal distance to the foe, `None` without one.
    pub horizontal_distance: Option<f32>,
    /// The puppet's nominal speed with its multipliers, metres per second (`v`).
    pub speed: f32,
    /// The move period (`T`), seconds.
    pub period: f32,
    /// The puppet's own `en_fRnd`.
    pub puppet_rnd: f32,
    /// Whether nothing blocks a line from a point to a point (the closest-to-foe mover's line
    /// of sight test from a marker to the foe).
    pub line_clear: &'a dyn Fn(Vec3, Vec3) -> bool,
}

/// What the mover wants the caller to do with the puppet this tick.
#[derive(Clone, Debug, PartialEq)]
pub enum Steer {
    /// Walk as [`TacticRun::order`] says.
    Goal,
    /// Run this band-list mover (with its own ranges when it has them).
    Mover(SteerSpec),
}

/// One call's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct MoverOut {
    /// Whether the mover goes on.
    pub result: MoverResult,
    /// How the puppet moves.
    pub steer: Steer,
    /// A command for the puppet itself.
    pub command: Option<PuppetCommand>,
    /// The macro events the call sent to the puppet (`TacticMarkerReached`,
    /// `LastTacticMarkerReached`), in order.
    pub events: Vec<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct OrderedState {
    params: OrderedParams,
    toward_next: bool,
    last_direction_change: f32,
    marker_reached_at: f32,
    marker_reached: bool,
    last_marker_reached: bool,
    wait: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct RandomState {
    wait_min: f32,
    wait_max: f32,
    marker_reached_at: f32,
    marker_reached: bool,
    wait: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct ClosestState {
    params: ClosestParams,
    last_check: f32,
    best: Option<EntityId>,
    last_reached: Option<EntityId>,
    moving_forward: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct DiamondState {
    params: DiamondParams,
    offset_rnd: f32,
    last_randomization: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum RunState {
    Ordered(OrderedState),
    Random(RandomState),
    Closest(ClosestState),
    Diamond(DiamondState),
    Mellon(MellonParams),
    Steer(SteerSpec),
}

/// A tactic's mover as the brain runs it: the copy made when the tactic is taken (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TacticRun {
    spec: MoverSpec,
    auto_off_time: f32,
    auto_off_distance: f32,
    stop_when_has_foe: bool,
    state: RunState,
    first_time: bool,
    started: f32,
    start_position: Vec3,
    /// `mc_fRnd`.
    rnd: f32,
    order: Order,
    /// The goal point the puppet last reached: it is not reported twice.
    last_reached_point: Option<Vec3>,
    /// The goal point it runs through, from where it was given (T09-133).
    #[serde(default)]
    run_through: Option<RunThrough>,
    /// The size class's step for a point run through, metres ([`RunThrough::look`]).
    #[serde(default)]
    pub pass_reach: f32,
    /// The goal point of [`Self::order`] was reported reached.
    reported: bool,
    /// The puppet started to brake for the goal it stops at (T09-127).
    #[serde(default)]
    braking: bool,
    /// A circling mover's own turning clock.
    #[serde(default)]
    circle: CircleClock,
}

impl TacticRun {
    /// The copy of `def`'s mover the brain makes when it takes the tactic (`SetCurrentMover`,
    /// `brain-movement.md` 3.3): the tactic's own auto-off values replace the mover's.
    #[must_use]
    pub fn new(def: &TacticDef, spec: MoverSpec, now: f32, position: Vec3) -> Self {
        let state = match spec.kind {
            TacticMoverKind::Ordered(params) => RunState::Ordered(OrderedState {
                params,
                toward_next: true,
                last_direction_change: now,
                marker_reached_at: LONG_AGO,
                marker_reached: false,
                last_marker_reached: false,
                wait: 0.0,
            }),
            TacticMoverKind::Random(wait_min, wait_max) => RunState::Random(RandomState {
                wait_min,
                wait_max,
                marker_reached_at: LONG_AGO,
                marker_reached: false,
                wait: 0.0,
            }),
            TacticMoverKind::ClosestToFoe(params) => RunState::Closest(ClosestState {
                params,
                last_check: LONG_AGO,
                best: None,
                last_reached: None,
                moving_forward: false,
            }),
            TacticMoverKind::Diamond(params) => RunState::Diamond(DiamondState {
                params,
                offset_rnd: 0.0,
                last_randomization: LONG_AGO,
            }),
            TacticMoverKind::Mellon(params) => RunState::Mellon(params),
            TacticMoverKind::Steer(s) => RunState::Steer(s),
        };
        Self {
            spec,
            auto_off_time: def.auto_off_time,
            auto_off_distance: def.auto_off_distance,
            stop_when_has_foe: def.stop_when_has_foe,
            state,
            first_time: true,
            started: now,
            start_position: position,
            rnd: 0.0,
            order: Order::Stop,
            last_reached_point: None,
            run_through: None,
            pass_reach: 0.0,
            reported: false,
            braking: false,
            circle: CircleClock::default(),
        }
    }

    /// `mc_fSpeedMultiplier`.
    #[must_use]
    pub fn speed_multiplier(&self) -> f32 {
        self.spec.speed_multiplier
    }

    /// `mc_bLookAtFoe`.
    #[must_use]
    pub fn look_at_foe(&self) -> bool {
        self.spec.look_at_foe
    }

    /// The mover's spec.
    #[must_use]
    pub fn spec(&self) -> &MoverSpec {
        &self.spec
    }

    /// What the puppet was last told to do.
    #[must_use]
    pub fn order(&self) -> Order {
        self.order
    }

    /// Whether `position` is on the goal point of the current order, or past it when the puppet runs
    /// through it ([`crate::goal_point`]; asked once a tick), and that arrival has not been
    /// reported yet (the puppet's report that it reached its goal, module docs). Marks it
    /// reported. The original's movement step measures the way to the goal without its height
    /// unless the puppet moves in three dimensions (`MovingIn3DArea`: a legged puppet that flies
    /// or swims): a walker reaches a marker in the air standing under it, a flier only on it
    /// (`in_3d`, T09-268). A walker that stops at its goal and is held back within its braking
    /// distance has arrived too, as a patrol's has ([`crate::patrol::PatrolState::held_short`]):
    /// `speed` and `deceleration` are its own.
    pub fn take_arrival(
        &mut self,
        position: Vec3,
        in_3d: bool,
        (speed, deceleration): (f32, f32),
    ) -> bool {
        let Order::Goto {
            point,
            pass_through,
        } = self.order
        else {
            return false;
        };
        let passed = pass_through
            && RunThrough::look(
                &mut self.run_through,
                point,
                position,
                in_3d,
                self.pass_reach,
            );
        let (dx, dz) = (position.x - point.x, position.z - point.z);
        let dy = if in_3d { position.y - point.y } else { 0.0 };
        let on_it = dx.hypot(dz).hypot(dy) <= GOAL_REACHED_RADIUS;
        let held = !pass_through
            && !in_3d
            && crate::patrol::brake_to_stop(&mut self.braking, dx.hypot(dz), speed, deceleration);
        if !(passed || on_it || held) || self.reported {
            return false;
        }
        // Standing on the point the puppet last reached already is "already there": no report
        // (`behavior-marker-movers.md` 5.3).
        if self
            .last_reached_point
            .is_some_and(|p| p.distance(point) <= 0.01)
        {
            self.reported = true;
            return false;
        }
        self.reported = true;
        self.last_reached_point = Some(point);
        true
    }

    /// Whether the current order is the goal point the puppet last reached and it stands within
    /// half of `speed` metres of it: the puppet takes such a goal as "already there" and stops
    /// (`GoalPointCommonReset`), so one that ran through a marker it then waits on does not walk
    /// back onto it. The way is measured over the ground (**stand-in** for a flier).
    #[must_use]
    pub fn already_there(&self, position: Vec3, speed: f32) -> bool {
        let Order::Goto { point, .. } = self.order else {
            return false;
        };
        self.last_reached_point
            .is_some_and(|p| p.distance(point) <= 0.01)
            && (position.x - point.x).hypot(position.z - point.z) < 0.5 * speed
    }

    fn issue(&mut self, order: Order) {
        // A different goal point has not been reached yet.
        match (self.order, order) {
            (Order::Goto { point: a, .. }, Order::Goto { point: b, .. })
                if a.distance(b) <= 1e-4 => {}
            _ => {
                self.reported = false;
                self.braking = false;
                self.run_through = None;
            }
        }
        self.order = order;
    }

    /// `ReachMarker`'s goal for the markers' movers.
    fn goto(&mut self, point: Vec3, pass_through: bool) {
        self.issue(Order::Goto {
            point,
            pass_through,
        });
    }

    // ---- the movers ------------------------------------------------------------------------

    /// `MoveCharacter`: the base mover's steps, then the mover's own (`behavior-mover-steering.md`
    /// 1.2). `puppet` is the puppet's marker members.
    pub fn step(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
    ) -> MoverOut {
        let mut out = MoverOut {
            result: MoverResult::Ok,
            steer: Steer::Goal,
            command: None,
            events: Vec::new(),
        };
        if self.first_time {
            self.first_time = false;
            self.rnd = rng.next_unit();
            self.started = env.now;
            self.start_position = env.position;
            self.first_time_executed(env, puppet, rng);
        }
        // Base steps 4 and 5: the tactic's auto-off time, stop-when-foe and auto-off distance.
        if self.auto_off_time != -1.0 && self.started + self.auto_off_time <= env.now {
            out.result = MoverResult::ReplaceMe;
            return out;
        }
        if env.has_foe {
            if self.stop_when_has_foe {
                out.result = MoverResult::ReplaceMe;
                return out;
            }
            if self.auto_off_distance != -1.0
                && env
                    .horizontal_distance
                    .is_some_and(|d| d < self.auto_off_distance)
            {
                out.result = MoverResult::ReplaceMe;
                return out;
            }
        }
        match self.state {
            RunState::Ordered(_) => self.ordered_step(env, puppet, &mut out),
            RunState::Random(_) => self.random_step(env, puppet, rng, &mut out),
            RunState::Closest(_) => self.closest_step(env, puppet, &mut out),
            RunState::Diamond(_) => self.diamond_step(env, rng),
            RunState::Mellon(params) => self.mellon_step(params, env),
            RunState::Steer(mut spec) => {
                if let MoverKind::CircleAroundFoe { circle_right } = &mut spec.mover {
                    self.circle.tick(
                        circle_right,
                        self.started,
                        spec.circle_flip,
                        env.now,
                        &mut || rng.next_unit(),
                    );
                    self.state = RunState::Steer(spec);
                }
                // T09-832: a tactic's weave shrinks with the way left from where it started.
                if let MoverKind::PatternMoving { from, .. } = &mut spec.mover {
                    *from = Some(self.start_position);
                }
                out.steer = Steer::Mover(spec);
            }
        }
        out
    }

    fn first_time_executed(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
    ) {
        match self.state {
            RunState::Ordered(mut s) => {
                s.last_direction_change = env.now;
                s.marker_reached_at = LONG_AGO;
                s.toward_next = match s.params.initial {
                    InitialDirection::Forward => true,
                    InitialDirection::Backward => false,
                    InitialDirection::Random => rng.next_unit() > 0.5,
                };
                self.state = RunState::Ordered(s);
                if let Some(m) = puppet.current {
                    self.ordered_reach_marker(m, env, puppet);
                }
            }
            RunState::Random(mut s) => {
                s.marker_reached_at = LONG_AGO;
                s.marker_reached = false;
                self.state = RunState::Random(s);
            }
            RunState::Closest(mut s) => {
                s.last_check = LONG_AGO;
                self.state = RunState::Closest(s);
                if s.params.must_follow {
                    self.closest_send_along_best_path(env, puppet);
                }
            }
            RunState::Steer(mut spec) => {
                if spec.random_direction
                    && let MoverKind::CircleAroundFoe { circle_right } = &mut spec.mover
                {
                    *circle_right = rng.next_unit() > 0.5;
                    self.state = RunState::Steer(spec);
                }
            }
            _ => {}
        }
    }

    /// `OnWallHit`: a wall stopped the puppet; a circling mover turns round
    /// ([`CircleClock::wall_hit`]), any other takes no notice.
    pub fn on_wall_hit(&mut self, now: f32) {
        if let RunState::Steer(mut spec) = self.state
            && let MoverKind::CircleAroundFoe { circle_right } = &mut spec.mover
        {
            self.circle.wall_hit(circle_right, now);
            self.state = RunState::Steer(spec);
        }
    }

    /// Whether the running mover circles the foe.
    #[must_use]
    pub fn circles(&self) -> bool {
        matches!(self.state, RunState::Steer(spec) if matches!(spec.mover, MoverKind::CircleAroundFoe { .. }))
    }

    /// `OnGoalPointReached`: the puppet reached the goal point the mover last gave it. Returns
    /// the macro events and a command, like [`Self::step`].
    pub fn on_goal_point_reached(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
    ) -> MoverOut {
        let mut out = MoverOut {
            result: MoverResult::Ok,
            steer: Steer::Goal,
            command: None,
            events: Vec::new(),
        };
        match self.state {
            RunState::Ordered(_) => self.ordered_goal_reached(env, puppet, rng, &mut out),
            RunState::Random(_) => self.random_goal_reached(env, puppet, rng),
            RunState::Closest(mut s) => {
                s.last_reached = puppet.current;
                self.state = RunState::Closest(s);
                if s.params.must_follow {
                    self.closest_send_along_best_path(env, puppet);
                }
            }
            _ => {}
        }
        out
    }

    // ---- CMCMarkersMovingOrdered -------------------------------------------------------------

    fn ordered(&self) -> OrderedState {
        match self.state {
            RunState::Ordered(s) => s,
            _ => unreachable!("an ordered mover"),
        }
    }

    fn set_ordered(&mut self, s: OrderedState) {
        self.state = RunState::Ordered(s);
    }

    /// `IsMarkerLastInChain`: no further marker in the current direction.
    fn ordered_is_last(&self, m: EntityId, markers: &Markers) -> bool {
        if self.ordered().toward_next {
            markers.next_of(m).is_none()
        } else {
            markers.back_of(m).is_none()
        }
    }

    /// `ReachMarker`.
    fn ordered_reach_marker(
        &mut self,
        m: EntityId,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
    ) {
        let Some(position) = env.markers.position(m) else {
            return;
        };
        let last = self.ordered_is_last(m, env.markers);
        let mut s = self.ordered();
        if puppet.current != Some(m) {
            s.marker_reached = false;
            puppet.current = Some(m);
        }
        let mut pass_through = s.wait == 0.0;
        if last && s.params.on_last == OnLastMarker::StayForever {
            pass_through = false;
        }
        self.set_ordered(s);
        self.goto(position, pass_through);
    }

    /// `ChangeMovingDirection`.
    fn ordered_change_direction(&mut self, env: &MoverEnv<'_>, puppet: &mut PuppetMarkers) {
        let mut s = self.ordered();
        s.toward_next = !s.toward_next;
        s.last_direction_change = env.now;
        let toward_next = s.toward_next;
        self.set_ordered(s);
        let neighbour = puppet.current.and_then(|c| {
            if toward_next {
                env.markers.next_of(c)
            } else {
                env.markers.back_of(c)
            }
        });
        if let Some(m) = neighbour {
            self.ordered_reach_marker(m, env, puppet);
        }
    }

    /// `ContinueMarkersReaching`.
    fn ordered_continue(&mut self, env: &MoverEnv<'_>, puppet: &mut PuppetMarkers) {
        let s = self.ordered();
        let next = puppet.current.and_then(|c| {
            if s.toward_next {
                env.markers.next_of(c)
            } else {
                env.markers.back_of(c)
            }
        });
        match next {
            Some(m) => self.ordered_reach_marker(m, env, puppet),
            None if s.params.on_last == OnLastMarker::GoBack => {
                self.ordered_change_direction(env, puppet);
            }
            None => {}
        }
    }

    fn ordered_step(&mut self, env: &MoverEnv<'_>, puppet: &mut PuppetMarkers, out: &mut MoverOut) {
        let Some(current) = puppet.current else {
            out.result = MoverResult::ReplaceMe;
            return;
        };
        let s = self.ordered();
        let mut skip_to_goal = false;
        if s.last_marker_reached {
            match s.params.on_last {
                OnLastMarker::Disappear => {
                    out.command = Some(PuppetCommand::Disappear);
                    return;
                }
                OnLastMarker::Die => {
                    out.command = Some(PuppetCommand::Die);
                    return;
                }
                OnLastMarker::StopUsingTactic => {
                    out.result = MoverResult::ReplaceMe;
                    return;
                }
                OnLastMarker::StayForever => skip_to_goal = true,
                OnLastMarker::GoBack => {}
            }
        }
        if !skip_to_goal {
            if s.params.change_period > 0.0
                && env.now - s.last_direction_change >= s.params.change_period
            {
                self.ordered_change_direction(env, puppet);
            }
            let s = self.ordered();
            if s.marker_reached && s.wait > 0.0 && env.now - s.marker_reached_at >= s.wait {
                let mut s = s;
                s.wait = 0.0;
                self.set_ordered(s);
                self.ordered_continue(env, puppet);
                return;
            }
        }
        // `UpdateGoalPoint`: the goal point towards the current marker is issued again.
        self.ordered_reach_marker(puppet.current.unwrap_or(current), env, puppet);
    }

    fn ordered_goal_reached(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
        out: &mut MoverOut,
    ) {
        let mut s = self.ordered();
        if s.marker_reached {
            return;
        }
        s.marker_reached_at = env.now;
        s.marker_reached = true;
        s.wait = s.params.wait_min + (s.params.wait_max - s.params.wait_min) * rng.next_unit();
        puppet.last_reached = puppet.current;
        let last = puppet
            .current
            .is_some_and(|c| self.ordered_is_last(c, env.markers));
        if last {
            s.last_marker_reached = true;
        }
        let ending = matches!(
            s.params.on_last,
            OnLastMarker::StopUsingTactic | OnLastMarker::Disappear | OnLastMarker::Die
        );
        let wait = s.wait;
        self.set_ordered(s);
        if wait <= 0.0 {
            if !(last && ending) {
                self.ordered_continue(env, puppet);
            }
        } else {
            self.issue(Order::Stop);
        }
        out.events.push(if last {
            "LastTacticMarkerReached"
        } else {
            "TacticMarkerReached"
        });
    }

    // ---- CMCMarkersMovingRandom --------------------------------------------------------------

    fn random(&self) -> RandomState {
        match self.state {
            RunState::Random(s) => s,
            _ => unreachable!("a random mover"),
        }
    }

    fn random_reach_marker(&mut self, m: EntityId, env: &MoverEnv<'_>, puppet: &mut PuppetMarkers) {
        let Some(position) = env.markers.position(m) else {
            return;
        };
        let mut s = self.random();
        if puppet.current != Some(m) {
            s.marker_reached = false;
            puppet.current = Some(m);
        }
        let pass_through = s.wait == 0.0;
        self.state = RunState::Random(s);
        self.goto(position, pass_through);
    }

    fn random_continue(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
    ) {
        let Some(current) = puppet.current else {
            return;
        };
        let path = env.markers.single_path(current);
        let n = path.len();
        if n == 0 {
            return;
        }
        let mut k = ((rng.next_unit() * n as f32) as usize).min(n - 1);
        if k == 0 {
            k = 1 % n;
        }
        self.random_reach_marker(path[k], env, puppet);
    }

    fn random_step(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
        out: &mut MoverOut,
    ) {
        let Some(current) = puppet.current else {
            out.result = MoverResult::ReplaceMe;
            return;
        };
        let s = self.random();
        if s.marker_reached && s.wait > 0.0 && env.now - s.marker_reached_at >= s.wait {
            self.random_continue(env, puppet, rng);
        }
        self.random_reach_marker(puppet.current.unwrap_or(current), env, puppet);
    }

    fn random_goal_reached(
        &mut self,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
        rng: &mut MoverRng,
    ) {
        let mut s = self.random();
        if s.marker_reached {
            return;
        }
        s.marker_reached_at = env.now;
        s.marker_reached = true;
        s.wait = s.wait_min + (s.wait_max - s.wait_min) * rng.next_unit();
        let wait = s.wait;
        self.state = RunState::Random(s);
        if wait <= 0.0 {
            self.random_continue(env, puppet, rng);
        } else {
            self.issue(Order::Stop);
        }
    }

    // ---- CMCMarkersMovingClosestToFoe --------------------------------------------------------

    fn closest(&self) -> ClosestState {
        match self.state {
            RunState::Closest(s) => s,
            _ => unreachable!("a closest-to-foe mover"),
        }
    }

    fn closest_reach_marker(
        &mut self,
        m: Option<EntityId>,
        env: &MoverEnv<'_>,
        puppet: &mut PuppetMarkers,
    ) {
        let Some(m) = m else {
            self.issue(Order::Stop);
            return;
        };
        let Some(position) = env.markers.position(m) else {
            return;
        };
        puppet.current = Some(m);
        let pass_through = self.closest().best != Some(m);
        self.goto(position, pass_through);
    }

    /// `CacheBestMarker`.
    fn closest_cache_best(&mut self, env: &MoverEnv<'_>, puppet: &PuppetMarkers) {
        let mut s = self.closest();
        s.best = None;
        if let (Some(current), true, Some(destination)) =
            (puppet.current, env.has_foe, env.destination)
        {
            let mut array = env.markers.single_path(current);
            if s.params.test_los {
                while let Some(best) = env.markers.closest_of(destination, array.iter().copied()) {
                    let from = env.markers.position(best).unwrap_or(destination);
                    if (env.line_clear)(from, destination) {
                        s.best = Some(best);
                        break;
                    }
                    array.retain(|m| *m != best);
                }
            } else {
                s.best = env.markers.closest_of(destination, array.iter().copied());
            }
        }
        self.state = RunState::Closest(s);
    }

    /// `SendCharacterAlongBestPath`.
    fn closest_send_along_best_path(&mut self, env: &MoverEnv<'_>, puppet: &mut PuppetMarkers) {
        self.closest_cache_best(env, puppet);
        let mut s = self.closest();
        let Some(best) = s.best else {
            self.issue(Order::Stop);
            return;
        };
        let Some(current) = puppet.current else {
            return;
        };
        let path = env.markers.single_path(current);
        let Some(nearest) = env.markers.closest_of(env.position, path.iter().copied()) else {
            return;
        };
        let forward_length = env.markers.path_length(nearest, best, true);
        let backward_length = env.markers.path_length(nearest, best, false);
        s.moving_forward = if forward_length < 0.0 {
            if backward_length < 0.0 {
                // Both ways invalid: the original warns and changes nothing.
                self.state = RunState::Closest(s);
                return;
            }
            false
        } else if backward_length < 0.0 {
            true
        } else {
            forward_length < backward_length
        };
        let forward = s.moving_forward;
        let last = s.last_reached;
        self.state = RunState::Closest(s);
        if last == Some(best) {
            self.issue(Order::Stop);
        } else if last == Some(nearest) {
            let m = last.and_then(|l| {
                if forward {
                    env.markers.next_of(l)
                } else {
                    env.markers.back_of(l)
                }
            });
            self.closest_reach_marker(m, env, puppet);
        } else {
            self.closest_reach_marker(Some(nearest), env, puppet);
        }
    }

    fn closest_step(&mut self, env: &MoverEnv<'_>, puppet: &mut PuppetMarkers, out: &mut MoverOut) {
        if puppet.current.is_none() {
            out.result = MoverResult::ReplaceMe;
            return;
        }
        let s = self.closest();
        if env.now - s.last_check < s.params.check_period {
            // `UpdateGoalPoint`: with a best marker the goal is issued again.
            if s.best.is_some() {
                let current = puppet.current;
                self.closest_reach_marker(current, env, puppet);
            }
            return;
        }
        let mut s = s;
        s.last_check = env.now;
        let must_follow = s.params.must_follow;
        self.state = RunState::Closest(s);
        if must_follow {
            self.closest_send_along_best_path(env, puppet);
        } else {
            self.closest_cache_best(env, puppet);
            let best = self.closest().best;
            self.closest_reach_marker(best, env, puppet);
        }
    }

    // ---- CMCDiamond --------------------------------------------------------------------------

    fn diamond_step(&mut self, env: &MoverEnv<'_>, rng: &mut MoverRng) {
        let RunState::Diamond(mut s) = self.state else {
            unreachable!("a diamond mover");
        };
        let Some(foe) = env.destination else {
            return;
        };
        let start = self.start_position;
        let delta = foe - start;
        let length = delta.length();
        let u = if length > 1e-6 {
            delta / length
        } else {
            Vec3::ZERO
        };
        // `p = u x (0, 1, 0)`: the horizontal perpendicular.
        let p = Vec3::new(-u.z, 0.0, u.x);
        let blend = |a: f32, b: f32| a + (b - a) * env.puppet_rnd;
        let mut offset = blend(s.params.min_offset, s.params.max_offset);
        if s.params.allowed == 0 || (s.params.allowed == 2 && self.rnd > 0.5) {
            offset = -offset;
        }
        if s.params.randomize_period > 0.0 {
            if env.now - s.last_randomization >= s.params.randomize_period {
                s.last_randomization = env.now;
                s.offset_rnd = rng.next_unit() - 0.5;
            }
            offset += s.offset_rnd * s.params.random_offset;
        }
        self.state = RunState::Diamond(s);
        let covered = (env.position - start).length();
        let goal = if covered < s.params.dispersion {
            start + u * s.params.dispersion + p * offset
        } else {
            let progress = (env.position.x - start.x) * u.x + (env.position.z - start.z) * u.z;
            if progress <= length - s.params.focusing {
                let t = if covered >= length || length <= 1e-6 {
                    1.0
                } else {
                    (covered / length + 0.1).clamp(0.0, 1.0)
                };
                start + (foe - start) * t + p * offset
            } else {
                foe
            }
        };
        self.goto(goal, true);
    }

    // ---- CMCMellon ---------------------------------------------------------------------------

    fn mellon_step(&mut self, params: MellonParams, env: &MoverEnv<'_>) {
        let Some(foe) = env.destination else {
            return;
        };
        let start = self.start_position;
        let delta = foe - start;
        let length = delta.length();
        let u = if length > 1e-6 {
            delta / length
        } else {
            Vec3::ZERO
        };
        let to_foe = foe - env.position;
        let w = if to_foe.length() > 1e-6 {
            to_foe / to_foe.length()
        } else {
            Vec3::ZERO
        };
        // The base's auto-off members are the fade time and distance here.
        let mut fade_distance = 1.0;
        if params.fade_on_distance && self.auto_off_distance > 0.0 && length > 1e-6 {
            let travelled = (env.position - start).dot(u);
            fade_distance = 1.0 - ((travelled - self.auto_off_distance) / length).clamp(0.0, 1.0);
        }
        let mut fade_time = 1.0;
        if params.fade_on_timer && self.auto_off_time > 0.0 {
            fade_time = 1.0 - ((env.now - self.started) / self.auto_off_time).clamp(0.0, 1.0);
        }
        let mut angle = (params.min_angle + (params.max_angle - params.min_angle) * self.rnd)
            * fade_time
            * fade_distance;
        if params.allowed == 0 || (params.allowed == 2 && self.rnd > 0.5) {
            angle = -angle;
        }
        // A positive angle turns to the puppet's right (T01-281).
        let rotated = crate::movers::rotate_heading(w, -angle.to_radians());
        let goal = env.position + rotated * env.speed;
        self.goto(goal, true);
    }
}

#[cfg(test)]
#[path = "tactics_tests.rs"]
pub(crate) mod tests;
