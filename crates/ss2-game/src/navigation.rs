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
//! `MR_NAVIGATION_FAILED`) and the `CMNavigationMovingType` it installs. One call per tick, in the
//! order of the original's `MoveCharacter`:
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
//! at the call after the request (0.01 s; here the next tick). A pending nothing, a lost foe or a
//! puppet that stops being eligible drops the mover.
//!
//! ## Deviations, each labelled
//!
//! * **The puppet's own goal bookkeeping** (`UpdateGoalPoint`, `OnGoalPointReached`, T01-141 is
//!   open) is a stand-in: the puppet "reaches" a waypoint when it is within
//!   [`GOAL_REACHED_RADIUS`] of it. The engine's step lands exactly on a goal it is a step away
//!   from, so the radius only has to catch a puppet a barrier or the floor held back.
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
//!   meets those walls too; it has no memory of them. **Stand-in:** a puppet held by the level for
//!   [`HOLD_SECONDS`] while it walks a path (`NavInput::held_for`) remembers the crossing of its
//!   path nearest to it as closed ([`AVOID_SECONDS`], at most [`AVOID_MAX`] of them), and plans
//!   again round it; a route that has to cross it fails like any other missing route (1 to 3 s,
//!   then a new try).
//! * Off-mesh links and dynamic obstacles are T07-052 and T07-053: not here.

use ss2_core::math::Vec3;
use ss2_world::nav::NavGraph;

use crate::ai::MoverReason;
use crate::ai_budget::mix;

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
/// How near a puppet must be to a waypoint to have reached it, metres (module docs: a stand-in
/// for the puppet's own goal-reached report). Under the 0.01 m push of a crossing's waypoint, so
/// that arriving means standing in the node beyond the link: the next look-ahead then starts from
/// there (a puppet "arriving" a quarter of a metre short, still in the first node, finds the line
/// to the waypoint after a one metre doorway refused and plans again and again).
pub const GOAL_REACHED_RADIUS: f32 = 0.005;

/// How long a walking puppet must be held by the level before it counts the crossing it is held at
/// as closed (**stand-in**; the original's de-blocking waits 1.0 s, [`crate::steer`]).
pub const HOLD_SECONDS: f32 = 0.5;
/// How far ahead of a held puppet that walks straight at its foe the crossing it is held at is
/// looked for, metres (**stand-in**).
const AHEAD: f32 = 1.0;
/// How far from one place the puppet must have got for it to be no longer held there, metres
/// (**stand-in**).
pub const HELD_RADIUS: f32 = 0.5;
/// How long a crossing found closed stays closed for that puppet's paths, seconds (**stand-in**).
pub const AVOID_SECONDS: f32 = 30.0;
/// How many closed crossings a puppet remembers (**stand-in**); the oldest is forgotten first.
pub const AVOID_MAX: usize = 12;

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
#[derive(Clone, Copy, Debug, PartialEq)]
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
        }
    }
}

/// Why a plan failed (`CMR_NAVIGATION_FAILED`), kept for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// The puppet's own key, the seed of the failure's random time.
    pub key: u64,
    /// How long the level's walls (and props and doors, not the other puppets) have been cutting
    /// the puppet's moves to under half of what it wanted, seconds (0 when it moves freely).
    pub held_for: f32,
}

/// A path being walked (`CMNavigationMovingType`'s own members).
#[derive(Clone, Debug, PartialEq)]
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
    /// The first waypoint not yet passed (the crossings before it are behind the puppet).
    floor: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    /// The puppet stands until the clock reaches `retry_at`.
    Failed { retry_at: f32 },
}

/// A puppet's navigation: the brain's navigation mover and its failure fallback (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigator {
    phase: Phase,
    /// What the placed record says (the caller fills it at spawn).
    pub settings: NavSettings,
    plans: u32,
    failures: u32,
    /// When the last [`PLAN_STORM_LIMIT`] paths were made, oldest first.
    recent_plans: [f32; PLAN_STORM_LIMIT],
    last_failure: Option<FailureCause>,
    /// Crossings (pairs of nodes) found closed by the level's collision, with the time they stop
    /// counting.
    avoid: Vec<((u32, u32), f32)>,
    /// How many crossings were closed in all.
    closed: u32,
}

