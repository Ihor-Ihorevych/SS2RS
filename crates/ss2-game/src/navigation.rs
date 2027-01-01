//! The brain's navigation mover (roadmap T09-045): when the straight line to the foe is not free,
//! the puppet asks for navigation and walks a path over the level's authored nav mesh.
//!
//! Specs: `docs/re/brain-movement.md` sections 3.1 and 4.2 to 4.3 (when a navigation mover is
//! installed and what the brain does with its results), `behavior-navigation-mover.md` (the mover
//! and the path service), `behavior-mover-steering.md` section 1.2 (the base mover's request for
//! navigation). **Also read in the decompiled game code**, where the specs say "medium-low": the
//! navigation mover's `MoveCharacter`, `CachePath`, `RecheckWaypoints`, `OnGoalPointReached`, the
//! world info entity's straight-line test and the path service's own node walk
//! (`ss2_world::nav::NavGraph::can_move`). They agree with the specs on every rule used here.
//!
//! ## What "blocked" means
//!
//! Not a ray against collision geometry. The base mover asks the world info entity whether the
//! straight line from the puppet to **the foe's last seen position** is free, and the world info
//! entity asks the **nav mesh**: the segment is walked node by node over the mesh and fails where
//! it leaves the connected nodes (a gap in the mesh: a wall, a pit, a closed-off area) or crosses
//! a link whose height step is beyond the puppet's `en_fStepUpHeight`/`en_fStepDownHeight`. A
//! point with no mesh node under it counts as free (so does a puppet that stands off the mesh).
//! The test applies to every mover except `CMCDontMove`, and not to a flier, a puppet whose
//! placed record turns navigation off (`en_bDisableNavigation`) or confines it
//! (`en_fAllowedMovingRange`), or in a world without a mesh.
//!
//! ## The mover
//!
//! [`Navigator`] is the per-puppet half of that: the brain's mover reason (`MR_NAVIGATION`,
//! `MR_NAVIGATION_FAILED`) and the `CMNavigationMovingType` it installs. One call per **move
//! period** ([`move_period`]: 0.1 s beside the foe, 0.25 s at 20 m, 2 s from 100 m on), in the order
//! of the original's `MoveCharacter`:
//!
//! 1. no path: ask the path service (`find_waypoints` with the puppet's step limits) for the
//!    waypoints from the puppet to the foe; fewer than 2 (no route) is a **failure**;
//! 2. the look-ahead (`RecheckWaypoints`): from the current waypoint, test up to **6**
//!    consecutive waypoints with the straight-line test and head for the farthest accepted one;
//!    none accepted is a failure; it runs twice in the call that made the path;
//! 3. the index at the last waypoint (the foe itself) ends the mover (`CMR_REPLACE_ME`): the band's
//!    own mover is chosen again, and walks the last stretch;
//! 4. **re-plan** when the foe has moved at least 0.02 of the puppet's horizontal distance to it
//!    since the path was made and the path is older than 1.0 s;
//! 5. otherwise the puppet's goal is the current waypoint, as a run-through point.
//!
//! A **failure** leaves the puppet standing (`CMCDontMove`, `MR_NAVIGATION_FAILED`) for a random
//! **1 to 3 s**, then a new navigation mover plans again. The brain installs a navigation mover
//! at the call after the request (0.01 s; here the next tick). A pending nothing or a lost foe drops
//! the mover; whether the puppet may navigate is asked only when it begins.
//!
//! ## Deviations, each labelled
//!
//! * **A waypoint is reached** when the puppet has run through it ([`crate::goal_point`], T09-133,
//!   the original's rule, looked at every tick) or stands on it ([`GOAL_REACHED_RADIUS`]). When the
//!   look-ahead then accepts only the very next waypoint, the original gives no new goal: the next
//!   move period counts the old one as reached once more and plans again. Here the next waypoint
//!   becomes the goal at once.
//! * **Between two move periods** the puppet keeps its goal, as in the original; but a path that is
//!   gone is asked for at once, and the last waypoint hands over to the band's mover at once,
//!   where the original stands until the period ends. The period is that of the global curve; the
//!   10 behaviours with one of their own (0.1 s, one 0.01 s) are not told apart.
//! * **Path-finding is budgeted** (`crate::ai_budget::PathBudget`, T09-017b): a puppet that needs
//!   a path files a request and stands until its turn comes (the original plans at once). With
//!   the default 8 requests per tick a horde is spread over several ticks; a lone puppet waits one
//!   tick.
//! * **The failure's random time** is a draw from the puppet's own key (`crate::ai_budget::mix`),
//!   not the engine's generator, so a replay draws the same number.
//! * **The mesh is not clear of the puppet's hull** (T09-135). The authored mesh is baked from rays
//!   grown from valid spots into merged rectangles (`docs/re/help-digest.md`): a ray has no width and
//!   the mesh keeps no clearance, so 16% of the links of the 48 retail meshes have a wall, a fence, a
//!   trunk or a rock within a metre of their centre in the body's band, and most of the links that
//!   cross a wall from floor to well above a head end in a one or two square metre stub of the
//!   raster. The original's puppet is a rigid body that every solid hull stops (`crate::hull`), so it
//!   meets those walls too, and **nothing in the navigation sends it round** (T09-141, read in the
//!   decompiled game code: `SMoveCharacter::MoveCharacter`, `CMNavigationMovingType::{MoveCharacter,
//!   RecheckWaypoints, OnGoalPointReached, CachePath}`): the base mover asks for navigation only
//!   when the mesh's straight-line test refuses the line, the navigation mover plans again only
//!   when its destination moved, its look-ahead and the path service know the mesh alone (a
//!   link's step limits, no refused or closed link, no memory of one), and a waypoint is the
//!   link's own stored centre. A held puppet is left to the puppet's feelers and de-blocking
//!   ([`crate::steer`]): a random walk that may take it where its look-ahead loses the path, a
//!   1 to 3 s stand, a new plan. T09-135's stand-in that closed the crossing a held puppet stood
//!   at and planned round it is gone.
//! * **A puppet on an island of the mesh drops off it** (T09-304, a **stand-in**: the owner's
//!   decision of 2026-12-18, not the original's rule). The original leaves a puppet whose path
//!   service finds no route standing for 1 to 3 s and planning again, for ever (T09-179: the roof
//!   dog and the zombie agent of `1_5` chapter 5 never come down). Here, when the plan finds *no
//!   route* and the puppet may fall (`fall`, the allowed fall of [`NavInput`]), the failure also
//!   looks for a drop: a node of the mesh outside the puppet's own island (the nodes it reaches
//!   over the links its step limits allow, at most [`ISLAND_MAX_NODES`] of them) that lies within
//!   [`DROP_GAP_MAX`] metres beyond the island's edge, lower than the edge by no more than the
//!   allowed fall (or higher by no more than the step-up), and from which the foe can be reached.
//!   The nearest such place is the drop; the puppet walks straight at it ([`NavCommand::Goto`]
//!   instead of the failure's stand) until it is off the island, or [`DROP_TIME_LIMIT`] seconds
//!   have passed and the ordinary stand and retry take over. A puppet that may not fall, an
//!   island with no lower neighbour in reach, a failure that is not "no route", or a puppet on a
//!   big part of the mesh (the foe is merely cut off) keep the original's stand.
//! * **A puppet that lost its path takes the next one waypoint by waypoint** (T09-509, a
//!   **stand-in**, not the original's rule). The look-ahead's straight-line test is decided by a
//!   few centimetres where the line runs along a node's edge or through a stub node in a wall (the
//!   village's houses): a puppet that heads for the sixth waypoint, brushes the wall and moves 5 cm
//!   gets refused, stands 1 to 3 s, plans the same path, is accepted at its new spot, brushes the
//!   wall again, and so for ever (an enemy frozen in sight of the player). After a plan that
//!   failed while walking ([`FailureCause::LostThePath`]) the next path's look-ahead looks at the
//!   next waypoint only, so the puppet walks from link centre to link centre, each stretch inside
//!   one node. It goes back to the original's six when the mover ends (the last waypoint, the foe
//!   lost) or [`CAREFUL_WAYPOINTS`] waypoints have been reached.
//! * **A crossing that does not lift the puppet is left out of its routes** (T09-673, a
//!   **stand-in**, not the original's rule). The authored mesh has links whose two nodes lie
//!   one over the other with nothing to climb between them: in `6_4_alliance_headquarters` the
//!   spiral ramp is linked to the floor slab 1.9 m over it, a rise inside the 2 m step-up. The
//!   original has the same link and no test of it (the path service reads the two link heights
//!   only, and a goal point counts as reached when the puppet passes it on the ground plane), so
//!   its puppet walks the ramp under the slab, "arrives" at each crossing of the slab's route,
//!   comes to the end below its foe, and its next plan leads it into the same link again. Here a
//!   puppet that reaches a crossing's waypoint with its feet more than [`FALSE_LINK_RISE`] under
//!   the floor of the node the crossing enters remembers that pair of nodes for
//!   [`FALSE_LINK_MEMORY`] seconds (at most [`FALSE_LINK_MAX`] of them): its next plans and its
//!   look-ahead do not cross it, and it takes the route that goes up the ramp, if the mesh has
//!   one. A kerb or ledge cannot trigger it: a wall in the way stops the puppet short of the
//!   waypoint, so it is reached only when the puppet stands on the far side.
//! * No dynamic obstacles, closed doors or jump links: the original's navigation has none either
//!   (T07-052, T07-053; `behavior-navigation-mover.md` section 3.7).

