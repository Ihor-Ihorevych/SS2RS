//! The spawner tweak table (`spawnertweaks.rsc`, T09-345; `docs/re/mechanism-classes-spawner-tweaks.md`): a
//! per-level list of patches for named spawners, read from the game's (or a mod's) file through the session's
//! [`Vfs`].
//!
//! A table holds one entry per level; an entry holds *conditions* (which spawners: by the entity id of the
//! spawnee, by the spawnee's name, or by a box the spawnee stands in) and each condition holds *tweaks* (what to
//! change, one of 15 kinds). This module only reads the file and answers "which tweaks apply to this spawner";
//! [`crate::entities::GameplayWorld::apply_spawner_tweaks`] folds them into each spawner's setup.
//!
//! **What the original does with them (read, medium):** the tweaks are applied by the code that sets a spawner
//! up for a co-op multiplier, and that code is skipped when the session's enemy multiplier is below 2. A
//! single-player game therefore never meets a tweak, and the spawners there make exactly what the level stores;
//! here the folded tweaks are kept per spawner and only take effect when the player count scales the spawn counts
//! (see [`SpawnerTweakEffects`]). The hard-coded cases for the three arena levels are not part of this table; the world applies them itself (`GameplayWorld::set_arena_level`, T09-560: no multiplier for any spawner of `7_3` to `7_5`, which also keeps the level's delays).

use ss2_format_ep::{ParamObject, ParamValue};
use ss2_format_rsc::ResourceDatabase;
use ss2_vfs::{Vfs, VfsPath};

/// Where the table is.
pub const SPAWNER_TWEAKS_PATH: &str = "Content/SeriousSam2/Databases/spawnertweaks.rsc";

/// Which spawners a condition names.
#[derive(Clone, Debug, PartialEq)]
pub enum TweakOwner {
    /// The spawnee's entity ids (`ep_ulEntityIDVis` of the placed spawnee).
    Ids(Vec<i64>),
    /// The spawnee's own name (`en_idPuppet`: `BoneSnake`, `ZumZumFly`).
    Name(String),
    /// A box (whole units, min then max per axis x, y, z) the spawnee stands in.
    Location {
        /// `stl_iMinX`, `stl_iMinY`, `stl_iMinZ`.
        min: [f32; 3],
        /// `stl_iMaxX`, `stl_iMaxY`, `stl_iMaxZ`.
        max: [f32; 3],
    },
}

/// One tweak (the 15 kinds of the file; `CSpawnerTweakEnemySize`, which the file does not use, is left out).
#[derive(Clone, Debug, PartialEq)]
pub enum Tweak {
    /// 0: the multiplied count is scaled by this factor.
    Reduce(f32),
    /// 1: the spawner launches its spawnees in a random cone.
    RandomCone {
        /// `strc_fMinPitch`, degrees.
        min_pitch: f32,
        /// `strc_fMaxPitch`, degrees.
        max_pitch: f32,
        /// `strc_fAngleH`, degrees.
        angle_h: f32,
        /// `strc_fMinVelocity`.
        min_velocity: f32,
        /// `strc_fMaxVelocity`.
        max_velocity: f32,
    },
    /// 2: the spawn placement is replaced, and the launcher and spawn source links may be cleared.
    Placement {
        /// `stp_qvPlacement`, a quaternion (x, y, z, w) and a position.
        rotation: [f32; 4],
        /// The position.
        position: [f32; 3],
        /// `stp_bNullLauncher`.
        null_launcher: bool,
        /// `stp_bNullSpawnSource`.
        null_spawn_source: bool,
    },
    /// 3: the spawner is not multiplied by the player count.
    NoMulti,
    /// 4: the multiplied count is scaled by this factor.
    IncreaseMulti(f32),
    /// 5: the delays are replaced.
    ModifyDelays {
        /// `stmd_fMinDelay`.
        min_delay: f32,
        /// `stmd_fGroupDelay`.
        group_delay: f32,
        /// `stmd_fInitialDelay`.
        initial_delay: f32,
    },
    /// 6: the spawnee's "cannot move" handling is cleared.
    IgnoreCantMove,
    /// 7: the spawn position is raised by this many metres.
    IncreaseY(f32),
    /// 8: the spawnee's tactic links are cleared.
    NullTactics,
    /// 9: the spawnee's auto patrol flag is set from this.
    NoAutoPatrol(bool),
    /// 10: the spawnee's sense range.
    ChangeSenseRange(f32),
    /// 11: the spawnee's barrier collision mode (`BarrierCollision`).
    BarrierCollision(i64),
    /// 12: both patrol speeds of the spawnee.
    PatrolSpeed(f32),
    /// 13: the spawnee's threat sensitivity (`EThreatSensitivity`).
    ThreatSensitivity(i64),
    /// 14: the spawner ignores the chapter's maximum enemy count.
    IgnoreMax,
}

