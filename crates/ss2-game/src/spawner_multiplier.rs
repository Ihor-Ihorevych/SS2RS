//! What a session's **enemy multiplier** does to a spawner (T09-782; `docs/re/mechanism-classes-spawners.md`
//! section 6, `docs/re/helper-classes-params.md` section 2).
//!
//! With twice the enemies a spawner that kept its own delays would take twice as long. The original instead
//! sets a multiplied spawner up again when the level starts, by curves over the **health** of what it makes
//! (`SpawningParams.rsc`):
//!
//! * the wait between two enemies follows their health: 0.2 s at 20, 10 s at 1,000, 30 s at 5,000. It is the
//!   *longest* of that and the level's own single delay for a spawner of single enemies, the shortest for one
//!   that makes groups; inside a group it shrinks to half over the spawner's first ten seconds;
//! * strong enemies and long spawners are multiplied less (half as much at 2,500 health, and at 50 enemies),
//!   and fliers by 0.67;
//! * the procedure the script asked for is replaced: everything up to 2,400 health comes one after the other,
//!   what is stronger is kept at a small number alive at a time;
//! * walkers without a launcher are thrown out in a cone, so that they do not stand in one another; an enemy
//!   that may not leave its place (`ep_fAllowedMovingRange` below 4 m) is not;
//! * nor is that enemy multiplied: two guards cannot stand on one post. A tweak lifts this
//!   ([`crate::spawner_tweaks::Tweak::IgnoreCantMove`]: the bone snakes of `4_2`).
//!
//! None of this happens below a multiplier of 2: single player and co-op at the default rules keep the level's
//! own numbers. What is not an enemy (friends, turrets, scenery) is not multiplied; a turret comes without a
//! wait and does not count towards the enemies a level may have at once ([`crate::chapter_maxes`]).

use ss2_format_ep::{ParamObject, ParamValue};
use ss2_format_rsc::ResourceDatabase;
use ss2_vfs::{Vfs, VfsPath};

use crate::aim::AimGraph;
use crate::spawn_shapes::Launcher;

/// Where the curves are.
pub const SPAWNING_PARAMS_PATH: &str = "Content/SeriousSam2/Databases/SpawningParams.rsc";

/// The health the original's spawner has before it looks at what it makes (`en_iHealth`).
const DEFAULT_HEALTH: i32 = 100;
/// The health it takes for a rolling ball, and the share of the multiplier it gets.
const BALL: (i32, f32) = (150, 0.75);
/// An enemy that may move less far than this stays where it is made, metres.
const PINNED_RANGE: f32 = 4.0;
/// The most a multiplied walker's first wait is, seconds: a random share of it.
pub const INITIAL_DELAY_SPREAD: f32 = 0.5;

/// A curve of the file: a graph, or the plain value of a holder without one.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Curve {
    value: f32,
    graph: Option<AimGraph>,
}

impl Curve {
    fn linear(points: &[(f32, f32)]) -> Self {
        Self {
            value: 0.0,
            graph: Some(AimGraph::linear(points)),
        }
    }

    fn at(&self, x: f32) -> f32 {
        self.graph.map_or(self.value, |g| g.value(x))
    }

    fn from_object(object: &ParamObject) -> Option<Self> {
        let value = object.find("gh_fValue").and_then(ParamValue::as_f64)? as f32;
        let graph = match object.find("gh_pgrGraph") {
            Some(ParamValue::Object(g)) => Some(AimGraph::from_object(g)?),
            _ => None,
        };
        Some(Self { value, graph })
    }
}

/// `CGlobalSpawningParams`: the curves a multiplied spawner is set up by.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SpawnCurves {
    delay_over_period: Curve,
    delay_over_health: Curve,
    multiplier_over_health: Curve,
    multiplier_over_total: Curve,
    group_over_health: Curve,
    group_delay_over_health: Curve,
    /// Above this health a spawner keeps a few alive instead of making them one after the other.
    maintain_health: i32,
    /// What the multiplier of a flying enemy is scaled by.
    flying: f32,
}