use ss2_core::math::Vec3;
use ss2_world::nav::NavGraph;

use crate::ai::MoverReason;
use crate::ai_budget::mix;
use crate::goal_point::RunThrough;

/// `ma_fStepUpHeight2` of a puppet with no record (Kleer's own value, a labelled stand-in).
pub const DEFAULT_STEP_UP: f32 = 2.0;
/// `ma_fStepDownHeight` of a puppet with no record (Kleer's own value, a labelled stand-in).
pub const DEFAULT_STEP_DOWN: f32 = 8.0;

/// How many waypoints the look-ahead tests at a time (`RecheckWaypoints`).
pub const LOOK_AHEAD: usize = 6;
/// The re-plan trigger's share of the horizontal distance to the foe: the foe must have moved at
/// least this fraction of it (`behavior-navigation-mover.md` section 2.1 step 5).
pub const REPLAN_DISTANCE_RATIO: f32 = 0.02;
/// How old a path must be before the re-plan trigger may drop it, seconds.
pub const REPLAN_MIN_AGE: f32 = 1.0;
/// The shortest time a puppet stands after a failed plan, seconds (`1.0 + 2u`).
pub const RETRY_MIN: f32 = 1.0;
/// The random part of it, seconds.
pub const RETRY_SPAN: f32 = 2.0;
/// A puppet that has made this many paths within [`PLAN_STORM_WINDOW`] seconds is in a loop (a
/// path that keeps being dropped the moment it is walked) and fails instead of planning again.
/// Not in the original, where the move period alone bounds such a loop (labelled safety valve).
pub const PLAN_STORM_LIMIT: usize = 3;
/// The window of [`PLAN_STORM_LIMIT`], seconds.
pub const PLAN_STORM_WINDOW: f32 = 1.0;
/// The largest island, in nodes, that a puppet looks for a drop off (T09-304, module docs). A
/// bigger part of the mesh is the level itself, and a foe cut off from it is not a roof to come
/// down from.
pub const ISLAND_MAX_NODES: usize = 256;
/// How far beyond the island's edge a drop may lie, metres (T09-304).
pub const DROP_GAP_MAX: f32 = 6.0;
/// How long a puppet walks at its drop before the stand and retry take over again, seconds
/// (T09-304).
pub const DROP_TIME_LIMIT: f32 = 8.0;
/// How many of the nearest drops are tested for a way on to the foe (T09-304).
const DROP_CANDIDATES: usize = 6;
/// How far into the lower node the drop's goal lies, metres, so that the puppet is clear of the
/// edge when it arrives (T09-304).
const DROP_GOAL_INSET: f32 = 0.25;
/// How near a puppet must be to a waypoint to have reached it, metres (module docs: a stand-in
/// for the puppet's own goal-reached report). Under the 0.01 m push of a crossing's waypoint, so
/// that arriving means standing in the node beyond the link: the next look-ahead then starts from
/// there (a puppet "arriving" a quarter of a metre short, still in the first node, finds the line
/// to the waypoint after a one metre doorway refused and plans again and again).
pub const GOAL_REACHED_RADIUS: f32 = 0.005;