/// One condition with its tweaks, in file order.
#[derive(Clone, Debug, PartialEq)]
pub struct TweakCondition {
    /// The developer's note (no effect).
    pub reason: String,
    /// Which spawners.
    pub owner: TweakOwner,
    /// What to change, in order (a later tweak of the same member wins).
    pub tweaks: Vec<Tweak>,
}

/// The tweaks of one level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LevelTweaks {
    /// The conditions in file order.
    pub conditions: Vec<TweakCondition>,
}

/// The whole table: the conditions of every level named in the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnerTweakTable {
    levels: Vec<(String, LevelTweaks)>,
}

/// Why the table could not be read.
#[derive(Clone, Debug, PartialEq)]
pub enum TweakReadError {
    /// The file is missing or unreadable.
    File(String),
    /// The file does not parse.
    Parse(String),
    /// The root has no level list.
    Shape,
}

impl std::fmt::Display for TweakReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(e) => write!(f, "{SPAWNER_TWEAKS_PATH}: {e}"),
            Self::Parse(e) => write!(f, "{SPAWNER_TWEAKS_PATH} does not parse: {e}"),
            Self::Shape => write!(f, "{SPAWNER_TWEAKS_PATH}: no list of level tables"),
        }
    }
}

impl std::error::Error for TweakReadError {}

fn float(object: &ParamObject, name: &str) -> f32 {
    object
        .find(name)
        .and_then(ParamValue::as_f64)
        .unwrap_or(0.0) as f32
}

fn int(object: &ParamObject, name: &str) -> i64 {
    object.find(name).and_then(ParamValue::as_i64).unwrap_or(0)
}

/// A stored `QuatVect`: a structure of the quaternion's four floats and the position's three.
fn quat_vect(object: &ParamObject, name: &str) -> ([f32; 4], [f32; 3]) {
    let mut numbers = Vec::new();
    fn collect(value: &ParamValue, out: &mut Vec<f32>) {
        match value {
            ParamValue::Float(v) => out.push(*v as f32),
            ParamValue::Int(v) => out.push(*v as f32),
            ParamValue::Object(o) => o.members.iter().for_each(|m| collect(&m.value, out)),
            ParamValue::List(l) => l.iter().for_each(|v| collect(v, out)),
            _ => {}
        }
    }
    if let Some(v) = object.find(name) {
        collect(v, &mut numbers);
    }
    numbers.resize(7, 0.0);
    (
        [numbers[0], numbers[1], numbers[2], numbers[3]],
        [numbers[4], numbers[5], numbers[6]],
    )
}

fn tweak_of(object: &ParamObject) -> Option<Tweak> {
    Some(match object.class.as_str() {
        "CSpawnerTweakReduce" => Tweak::Reduce(float(object, "str_fMultiplier")),
        "CSpawnerTweakRandomCone" => Tweak::RandomCone {
            min_pitch: float(object, "strc_fMinPitch"),
            max_pitch: float(object, "strc_fMaxPitch"),
            angle_h: float(object, "strc_fAngleH"),
            min_velocity: float(object, "strc_fMinVelocity"),
            max_velocity: float(object, "strc_fMaxVelocity"),
        },
        "CSpawnerTweakPlacement" => {
            let (rotation, position) = quat_vect(object, "stp_qvPlacement");
            Tweak::Placement {
                rotation,
                position,
                null_launcher: int(object, "stp_bNullLauncher") != 0,
                null_spawn_source: int(object, "stp_bNullSpawnSource") != 0,
            }
        }
        "CSpawnerTweakNoMulti" => Tweak::NoMulti,
        "CSpawnerTweakIncreaseMulti" => Tweak::IncreaseMulti(float(object, "stim_fMultiplier")),
        "CSpawnerTweakModifyDelays" => Tweak::ModifyDelays {
            min_delay: float(object, "stmd_fMinDelay"),
            group_delay: float(object, "stmd_fGroupDelay"),
            initial_delay: float(object, "stmd_fInitialDelay"),
        },
        "CSpawnerTweakIgnoreCantMove" => Tweak::IgnoreCantMove,
        "CSpawnerTweakIncreaseY" => Tweak::IncreaseY(float(object, "stiy_fAddToY")),
        "CSpawnerTweakNullTactics" => Tweak::NullTactics,
        "CSpawnerTweakNoAutoPatrol" => Tweak::NoAutoPatrol(int(object, "stap_bAutoPatrol") != 0),
        "CSpawnerTweakChangeSenseRange" => {
            Tweak::ChangeSenseRange(float(object, "stcsr_fSenseRange"))
        }
        "CSpawnerTweakBarrierCollision" => {
            Tweak::BarrierCollision(int(object, "stb_bcBarrierCollision"))
        }
        "CSpawnerTweakPatrolSpeed" => Tweak::PatrolSpeed(float(object, "stms_fSpeed")),
        "CSpawnerTweakChangeThreatSensitivity" => {
            Tweak::ThreatSensitivity(int(object, "stts_tsThreatSensitivity"))
        }
        "CSpawnerTweakIgnoreMax" => Tweak::IgnoreMax,
        _ => return None,
    })
}