impl Default for SpawnCurves {
    /// The retail file's: the stand-in when it cannot be read.
    fn default() -> Self {
        Self {
            delay_over_period: Curve::linear(&[(1.0, 1.0), (10.0, 0.5)]),
            delay_over_health: Curve::linear(&[(20.0, 0.2), (1000.0, 10.0), (5000.0, 30.0)]),
            multiplier_over_health: Curve::linear(&[(101.0, 1.0), (2501.0, 0.5)]),
            multiplier_over_total: Curve::linear(&[(11.0, 1.0), (50.0, 0.5)]),
            group_over_health: Curve::linear(&[(1000.0, 5.0)]),
            group_delay_over_health: Curve::linear(&[(981.17, 5.01), (2512.55, 8.2)]),
            maintain_health: 2400,
            flying: 0.67,
        }
    }
}

impl SpawnCurves {
    /// The curves of the `SpawningParams.rsc` that `vfs` serves (a mod's, when one ships it).
    ///
    /// # Errors
    /// The file is missing, does not parse or lacks a member.
    pub fn read(vfs: &dyn Vfs) -> Result<Self, String> {
        let path = VfsPath::new(SPAWNING_PARAMS_PATH).map_err(|e| e.to_string())?;
        let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
        let db = ResourceDatabase::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let missing = |name: &str| format!("no usable `{name}`");
        let curve = |name: &str| {
            db.root
                .find(name)
                .and_then(ParamValue::as_object)
                .and_then(Curve::from_object)
                .ok_or_else(|| missing(name))
        };
        let number = |name: &str| {
            db.root
                .find(name)
                .and_then(ParamValue::as_f64)
                .ok_or_else(|| missing(name))
        };
        Ok(Self {
            delay_over_period: curve("gsp_ghSpawnDelayOverSpawnPeriod")?,
            delay_over_health: curve("gsp_ghSpawnDelayOverEnemyHealth")?,
            multiplier_over_health: curve("gsp_ghEnemyMultiplierOverEnemyHealth")?,
            multiplier_over_total: curve("gsp_ghEnemyMultiplierOverTotalCount")?,
            group_over_health: curve("gsp_ghGroupSizeOverEnemyHealth")?,
            group_delay_over_health: curve("gsp_ghGroupDelayOverEnemyHealth")?,
            maintain_health: number("gsp_iMinHealthForMaintainGroup")? as i32,
            flying: number("gsp_fFlyingPuppetMultiAdjustment")? as f32,
        })
    }

    /// The single delay `seconds` after the spawner was started, for one whose shortest is `min_delay`.
    #[must_use]
    pub fn single_delay(&self, seconds: f32, min_delay: f32) -> f32 {
        (self.delay_over_period.at(seconds) * min_delay).max(0.0)
    }

    /// How many times its count a spawner makes under the session's `multiplier`: never below 1.
    fn times(&self, multiplier: i32, health: i32, total: u32, flies: bool, factor: f32) -> u32 {
        let flying = if flies { self.flying } else { 1.0 };
        let times = multiplier as f32
            * self.multiplier_over_health.at(health as f32)
            * self.multiplier_over_total.at(total as f32)
            * flying
            * factor;
        (times as u32).max(1)
    }
}

/// What kind of thing a spawner makes, as far as the multiplier tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// A legged enemy.
    Walker,
    /// An aircraft.
    Aircraft,
    /// A rolling ball.
    Ball,
    /// A gun on a mount: never multiplied.
    Turret,
    /// Another puppet that is never multiplied: a vehicle.
    Fixed,
    /// No puppet (an item, a prop, a multi-spawner's choice): only its count is multiplied.
    Other,
}