impl Navigator {
    /// How many crossings this puppet found closed by the level's collision (module docs).
    #[must_use]
    pub fn closed_crossings(&self) -> u32 {
        self.closed
    }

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
    }

    /// One call of the brain's `MoveCharacter` as far as navigation is concerned (module docs).
    #[must_use]
    pub fn drive(&mut self, i: &NavInput<'_>) -> NavOutput {
        let out = |command, mode| NavOutput {
            command,
            mode,
            wants_plan: false,
        };
        self.avoid.retain(|(_, until)| *until > i.now);
        match &mut self.phase {
            Phase::Idle => {
                // The base mover's request: the line to the last seen position is not free.
                let avoid = self.avoid_pairs();
                let free = i.graph.can_move_avoiding(
                    i.position,
                    i.last_seen,
                    i.limits.down,
                    i.limits.up,
                    &avoid,
                );
                // A puppet the mesh lets walk on but the level holds (a chaser at a fence the
                // mesh covers) asks for navigation too, with the crossing it is held at closed
                // (module docs, T09-135).
                let held = free && i.held_for >= HOLD_SECONDS && i.eligible;
                if !i.eligible || (free && !held) {
                    return out(NavCommand::Mover, NavMode::Off);
                }
                if held && let Some(pair) = crossing_ahead(i) {
                    self.close(pair, i.now);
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
            Phase::Failed { retry_at } => {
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

    /// The crossings this puppet has closed, as the path service takes them.
    fn avoid_pairs(&self) -> Vec<(u32, u32)> {
        self.avoid.iter().map(|(pair, _)| *pair).collect()
    }

    /// Close the crossing `pair` for this puppet's paths (module docs).
    fn close(&mut self, pair: (u32, u32), now: f32) {
        close_crossing(&mut self.avoid, &mut self.closed, pair, now);
    }

    fn fail(&mut self, i: &NavInput<'_>, cause: FailureCause) -> NavOutput {
        self.failures += 1;
        self.last_failure = Some(cause);
        let u = (mix(i.key ^ (u64::from(self.failures) << 48)) >> 40) as f32 / (1_u64 << 24) as f32;
        self.phase = Phase::Failed {
            retry_at: i.now + RETRY_MIN + RETRY_SPAN * u,
        };
        NavOutput {
            command: NavCommand::Stand,
            mode: NavMode::Failed,
            wants_plan: false,
        }
    }

    /// `CMNavigationMovingType::MoveCharacter`.
    fn step_mover(&mut self, i: &NavInput<'_>) -> NavOutput {
        let avoid = self.avoid_pairs();
        let Phase::Navigating { path, held_goal } = &mut self.phase else {
            unreachable!("step_mover is called in the navigating phase only");
        };
        // Held by the level on the way to a waypoint: the crossing nearest the puppet is closed,
        // the path is dropped and planned again round it (module docs).
        if i.held_for >= HOLD_SECONDS
            && let Some(p) = path.as_ref()
            && let Some(pair) = closed_crossing(p, i)
        {
            close_crossing(&mut self.avoid, &mut self.closed, pair, i.now);
            *path = None;
            *held_goal = None;
        }
        let navigating = |command, wants_plan| NavOutput {
            command,
            mode: NavMode::Navigating,
            wants_plan,
        };

        // The puppet's own report that it reached its goal point (`OnGoalPointReached`).
        if let Some(p) = path.as_mut() {
            if horizontal_distance(i.position, p.goal) <= GOAL_REACHED_RADIUS {
                p.index += 1;
                p.floor = p.index;
                if p.index < p.waypoints.len() && !recheck(p, i, &avoid) {
                    // A path that stops being walkable is planned again from where the puppet is.
                    *held_goal = None;
                    *path = None;
                }
            }
        } else if let Some(goal) = *held_goal
            && horizontal_distance(i.position, goal) <= GOAL_REACHED_RADIUS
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
            let made = cache_path(i, &avoid);
            let Some(mut made) = made else {
                return self.fail(i, FailureCause::NoRoute);
            };
            if !recheck(&mut made, i, &avoid) {
                return self.fail(i, FailureCause::RefusedAtOnce);
            }
            *path = Some(made);
        }
        let Some(p) = path.as_mut() else {
            unreachable!("a path was made above");
        };
        // `RecheckWaypoints` again (it runs twice in the call that made the path, and every call).
        if !recheck(p, i, &avoid) {
            return self.fail(i, FailureCause::LostThePath);
        }
        // The last waypoint is the foe itself: the mover has done its part.
        if p.index + 1 >= p.waypoints.len() {
            self.phase = Phase::Idle;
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

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// `CachePath`: the waypoints from the puppet to the destination; `None` when the path service
/// finds no route or one shorter than 2 waypoints.
fn cache_path(i: &NavInput<'_>, avoid: &[(u32, u32)]) -> Option<Path> {
    let waypoints = i.graph.find_waypoints_avoiding(
        i.position,
        i.destination,
        i.limits.down,
        i.limits.up,
        avoid,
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
        floor: 1,
    })
}

fn close_crossing(
    avoid: &mut Vec<((u32, u32), f32)>,
    closed: &mut u32,
    pair: (u32, u32),
    now: f32,
) {
    if avoid.len() >= AVOID_MAX {
        avoid.remove(0);
    }
    avoid.push((pair, now + AVOID_SECONDS));
    *closed += 1;
}

/// The crossing a puppet that walks straight at the foe is held at: the node it stands on and the
/// node a little way ahead of it, when they touch.
fn crossing_ahead(i: &NavInput<'_>) -> Option<(u32, u32)> {
    let toward = Vec3::new(
        i.last_seen.x - i.position.x,
        0.0,
        i.last_seen.z - i.position.z,
    )
    .try_normalize()?;
    let here = i.graph.node_at(i.position)?;
    let ahead = i.graph.node_at(i.position + toward * AHEAD)?;
    (here != ahead
        && i.graph.mesh().nodes[here]
            .links
            .iter()
            .any(|l| l.target as usize == ahead))
    .then_some((here as u32, ahead as u32))
}

/// The crossing of `path` nearest to the puppet among the ones it has not passed and heads for
/// (the first waypoint is the puppet's own start and the last the foe: neither is a crossing).
fn closed_crossing(path: &Path, i: &NavInput<'_>) -> Option<(u32, u32)> {
    let last_crossing = path.waypoints.len().checked_sub(2)?;
    let top = path.index.min(last_crossing);
    (path.floor.max(1)..=top)
        .min_by(|&a, &b| {
            horizontal_distance(i.position, path.waypoints[a])
                .total_cmp(&horizontal_distance(i.position, path.waypoints[b]))
        })
        .and_then(|k| i.graph.crossing_at(path.waypoints[k]))
}

/// `RecheckWaypoints`: the look-ahead. Heads for the farthest of the next [`LOOK_AHEAD`]
/// consecutive waypoints that the straight-line test accepts; `false` when not even the waypoint
/// at the index is accepted.
fn recheck(path: &mut Path, i: &NavInput<'_>, avoid: &[(u32, u32)]) -> bool {
    let n = path.waypoints.len();
    let mut last: Option<usize> = None;
    for j in 0..LOOK_AHEAD {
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