/// How many waypoints a puppet walks one by one after it lost its path before the look-ahead
/// takes its six again (T09-509, module docs).
pub const CAREFUL_WAYPOINTS: u32 = 4;

/// How far under the floor of the node a crossing enters a puppet may stand when it reaches the
/// crossing's waypoint before the crossing counts as one that does not lift it, metres (T09-673).
pub const FALSE_LINK_RISE: f32 = 1.0;
/// How long a puppet remembers such a crossing, seconds (T09-673).
pub const FALSE_LINK_MEMORY: f32 = 30.0;
/// How many such crossings a puppet remembers at a time (T09-673); the oldest is forgotten first.
pub const FALSE_LINK_MAX: usize = 6;

/// The retail `ggp_ghMovePeriodOverDistance`: how long the brain waits between two calls of its
/// mover, by its distance to the foe: `(metres, seconds)`, linear between.
const MOVE_PERIODS: [(f32, f32); 3] = [(0.0, 0.1), (20.0, 0.25), (100.0, 2.0)];

/// The brain's move period at `distance` metres from the foe, seconds (`GetMovePeriod`, T09-138).
#[must_use]
pub fn move_period(distance: f32) -> f32 {
    let [first, .., last] = MOVE_PERIODS;
    if distance.is_nan() || distance <= first.0 {
        return first.1;
    }
    MOVE_PERIODS
        .windows(2)
        .find(|w| distance <= w[1].0)
        .map_or(last.1, |w| {
            let share = (distance - w[0].0) / (w[1].0 - w[0].0);
            w[0].1 + share * (w[1].1 - w[0].1)
        })
}

/// [`move_period`] of a behaviour with its own graph `own` over the distance, if it has one.
#[must_use]
pub fn move_period_of(own: Option<&ss2_format_cb::Graph>, distance: f32) -> f32 {
    own.and_then(|g| g.value(distance))
        .unwrap_or_else(|| move_period(distance))
}

/// What the path service needs of the puppet: how high it steps up and how far it drops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepLimits {
    /// `en_fStepUpHeight`.
    pub up: f32,
    /// `en_fStepDownHeight`.
    pub down: f32,
}

impl Default for StepLimits {
    fn default() -> Self {
        Self {
            up: DEFAULT_STEP_UP,
            down: DEFAULT_STEP_DOWN,
        }
    }
}