impl Made {
    /// The kind of a level record's class (`C...` or `S...`).
    #[must_use]
    pub fn of_class(class: &str) -> Self {
        match class.get(1..).unwrap_or_default() {
            "LeggedCharacterEntity" | "GenericLeggedPuppetEntity" => Self::Walker,
            "AircraftCharacterEntity" => Self::Aircraft,
            "RollingBallCharacterEntity" => Self::Ball,
            "TurretCharacterEntity" => Self::Turret,
            c if c.ends_with("CharacterEntity") || c.ends_with("PuppetEntity") => Self::Fixed,
            _ => Self::Other,
        }
    }
}

/// What a spawner's template says about the thing it makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spawnee {
    /// Its kind.
    pub made: Made,
    /// Its full health, before the difficulty.
    pub health: i32,
    /// It moves in the air (`MA_FLY`).
    pub flies: bool,
    /// `ep_fAllowedMovingRange`; negative for "anywhere".
    pub moving_range: f32,
    /// It is multiplied even if it may not leave its place.
    pub ignore_cant_move: bool,
    /// It keeps the level's delays all the same (the worm and the spawner creature).
    pub keeps_delays: bool,
    /// Its size class (`mpp_esEnemySize`, 0 to 5).
    pub size: u8,
}

/// The spawner as the level has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stored {
    /// `en_ctInitialTotal`.
    pub total: u32,
    /// `en_ctInitialGroup`.
    pub group: u32,
    /// `en_fDelaySingle`.
    pub single: f32,
    /// `en_scltSpawneeCountLimitType` is 3: it makes enemies.
    pub evil: bool,
    /// It has a launcher of its own.
    pub launcher: bool,
    /// What its formation and launcher say about the size of a group; `None` when it has neither.
    pub places: Option<Places>,
}

/// The places a spawner's formation and launcher have for a group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The places of its formation ([`crate::spawn_shapes::Shape::places`]); `None` without one.
    pub formation: Option<u32>,
    /// The markers of a markers launcher, 0 without one: a group is no smaller.
    pub markers: u32,
}

/// How a multiplied spawner makes its enemies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    /// `en_fMinDelay`: what the single delay is a share of ([`SpawnCurves::single_delay`]).
    pub min_delay: f32,
    /// The group it makes: what its formation is handed (`en_ctGroup`).
    pub group: u32,
    /// The wait between two groups.
    pub group_delay: f32,
    /// Keep this many alive; `None`: one after the other.
    pub keep_alive: Option<u32>,
}

/// What the multiplier makes of a spawner.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// How many times its count it makes.
    pub times: u32,
    /// Its new pace; `None` keeps the level's delays and procedure.
    pub pace: Option<Pace>,
    /// Its first wait is a random share of [`INITIAL_DELAY_SPREAD`].
    pub random_start: bool,
    /// Throw what it makes.
    pub cone: Option<Launcher>,
    /// It makes turrets: no waits, and no share of the enemies a level may have at once.
    pub turret: bool,
}

impl Plan {
    /// Nothing changes.
    const NONE: Self = Self {
        times: 1,
        pace: None,
        random_start: false,
        cone: None,
        turret: false,
    };