fn condition_of(object: &ParamObject) -> Option<TweakCondition> {
    let owner = match object.class.as_str() {
        "CSpawnerTweakConditionOwnerID" => TweakOwner::Ids(
            object
                .find("stoid_aiOwnerIDs")
                .and_then(ParamValue::as_list)?
                .iter()
                .filter_map(ParamValue::as_i64)
                .collect(),
        ),
        "CSpawnerTweakConditionOwnerName" => match object.find("sten_strOwnerName") {
            Some(ParamValue::Text(t) | ParamValue::Ident(t)) => TweakOwner::Name(t.clone()),
            _ => return None,
        },
        "CSpawnerTweakConditionLocation" => TweakOwner::Location {
            min: [
                float(object, "stl_iMinX"),
                float(object, "stl_iMinY"),
                float(object, "stl_iMinZ"),
            ],
            max: [
                float(object, "stl_iMaxX"),
                float(object, "stl_iMaxY"),
                float(object, "stl_iMaxZ"),
            ],
        },
        _ => return None,
    };
    let reason = match object.find("stc_strReason") {
        Some(ParamValue::Text(t)) => t.clone(),
        _ => String::new(),
    };
    let tweaks = object
        .find("stp_sttTweakType")
        .and_then(ParamValue::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(ParamValue::as_object)
        .filter_map(tweak_of)
        .collect();
    Some(TweakCondition {
        reason,
        owner,
        tweaks,
    })
}

impl SpawnerTweakTable {
    /// The table of a parsed `spawnertweaks.rsc`.
    ///
    /// # Errors
    /// [`TweakReadError::Shape`] when the root has no list of level tables.
    pub fn from_database(db: &ResourceDatabase) -> Result<Self, TweakReadError> {
        let levels = db
            .root
            .find("gstp_stpSpawnerTweaks")
            .and_then(ParamValue::as_list)
            .ok_or(TweakReadError::Shape)?;
        let levels = levels
            .iter()
            .filter_map(ParamValue::as_object)
            .filter_map(|level| {
                let name = match level.find("ctp_strLevelName") {
                    Some(ParamValue::Text(t)) => t.clone(),
                    _ => return None,
                };
                let conditions = level
                    .find("ctp_astcTweakCondition")
                    .and_then(ParamValue::as_list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(ParamValue::as_object)
                    .filter_map(condition_of)
                    .collect();
                Some((name, LevelTweaks { conditions }))
            })
            .collect();
        Ok(Self { levels })
    }

    /// The table of the `spawnertweaks.rsc` that `vfs` serves (a mod's, when one ships it).
    ///
    /// # Errors
    /// The file is missing, does not parse, or has no level tables.
    pub fn read(vfs: &dyn Vfs) -> Result<Self, TweakReadError> {
        let path =
            VfsPath::new(SPAWNER_TWEAKS_PATH).map_err(|e| TweakReadError::File(e.to_string()))?;
        let bytes = vfs
            .read(&path)
            .map_err(|e| TweakReadError::File(e.to_string()))?;
        let db = ResourceDatabase::from_bytes(&bytes)
            .map_err(|e| TweakReadError::Parse(e.to_string()))?;
        Self::from_database(&db)
    }

    /// The tweaks of `level` (the level's id or its world name; the case does not matter), empty for a level
    /// with no table.
    #[must_use]
    pub fn for_level(&self, level: &str) -> LevelTweaks {
        self.levels
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(level))
            .map(|(_, t)| t.clone())
            .unwrap_or_default()
    }

    /// How many tweaks the whole file holds.
    #[must_use]
    pub fn tweak_count(&self) -> usize {
        self.levels
            .iter()
            .flat_map(|(_, l)| &l.conditions)
            .map(|c| c.tweaks.len())
            .sum()
    }

    /// How many levels have a table.
    #[must_use]
    pub fn level_count(&self) -> usize {
        self.levels.len()
    }
}

/// What the tweaks that apply to one spawner come to, folded in file order (a later tweak of the same member
/// wins). Held by the spawner's setup; **in the original these act only when the session's enemy multiplier is
/// 2 or more** (module docs), which [`crate::entities::GameplayWorld`] honours when it starts the spawner.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SpawnerTweakEffects {
    /// `NoMulti`: the count is the stored count whatever the player count.
    pub no_multiplier: bool,
    /// `Reduce` or `IncreaseMulti`: a factor on the multiplied count (the last of them).
    pub multiplier_factor: Option<f32>,
    /// `RandomCone`: (min pitch, max pitch, angle H, min velocity, max velocity).
    pub cone: Option<[f32; 5]>,
    /// `ModifyDelays`: (min delay, group delay, initial delay).
    pub delays: Option<[f32; 3]>,
    /// `IncreaseY`.
    pub add_to_y: Option<f32>,
    /// `IgnoreMax`.
    pub ignore_max: bool,
    /// `Placement`: the replacing quaternion and position, and the two clear flags.
    pub placement: Option<([f32; 4], [f32; 3])>,
    /// `Placement`'s `stp_bNullLauncher`.
    pub null_launcher: bool,
    /// `Placement`'s `stp_bNullSpawnSource`.
    pub null_spawn_source: bool,
    /// `BarrierCollision`: the spawnee's barrier mode.
    pub barrier_collision: Option<i64>,
    /// `IgnoreCantMove`: a spawnee that may not leave its place is multiplied all the same.
    pub ignore_cant_move: bool,
    /// `NullTactics`: the spawnee starts without the tactic the level gave it.
    pub null_tactics: bool,
    /// `NoAutoPatrol`: whether the spawnee patrols by itself.
    pub auto_patrol: Option<bool>,
    /// `ChangeSenseRange`: how near a foe is sensed through walls, metres.
    pub sense_range: Option<f32>,
    /// `PatrolSpeed`: the spawnee's walking and turning speed on patrol, as factors.
    pub patrol_speed: Option<f32>,
    /// `ThreatSensitivity`: the level of the spawnee's senses.
    pub threat_sensitivity: Option<i64>,
}