/// What the puppet's placed record says of navigation (`SPuppetEntity`'s members).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct NavSettings {
    /// `en_bDisableNavigation`.
    pub disabled: bool,
    /// `en_fInstanceStepUp`: replaces the parameter file's step when not negative.
    pub instance_step_up: f32,
    /// `en_fInstanceStepDown`: the same for the drop.
    pub instance_step_down: f32,
    /// `en_fCustomFallHeightAllowed`: replaces the parameter file's allowed fall when not
    /// negative (T09-125, [`crate::ground`]).
    pub custom_fall_height: f32,
}

impl Default for NavSettings {
    fn default() -> Self {
        Self {
            disabled: false,
            instance_step_up: -1.0,
            instance_step_down: -1.0,
            custom_fall_height: -1.0,
        }
    }
}

impl NavSettings {
    /// Read the members off a placed (or template) puppet record; any that is missing keeps the
    /// default.
    #[must_use]
    pub fn from_record(record: &ss2_sim::record::Record) -> Self {
        use ss2_sim::record::{MemberKey, RecordValue};
        let find = |name: &str| record.find(&MemberKey::named("SPuppetEntity", name));
        let float = |name: &str| match find(name) {
            Some(RecordValue::Float(v)) => *v as f32,
            _ => -1.0,
        };
        Self {
            disabled: matches!(find("en_bDisableNavigation"), Some(RecordValue::Int(v)) if *v != 0),
            instance_step_up: float("en_fInstanceStepUp"),
            instance_step_down: float("en_fInstanceStepDown"),
            custom_fall_height: float("en_fCustomFallHeightAllowed"),
        }
    }

    /// The limits the path service gets: the instance override when it is not negative, else the
    /// parameter file's own step (`motion`), else the labelled defaults.
    #[must_use]
    pub fn limits(&self, motion: Option<&crate::motion::Motion>) -> StepLimits {
        let pick = |instance: f32, file: Option<f32>, default: f32| {
            if instance >= 0.0 {
                instance
            } else {
                file.unwrap_or(default)
            }
        };
        StepLimits {
            up: pick(
                self.instance_step_up,
                motion.map(|m| m.step_up),
                DEFAULT_STEP_UP,
            ),
            down: pick(
                self.instance_step_down,
                motion.map(|m| m.step_down),
                DEFAULT_STEP_DOWN,
            ),
        }
    }
}

impl NavSettings {
    /// The heights the puppet walks by on the ground ([`crate::ground`]): the step limits of
    /// [`Self::limits`] and the allowed fall (the instance value when it is not negative, else the
    /// parameter file's, else the labelled default).
    #[must_use]
    pub fn ground_limits(&self, motion: Option<&crate::motion::Motion>) -> crate::ground::Limits {
        let steps = self.limits(motion);
        crate::ground::Limits {
            step_up: steps.up,
            step_down: steps.down,
            fall: if self.custom_fall_height >= 0.0 {
                self.custom_fall_height
            } else {
                motion.map_or(crate::ground::DEFAULT_FALL_HEIGHT, |m| m.fall_height)
            },
            jump: motion.map_or(crate::motion::DEFAULT_JUMP_SPEED, |m| m.jump_speed),
            jump_slope_cos: motion.map_or(crate::ground::DEFAULT_JUMP_SLOPE_COS, |m| {
                m.jump_slope.to_radians().cos()
            }),
            brake: motion
                .and_then(|m| m.environments[0])
                .map_or(crate::ground::DEFAULT_BRAKE, |e| e.deceleration),
            drive: motion
                .and_then(|m| m.environments[0])
                .map_or(crate::ground::DEFAULT_DRIVE, |e| e.acceleration),
            huge: false,
        }
    }
}

/// Why a plan failed (`CMR_NAVIGATION_FAILED`), kept for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FailureCause {
    /// The path service found no route (or one shorter than 2 waypoints) within the step limits.
    NoRoute,
    /// The look-ahead refused every waypoint of a path just made.
    RefusedAtOnce,
    /// The look-ahead refused every waypoint of a path being walked.
    LostThePath,
    /// The puppet made [`PLAN_STORM_LIMIT`] paths within [`PLAN_STORM_WINDOW`].
    PlanStorm,
}

/// What a puppet's navigation does this tick, for the caller to apply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavCommand {
    /// The band's own mover (or a forced one) runs as it would without navigation.
    Mover,
    /// Walk to this point, a run-through goal; the band's mover does not run.
    Goto(Vec3),
    /// Stand: the "don't move" mover of a failure, or a tick in which the mover returned without
    /// a goal (the request, the end, waiting for a path).
    Stand,
}

/// Which mover the brain has now, for the brain's own mover reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMode {
    /// No navigation: the band's mover runs (`MR_AREA` and the like).
    Off,
    /// A navigation mover is installed (`MR_NAVIGATION`).
    Navigating,
    /// A failed plan: a "don't move" mover stands in (`MR_NAVIGATION_FAILED`).
    Failed,
    /// The navigation mover just ended (`CMR_REPLACE_ME`): the brain deletes it and chooses the
    /// band's mover again at the next call.
    Released,
}