    /// The plan for `spawner` making `spawnee` under the session's `multiplier`; `factor` is what a tweak of
    /// `spawnertweaks.rsc` scales the multiplier by (it replaces the ball's own).
    #[must_use]
    pub fn new(
        curves: &SpawnCurves,
        multiplier: i32,
        spawner: &Stored,
        spawnee: &Spawnee,
        factor: Option<f32>,
    ) -> Self {
        // The original asks once before it knows what the spawner makes: a long one may drop out here.
        let before = curves.times(multiplier, DEFAULT_HEALTH, spawner.total, false, 1.0);
        let plain = Self {
            times: before,
            ..Self::NONE
        };
        if spawnee.made == Made::Other {
            return Self {
                times: curves.times(
                    multiplier,
                    DEFAULT_HEALTH,
                    spawner.total,
                    false,
                    factor.unwrap_or(1.0),
                ),
                ..Self::NONE
            };
        }
        if before < 2 {
            return plain;
        }
        if !spawner.evil || spawnee.made == Made::Fixed {
            return Self::NONE;
        }
        if spawnee.made == Made::Turret {
            return Self {
                turret: true,
                ..Self::NONE
            };
        }
        if spawnee.keeps_delays {
            return plain;
        }
        let (health, flies, factor) = match spawnee.made {
            Made::Aircraft => (spawnee.health, true, factor.unwrap_or(1.0)),
            Made::Ball => (BALL.0, false, factor.unwrap_or(BALL.1)),
            _ => (spawnee.health, spawnee.flies, factor.unwrap_or(1.0)),
        };
        let walks = spawnee.made == Made::Walker;
        let pinned = (0.0..PINNED_RANGE).contains(&spawnee.moving_range);
        let thrown = !spawner.launcher && !(walks && pinned) && spawnee.made != Made::Aircraft;
        let alone = walks && pinned && !spawnee.ignore_cant_move;
        let times = if alone {
            1
        } else {
            curves.times(multiplier, health, spawner.total, flies, factor)
        };
        Self {
            times,
            pace: Some(Pace::of(curves, spawner, health)),
            random_start: walks,
            cone: thrown.then(|| cone(walks && flies, walks)),
            turret: false,
        }
    }
}

impl Pace {
    fn of(curves: &SpawnCurves, spawner: &Stored, health: i32) -> Self {
        let x = health as f32;
        let by_health = curves.delay_over_health.at(x);
        let min_delay = if spawner.group == 1 {
            by_health.max(spawner.single)
        } else {
            by_health.min(spawner.single)
        };
        let strong = health > curves.maintain_health;
        // A strong enemy's group starts at the curve's, any other's at the level's; a formation or a
        // markers launcher then fits it, and it is never below the level's.
        let before = if strong {
            curves.group_over_health.at(x) as u32
        } else {
            spawner.group
        };
        let group = spawner
            .places
            .map_or(spawner.group, |p| {
                p.formation.unwrap_or(before).max(p.markers)
            })
            .max(spawner.group);
        Self {
            min_delay,
            group,
            group_delay: if strong {
                curves.group_delay_over_health.at(x)
            } else {
                min_delay
            },
            keep_alive: strong.then_some(group),
        }
    }
}