impl SpawnerTweakEffects {
    /// Fold `tweaks` in order.
    pub fn fold(&mut self, tweaks: &[Tweak]) {
        for tweak in tweaks {
            match *tweak {
                Tweak::Reduce(f) | Tweak::IncreaseMulti(f) => self.multiplier_factor = Some(f),
                Tweak::RandomCone {
                    min_pitch,
                    max_pitch,
                    angle_h,
                    min_velocity,
                    max_velocity,
                } => {
                    self.cone = Some([min_pitch, max_pitch, angle_h, min_velocity, max_velocity]);
                }
                Tweak::Placement {
                    rotation,
                    position,
                    null_launcher,
                    null_spawn_source,
                } => {
                    self.placement = Some((rotation, position));
                    self.null_launcher |= null_launcher;
                    self.null_spawn_source |= null_spawn_source;
                }
                Tweak::NoMulti => self.no_multiplier = true,
                Tweak::ModifyDelays {
                    min_delay,
                    group_delay,
                    initial_delay,
                } => self.delays = Some([min_delay, group_delay, initial_delay]),
                Tweak::IncreaseY(y) => self.add_to_y = Some(y),
                Tweak::IgnoreMax => self.ignore_max = true,
                Tweak::BarrierCollision(mode) => self.barrier_collision = Some(mode),
                Tweak::IgnoreCantMove => self.ignore_cant_move = true,
                Tweak::NullTactics => self.null_tactics = true,
                Tweak::NoAutoPatrol(on) => self.auto_patrol = Some(on),
                Tweak::ChangeSenseRange(range) => self.sense_range = Some(range),
                Tweak::PatrolSpeed(speed) => self.patrol_speed = Some(speed),
                Tweak::ThreatSensitivity(level) => self.threat_sensitivity = Some(level),
            }
        }
    }

    /// Whether any tweak applied.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
#[path = "spawner_tweaks_tests.rs"]
mod tests;