impl NavMode {
    /// The brain's mover reason this mode stands for, `None` for [`Self::Off`] and
    /// [`Self::Released`] (the brain keeps or re-chooses its own).
    #[must_use]
    pub fn reason(self) -> Option<MoverReason> {
        match self {
            Self::Navigating => Some(MoverReason::Navigation),
            Self::Failed => Some(MoverReason::NavigationFailed),
            Self::Off | Self::Released => None,
        }
    }
}

/// One tick's answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavOutput {
    /// What the puppet does.
    pub command: NavCommand,
    /// The brain's mover now.
    pub mode: NavMode,
    /// The mover needs a path and has not been granted one this tick: the caller files a request
    /// with the path budget ([`crate::ai_budget::PathBudget`]).
    pub wants_plan: bool,
}

/// What [`Navigator::drive`] reads.
pub struct NavInput<'a> {
    /// The level's mesh.
    pub graph: &'a NavGraph,
    /// The puppet's own placement (`en_mcd`'s position).
    pub position: Vec3,
    /// The destination point: the foe's live position when it was seen on the last test, else its
    /// last seen one (`GetDestinationPoint`).
    pub destination: Vec3,
    /// The foe's last seen position, what the base mover's line test uses.
    pub last_seen: Vec3,
    /// The AI clock.
    pub now: f32,
    /// The puppet's step limits.
    pub limits: StepLimits,
    /// The base mover would ask for navigation (`IsNavigationAllowed` without the mesh and the
    /// reason): the running mover uses navigation, the puppet is not in a 3-D area, not disabled
    /// and not confined.
    pub eligible: bool,
    /// The path budget answered this puppet's request this tick.
    pub plan_granted: bool,
    /// The deepest drop the puppet may take (`en_fCustomFallHeightAllowed`, else the parameter
    /// file's allowed fall), metres; `0` or less keeps the original's stand on an island (T09-304,
    /// module docs).
    pub fall: f32,
    /// The puppet's own key, the seed of the failure's random time.
    pub key: u64,
    /// The behaviour's own move period by the distance to the foe, when it has one.
    pub period: Option<&'a ss2_format_cb::Graph>,
}

/// A path being walked (`CMNavigationMovingType`'s own members).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Path {
    waypoints: Vec<Vec3>,
    /// The waypoint index `i`.
    index: usize,
    /// The current goal `W`.
    goal: Vec3,
    /// The destination when the path was made (`D0`).
    destination: Vec3,
    /// When it was made (`t0`).
    made_at: f32,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
enum Phase {
    /// The brain's own mover runs.
    #[default]
    Idle,
    /// A navigation mover: the path, once it has one, and the goal the puppet keeps walking to
    /// while the path is being replaced.
    Navigating {
        path: Option<Path>,
        held_goal: Option<Vec3>,
    },
    /// The puppet stands until the clock reaches `retry_at`, or, with a `drop`, walks at it.
    Failed {
        retry_at: f32,
        #[serde(default)]
        drop: Option<DropOff>,
    },
}

/// A place to come down to from a mesh island (T09-304, module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct DropOff {
    /// Where the puppet walks, just inside the lower node.
    goal: Vec3,
    /// The nodes of the island the puppet is on; it is done when it stands on none of them.
    island: Vec<u32>,
}

/// A puppet's navigation: the brain's navigation mover and its failure fallback (module docs).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Navigator {
    phase: Phase,
    /// What the placed record says (the caller fills it at spawn).
    pub settings: NavSettings,
    plans: u32,
    failures: u32,
    /// When the last [`PLAN_STORM_LIMIT`] paths were made, oldest first.
    recent_plans: [f32; PLAN_STORM_LIMIT],
    last_failure: Option<FailureCause>,
    /// Waypoints still to be walked one at a time (no look-ahead past the next one), after a path
    /// was lost (T09-509, module docs).
    careful: u32,
    /// The crossings that did not lift this puppet, each with the time it is forgotten
    /// (T09-673, module docs).
    false_links: Vec<(u32, u32, f32)>,
    /// The waypoint being walked to, from where it was given (T09-133).
    run: Option<RunThrough>,
    /// The size class's step for a waypoint, metres ([`RunThrough::look`]).
    #[serde(default)]
    pub pass_reach: f32,
    /// When the brain calls its mover next ([`move_period`], T09-138).
    next_move: f32,
}

impl Navigator {
    /// How many paths this puppet has asked the path service for.
    #[must_use]
    pub fn plans(&self) -> u32 {
        self.plans
    }

    /// How many times a plan failed.
    #[must_use]
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Why the last plan failed.
    /// How many crossings that did not lift this puppet it remembers now (T09-673).
    #[must_use]
    pub fn false_links(&self) -> usize {
        self.false_links.len()
    }