/// The cone a multiplied spawner without a launcher throws its enemies in: half around, up from the ground
/// (nearly straight up for one that flies).
fn cone(flies: bool, walks: bool) -> Launcher {
    let (min_pitch, max_pitch) = if flies { (80.0, 110.0) } else { (15.0, 45.0) };
    let (min_velocity, max_velocity) = if walks { (8.0, 12.0) } else { (10.0, 15.0) };
    Launcher::Cone {
        min_pitch,
        max_pitch,
        angle_h: 90.0,
        min_velocity,
        max_velocity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONES: Stored = Stored {
        total: 4,
        group: 1,
        single: 0.0,
        evil: true,
        launcher: false,
        places: None,
    };

    fn walker(health: i32) -> Spawnee {
        Spawnee {
            made: Made::Walker,
            health,
            flies: false,
            moving_range: -1.0,
            ignore_cant_move: false,
            keeps_delays: false,
            size: 1,
        }
    }

    fn plan(times: i32, spawner: &Stored, spawnee: &Spawnee) -> Plan {
        Plan::new(&SpawnCurves::default(), times, spawner, spawnee, None)
    }

    #[test]
    fn small_enemies_come_fast_and_big_ones_slowly() {
        let small = plan(2, &ONES, &walker(60)).pace.unwrap();
        assert!((small.group_delay - 0.6).abs() < 0.01, "{small:?}");
        let big = plan(2, &ONES, &walker(1000)).pace.unwrap();
        assert!((big.group_delay - 10.0).abs() < 0.01, "{big:?}");
        // The level's own single delay is the least for ones, the most inside a group.
        let slow = Stored {
            single: 3.0,
            ..ONES
        };
        assert_eq!(plan(2, &slow, &walker(60)).pace.unwrap().min_delay, 3.0);
        let groups = Stored { group: 2, ..slow };
        assert!(plan(2, &groups, &walker(60)).pace.unwrap().min_delay < 1.0);
        let curves = SpawnCurves::default();
        assert_eq!(curves.single_delay(0.0, 2.0), 2.0);
        assert_eq!(curves.single_delay(30.0, 2.0), 1.0);
    }

    #[test]
    fn strong_enemies_and_long_spawners_are_multiplied_less() {
        assert_eq!(plan(4, &ONES, &walker(60)).times, 4);
        assert_eq!(plan(4, &ONES, &walker(2501)).times, 2);
        let long = Stored { total: 60, ..ONES };
        assert_eq!(plan(4, &long, &walker(60)).times, 2);
        assert_eq!(plan(2, &long, &walker(60)), Plan::NONE, "once is as stored");
        let flier = Spawnee {
            flies: true,
            ..walker(60)
        };
        assert_eq!(plan(4, &ONES, &flier).times, 2);
        assert_eq!(plan(1, &ONES, &walker(60)), Plan::NONE);
    }

    #[test]
    fn a_giant_is_kept_to_the_places_there_are() {
        let alive = |places| {
            let s = Stored { places, ..ONES };
            plan(2, &s, &walker(3000)).pace.unwrap().keep_alive
        };
        let places = |formation, markers| Some(Places { formation, markers });
        assert_eq!(alive(None), Some(1), "no formation: the stored group");
        assert_eq!(alive(places(Some(3), 0)), Some(3));
        assert_eq!(
            alive(places(None, 0)),
            Some(5),
            "a launcher: the curve's group"
        );
        assert_eq!(alive(places(None, 8)), Some(8), "never below the markers");
        assert_eq!(alive(places(Some(3), 2)), Some(3));
        // One made after the other is handed the fitted group too.
        let fitted = Stored {
            places: places(Some(7), 0),
            ..ONES
        };
        assert_eq!(plan(2, &fitted, &walker(60)).pace.unwrap().group, 7);
        assert_eq!(plan(2, &ONES, &walker(2400)).pace.unwrap().keep_alive, None);
    }

    #[test]
    fn only_who_may_leave_and_has_no_launcher_is_thrown() {
        assert!(plan(2, &ONES, &walker(60)).cone.is_some());
        let guard = Spawnee {
            moving_range: 0.0,
            ..walker(60)
        };
        let post = plan(2, &ONES, &guard);
        assert!(post.cone.is_none());
        assert_eq!(post.times, 1, "one guard to a post");
        let freed = Spawnee {
            ignore_cant_move: true,
            ..guard
        };
        assert_eq!(plan(2, &ONES, &freed).times, 2);
        assert!(plan(2, &ONES, &freed).cone.is_none());
        let launched = Stored {
            launcher: true,
            ..ONES
        };
        assert!(plan(2, &launched, &walker(60)).cone.is_none());
    }

    #[test]
    fn friends_turrets_and_scenery_keep_the_levels_numbers() {
        let friend = Stored {
            evil: false,
            ..ONES
        };
        assert_eq!(plan(3, &friend, &walker(60)), Plan::NONE);
        let of = |class: &str| Spawnee {
            made: Made::of_class(class),
            ..walker(60)
        };
        let turret = plan(3, &ONES, &of("CTurretCharacterEntity"));
        assert_eq!(
            turret,
            Plan {
                turret: true,
                ..Plan::NONE
            }
        );
        assert_eq!(
            plan(3, &friend, &of("CTurretCharacterEntity")),
            Plan::NONE,
            "a friend's turret keeps its waits"
        );
        let prop = plan(3, &ONES, &of("CPropEntity"));
        assert_eq!((prop.times, prop.pace), (3, None));
        assert_eq!(Made::of_class("SAircraftCharacterEntity"), Made::Aircraft);
        assert_eq!(plan(2, &ONES, &of("CRollingBallCharacterEntity")).times, 1);
    }
}
