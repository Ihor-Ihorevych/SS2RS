//! Reading the difficulty table from the game's data (T09-031b): `ggp_gdGameDifficulties` of
//! `GlobalGameParameters.rsc`, one `CDifficultyParams` per level. The file is read through the
//! session's [`Vfs`], whose later archives win over earlier ones, so a mod that ships its own
//! `GlobalGameParameters.rsc` replaces the table this way (the original loads the same file the
//! same way). A file that is missing, does not parse or holds a value [`super::Modifiers`] refuses
//! leaves the session on [`DifficultyTable::PC`], with a warning: **Chosen** (the original has no
//! such failure path; it would not start).

use ss2_format_ep::ParamObject;
use ss2_format_rsc::ResourceDatabase;
use ss2_vfs::{Vfs, VfsPath};

use super::{DifficultyError, DifficultyTable, Field, RawModifiers};

/// Where the table is.
pub const GLOBAL_PARAMS_PATH: &str = "Content/SeriousSam2/Databases/GlobalGameParameters.rsc";
/// The PC table's member of `CGlobalGameParams`.
pub const PC_TABLE: &str = "ggp_gdGameDifficulties";
/// The Xbox table's member (reference only).
pub const XBOX_TABLE: &str = "ggp_gdGameDifficultiesXBox";
/// The members of `CGameDifficulties`, easiest level first.
const LEVEL_MEMBERS: [&str; 5] = [
    "gd_dpTourist",
    "gd_dpEasy",
    "gd_dpNormal",
    "gd_dpHard",
    "gd_dpSerious",
];

/// Why the table could not be read.
#[derive(Clone, Debug, PartialEq)]
pub enum TableReadError {
    /// The file is not there or could not be read.
    File(String),
    /// The file is not a resource database.
    Parse(String),
    /// A member the table needs is missing or has the wrong type (its name).
    Missing(String),
    /// A value the table refuses.
    Value(DifficultyError),
}

impl std::fmt::Display for TableReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(e) => write!(f, "{GLOBAL_PARAMS_PATH}: {e}"),
            Self::Parse(e) => write!(f, "{GLOBAL_PARAMS_PATH} does not parse: {e}"),
            Self::Missing(m) => write!(f, "{GLOBAL_PARAMS_PATH}: no usable `{m}`"),
            Self::Value(e) => write!(f, "{GLOBAL_PARAMS_PATH}: {e}"),
        }
    }
}

impl std::error::Error for TableReadError {}

/// One `CDifficultyParams` object as raw numbers.
fn row(object: &ParamObject, name: &str) -> Result<RawModifiers, TableReadError> {
    let row = object
        .find(name)
        .and_then(|v| v.as_object())
        .ok_or_else(|| TableReadError::Missing(name.to_owned()))?;
    let float = |field: Field| {
        row.find(field.member())
            .and_then(|v| v.as_f64())
            .ok_or_else(|| TableReadError::Missing(format!("{name}.{}", field.member())))
    };
    let flag = row
        .find(Field::HealthRecharging.member())
        .and_then(|v| v.as_i64())
        .ok_or_else(|| {
            TableReadError::Missing(format!("{name}.{}", Field::HealthRecharging.member()))
        })?;
    Ok(RawModifiers {
        enemy_health: float(Field::EnemyHealth)?,
        enemy_speed: float(Field::EnemySpeed)?,
        think_frequency: float(Field::ThinkFrequency)?,
        player_damage: float(Field::PlayerDamage)?,
        health_recharging: flag,
        initial_delay: float(Field::InitialDelay)?,
        auto_aim: float(Field::AutoAim)?,
    })
}

impl DifficultyTable {
    /// The `CGameDifficulties` member `member` ([`PC_TABLE`] or [`XBOX_TABLE`]) of a parsed
    /// `GlobalGameParameters.rsc`.
    ///
    /// # Errors
    /// A missing member or level, or a value [`DifficultyTable::from_raw`] refuses.
    pub fn from_database(db: &ResourceDatabase, member: &str) -> Result<Self, TableReadError> {
        let tables = db
            .root
            .find(member)
            .and_then(|v| v.as_object())
            .ok_or_else(|| TableReadError::Missing(member.to_owned()))?;
        let mut rows = [None; 5];
        for (slot, name) in rows.iter_mut().zip(LEVEL_MEMBERS) {
            *slot = Some(row(tables, name)?);
        }
        Self::from_raw(rows.map(|r| r.expect("every level was read above")))
            .map_err(TableReadError::Value)
    }

    /// The PC table of the `GlobalGameParameters.rsc` that `vfs` serves (a mod's, when one ships
    /// it; module docs).
    ///
    /// # Errors
    /// The file is missing or unreadable, or [`Self::from_database`] refuses it.
    pub fn read(vfs: &dyn Vfs) -> Result<Self, TableReadError> {
        let path =
            VfsPath::new(GLOBAL_PARAMS_PATH).map_err(|e| TableReadError::File(e.to_string()))?;
        let bytes = vfs
            .read(&path)
            .map_err(|e| TableReadError::File(e.to_string()))?;
        let db = ResourceDatabase::from_bytes(&bytes)
            .map_err(|e| TableReadError::Parse(e.to_string()))?;
        Self::from_database(&db, PC_TABLE)
    }

    /// [`Self::read`], or [`Self::PC`] with a warning when it fails (module docs).
    #[must_use]
    pub fn read_or_pc(vfs: &dyn Vfs) -> Self {
        Self::read(vfs).unwrap_or_else(|e| {
            tracing::warn!("difficulty table: {e}; using the built-in PC table");
            Self::PC
        })
    }
}