    #[must_use]
    pub fn last_failure(&self) -> Option<FailureCause> {
        self.last_failure
    }

    /// Whether a navigation mover is installed (a path being walked or waited for).
    #[must_use]
    pub fn is_navigating(&self) -> bool {
        matches!(self.phase, Phase::Navigating { .. })
    }

    /// Whether the puppet is standing after a failed plan.
    #[must_use]
    pub fn is_failed(&self) -> bool {
        matches!(self.phase, Phase::Failed { .. })
    }

    /// The waypoints of the path being walked, and the index the puppet heads for.
    #[must_use]
    pub fn path(&self) -> Option<(&[Vec3], usize)> {
        match &self.phase {
            Phase::Navigating {
                path: Some(path), ..
            } => Some((&path.waypoints, path.index)),
            _ => None,
        }
    }

    /// Drop whatever mover there is (the foe was lost or forgotten, the puppet died or was
    /// stopped): the brain's `DeleteCurrentMover`.
    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.careful = 0;
        self.run = None;
        self.next_move = 0.0;
    }

    /// Whether the brain calls its mover this tick; the next call is a move period later.
    fn due(&mut self, i: &NavInput<'_>) -> bool {
        let due = i.now >= self.next_move;
        if due {
            let distance = i.position.distance(i.destination);
            self.next_move = i.now + move_period_of(i.period, distance);
        }
        due
    }

    /// One tick of the brain's `MoveCharacter` as far as navigation is concerned (module docs).
    #[must_use]
    pub fn drive(&mut self, i: &NavInput<'_>) -> NavOutput {
        let out = |command, mode| NavOutput {
            command,
            mode,
            wants_plan: false,
        };
        self.false_links.retain(|&(_, _, until)| i.now < until);
        match &mut self.phase {
            Phase::Idle => {
                if !self.due(i) {
                    return out(NavCommand::Mover, NavMode::Off);
                }
                // The base mover's request: the line to the last seen position is not free.
                let free = i
                    .graph
                    .can_move(i.position, i.last_seen, i.limits.down, i.limits.up);
                if !i.eligible || free {
                    return out(NavCommand::Mover, NavMode::Off);
                }
                self.phase = Phase::Navigating {
                    path: None,
                    held_goal: None,
                };
                // The new mover will ask for its path at once.
                NavOutput {
                    command: NavCommand::Stand,
                    mode: NavMode::Navigating,
                    wants_plan: true,
                }
            }
            Phase::Failed { retry_at, drop } => {
                if let Some(d) = drop.as_ref().filter(|_| i.now < *retry_at) {
                    let on_island = i
                        .graph
                        .node_at(i.position)
                        .is_some_and(|n| d.island.contains(&(n as u32)));
                    if on_island {
                        return out(NavCommand::Goto(d.goal), NavMode::Failed);
                    }
                    // Off the island: the ordinary mover and navigation take it from here.
                    self.phase = Phase::Idle;
                    return self.drive(i);
                }
                if i.now < *retry_at {
                    return out(NavCommand::Stand, NavMode::Failed);
                }
                // The "don't move" mover ran; the brain tries navigation again.
                self.phase = Phase::Navigating {
                    path: None,
                    held_goal: None,
                };
                NavOutput {
                    command: NavCommand::Stand,
                    mode: NavMode::Navigating,
                    wants_plan: true,
                }
            }
            Phase::Navigating { .. } => self.step_mover(i),
        }
    }

    fn fail(&mut self, i: &NavInput<'_>, cause: FailureCause) -> NavOutput {
        self.failures += 1;
        self.last_failure = Some(cause);
        self.run = None;
        if cause == FailureCause::LostThePath {
            self.careful = CAREFUL_WAYPOINTS;
        }
        let u = (mix(i.key ^ (u64::from(self.failures) << 48)) >> 40) as f32 / (1_u64 << 24) as f32;
        let stand = i.now + RETRY_MIN + RETRY_SPAN * u;
        // T09-304: no route and a drop to take: walk at it instead of standing.
        let drop = (cause == FailureCause::NoRoute)
            .then(|| find_drop(i))
            .flatten();
        self.phase = Phase::Failed {
            retry_at: if drop.is_some() {
                i.now + DROP_TIME_LIMIT
            } else {
                stand
            },
            drop,
        };
        let command = match &self.phase {
            Phase::Failed { drop: Some(d), .. } => NavCommand::Goto(d.goal),
            _ => NavCommand::Stand,
        };
        NavOutput {
            command,
            mode: NavMode::Failed,
            wants_plan: false,
        }
    }

    /// `CMNavigationMovingType::MoveCharacter`.
    fn step_mover(&mut self, i: &NavInput<'_>) -> NavOutput {
        let mut call = self.due(i);
        let Phase::Navigating { path, held_goal } = &mut self.phase else {
            unreachable!("step_mover is called in the navigating phase only");
        };
        let navigating = |command, wants_plan| NavOutput {
            command,
            mode: NavMode::Navigating,
            wants_plan,
        };

        let window = if self.careful > 0 { 1 } else { LOOK_AHEAD };
        // The puppet's own report that it reached its goal point (`OnGoalPointReached`).
        let (run, reach) = (&mut self.run, self.pass_reach);
        let mut reached = |goal: Vec3| {
            RunThrough::look(run, goal, i.position, false, reach)
                || horizontal_distance(i.position, goal) <= GOAL_REACHED_RADIUS
        };
        if let Some(p) = path.as_mut() {
            if reached(p.goal) {
                call = true;
                p.index += 1;
                self.careful = self.careful.saturating_sub(1);
                // T09-673: a crossing that left the puppet under the floor it enters.
                let lifted = (p.index < p.waypoints.len())
                    .then(|| i.graph.crossing_floor(p.goal))
                    .flatten()
                    .filter(|&(_, _, floor)| floor - i.position.y > FALSE_LINK_RISE);
                if let Some((from, to, _)) = lifted {
                    if self.false_links.len() >= FALSE_LINK_MAX {
                        self.false_links.remove(0);
                    }
                    self.false_links.push((from, to, i.now + FALSE_LINK_MEMORY));
                    *held_goal = None;
                    *path = None;
                } else if p.index < p.waypoints.len()
                    && !recheck(p, i, window, &avoid_pairs(&self.false_links))
                {
                    // A path that stops being walkable is planned again from where the puppet is.
                    *held_goal = None;
                    *path = None;
                } else if let Some(&next) = p.waypoints.get(p.index) {
                    p.goal = next;
                }
            }
        } else if let Some(goal) = *held_goal
            && reached(goal)
        {
            *held_goal = None;
        }

        // No path: ask the path service.
        if path.is_none() {
            if !i.plan_granted {
                let command = held_goal.map_or(NavCommand::Stand, NavCommand::Goto);
                return navigating(command, true);
            }
            self.plans += 1;
            let storm = i.now - self.recent_plans[0] < PLAN_STORM_WINDOW
                && self.plans as usize > PLAN_STORM_LIMIT;
            self.recent_plans.rotate_left(1);
            self.recent_plans[PLAN_STORM_LIMIT - 1] = i.now;
            if storm {
                return self.fail(i, FailureCause::PlanStorm);
            }
            let avoid = avoid_pairs(&self.false_links);
            let made = cache_path(i, &avoid);
            let Some(mut made) = made else {
                return self.fail(i, FailureCause::NoRoute);
            };
            if !recheck(&mut made, i, window, &avoid) {
                return self.fail(i, FailureCause::RefusedAtOnce);
            }
            *path = Some(made);
            call = true;
        }
        let Some(p) = path.as_mut() else {
            unreachable!("a path was made above");
        };
        if !call {
            return navigating(NavCommand::Goto(p.goal), false);
        }
        // `RecheckWaypoints` again (it runs twice in the call that made the path, and every call).
        if !recheck(p, i, window, &avoid_pairs(&self.false_links)) {
            return self.fail(i, FailureCause::LostThePath);
        }
        // The last waypoint is the foe itself: the mover has done its part.
        if p.index + 1 >= p.waypoints.len() {
            self.reset();
            return NavOutput {
                command: NavCommand::Stand,
                mode: NavMode::Released,
                wants_plan: false,
            };
        }
        // The re-plan trigger: the foe moved far enough and the path is old enough.
        let moved = (i.destination - p.destination).length();
        let distance = horizontal_distance(i.position, i.destination);
        if REPLAN_DISTANCE_RATIO * distance <= moved && i.now - p.made_at > REPLAN_MIN_AGE {
            let goal = p.goal;
            *held_goal = Some(goal);
            *path = None;
            return navigating(NavCommand::Goto(goal), false);
        }
        navigating(NavCommand::Goto(p.goal), false)
    }
}

/// The nodes the puppet reaches over the links its step limits allow, `None` past
/// [`ISLAND_MAX_NODES`] (T09-304); and for each node of the mesh whether it is one of them.
fn island_of(i: &NavInput<'_>) -> Option<(Vec<u32>, Vec<bool>)> {
    let nodes = &i.graph.mesh().nodes;
    let start = i.graph.node_at(i.position)?;
    let mut island = vec![start as u32];
    let mut on_it = vec![false; nodes.len()];
    on_it[start] = true;
    let mut next = 0;
    while next < island.len() {
        let owner = island[next] as usize;
        next += 1;
        for link in &nodes[owner].links {
            let target = link.target;
            if on_it[target as usize] {
                continue;
            }
            let (x, z) = (link.point.x, link.point.z);
            let change = nodes[target as usize].height_at(x, z) - nodes[owner].height_at(x, z);
            if change > i.limits.up || -change > i.limits.down {
                continue;
            }
            if island.len() >= ISLAND_MAX_NODES {
                return None;
            }
            island.push(target);
            on_it[target as usize] = true;
        }
    }
    Some((island, on_it))
}

/// The nearest points of two intervals: the middle of their overlap, else the ends that face.
fn nearest_span(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
    if lo <= hi {
        let mid = (lo + hi) / 2.0;
        (mid, mid)
    } else if a.1 < b.0 {
        (a.1, b.0)
    } else {
        (a.0, b.1)
    }
}

/// T09-304: the drop off the puppet's island (module docs), `None` when it may not fall, stands on
/// no small island or has no lower neighbour that leads on to the foe.
fn find_drop(i: &NavInput<'_>) -> Option<DropOff> {
    if i.fall <= 0.0 {
        return None;
    }
    let (island, on_it) = island_of(i)?;
    let nodes = &i.graph.mesh().nodes;
    // (how far the puppet walks to the edge and across the gap, the goal)
    let mut found: Vec<(f32, Vec3)> = Vec::new();
    for &owner in &island {
        let a = &nodes[owner as usize];
        let a_x = (a.x as f32, a.x as f32 + f32::from(a.width));
        let a_z = (a.z as f32, a.z as f32 + f32::from(a.depth));
        // T09-934: looked up, not searched for: every failed walker comes here every few seconds.
        for (b, _) in nodes.iter().zip(&on_it).filter(|(_, on_it)| !**on_it) {
            let b_x = (b.x as f32, b.x as f32 + f32::from(b.width));
            let b_z = (b.z as f32, b.z as f32 + f32::from(b.depth));
            let (ax, bx) = nearest_span(a_x, b_x);
            let (az, bz) = nearest_span(a_z, b_z);
            let gap = ((ax - bx).powi(2) + (az - bz).powi(2)).sqrt();
            if gap > DROP_GAP_MAX {
                continue;
            }
            let dropped = a.height_at(ax, az) - b.height_at(bx, bz);
            if dropped > i.fall || -dropped > i.limits.up {
                continue;
            }
            // Just inside the lower node, towards its middle.
            let (cx, cz) = b.center_xz();
            let toward = |from: f32, centre: f32| {
                let d = centre - from;
                if d.abs() <= DROP_GOAL_INSET {
                    centre
                } else {
                    from + DROP_GOAL_INSET.copysign(d)
                }
            };
            let (gx, gz) = (toward(bx, cx), toward(bz, cz));
            let goal = Vec3::new(gx, b.height_at(gx, gz), gz);
            let edge = Vec3::new(ax, a.height_at(ax, az), az);
            let walk = horizontal_distance(i.position, edge) + gap;
            found.push((walk, goal));
        }
    }
    found.sort_by(|p, q| p.0.total_cmp(&q.0));
    found
        .into_iter()
        .take(DROP_CANDIDATES)
        .find(|&(_, goal)| {
            i.graph
                .find_waypoints(goal, i.destination, i.limits.down, i.limits.up)
                .is_some_and(|w| w.len() >= 2)
                || horizontal_distance(goal, i.destination) <= 1.0
        })
        .map(|(_, goal)| DropOff { goal, island })
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// `CachePath`: the waypoints from the puppet to the destination; `None` when the path service
/// finds no route or one shorter than 2 waypoints.
fn cache_path(i: &NavInput<'_>, avoid: &[(u32, u32)]) -> Option<Path> {
    let waypoints = i.graph.find_waypoints_avoiding_from_below(
        i.position,
        i.destination,
        i.limits.down,
        i.limits.up,
        avoid,
        if avoid.is_empty() {
            f32::INFINITY
        } else {
            FALSE_LINK_RISE
        },
    )?;
    if waypoints.len() < 2 {
        return None;
    }
    Some(Path {
        goal: waypoints[1],
        waypoints,
        index: 0,
        destination: i.destination,
        made_at: i.now,
    })
}

/// The node pairs a puppet remembers as crossings that did not lift it (T09-673).
fn avoid_pairs(false_links: &[(u32, u32, f32)]) -> Vec<(u32, u32)> {
    false_links.iter().map(|&(a, b, _)| (a, b)).collect()
}

/// `RecheckWaypoints`: the look-ahead. Heads for the farthest of the next `window` ([`LOOK_AHEAD`],
/// or 1 for a puppet that lost its path, T09-509) consecutive waypoints that the straight-line test accepts; `false` when not even the waypoint
/// at the index is accepted.
fn recheck(path: &mut Path, i: &NavInput<'_>, window: usize, avoid: &[(u32, u32)]) -> bool {
    let n = path.waypoints.len();
    let mut last: Option<usize> = None;
    for j in 0..window {
        let k = path.index + j;
        if k >= n {
            break;
        }
        if !i.graph.can_move_avoiding(
            i.position,
            path.waypoints[k],
            i.limits.down,
            i.limits.up,
            avoid,
        ) {
            break;
        }
        last = Some(k);
    }
    let Some(last) = last else {
        return false;
    };
    let chosen = last.min(n - 1);
    if chosen != path.index {
        path.index = chosen;
        path.goal = path.waypoints[chosen];
    }
    true
}

#[cfg(test)]
#[path = "navigation_tests.rs"]
pub(crate) mod tests;
