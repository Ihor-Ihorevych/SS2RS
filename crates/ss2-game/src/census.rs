//! What each level of an install places and which of its classes the game does not register
//! (roadmap T11-016). Each level goes through [`GameplayWorld::spawn_level`], so the class list
//! is the game's own registry and not a second one.
//!
//! "Not registered" means the record is spawned as a placeholder. Some classes are left out on
//! purpose, and a registered class is not thereby complete.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use ss2_format_ep::EntityParams;
use ss2_sim::SpawnReport;
use ss2_vfs::levels::discover_levels;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use crate::enemy_attacks::{attacks_resolved, resolve_tables};
use crate::entities::GameplayWorld;
use crate::weapon_data::{load_weapon, weapon_named};
use crate::weapon_fire::{FireKind, fire_kind};

/// The entity records of one spawned level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClassCounts {
    /// Records in the world file.
    pub records: usize,
    /// Records per class name, placeholders included.
    pub per_class: BTreeMap<String, usize>,
    /// Records per class name the game does not register (spawned as placeholders).
    pub unknown: BTreeMap<String, usize>,
    /// Records the world refused.
    pub refused: usize,
}

impl From<&SpawnReport> for ClassCounts {
    fn from(r: &SpawnReport) -> Self {
        Self {
            records: r.entities.len(),
            per_class: r.per_class.clone(),
            unknown: r.unknown.clone(),
            refused: r.refused,
        }
    }
}

/// One level and what spawning it gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelCensus {
    /// The folder above the level's, such as `01_mdigbo` (may be empty).
    pub group: String,
    /// The level's folder name.
    pub id: String,
    /// The counts, or why the level did not load.
    pub counts: Result<ClassCounts, String>,
}

/// One class summed over the loaded levels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClassTotal {
    /// Records of the class.
    pub records: usize,
    /// Levels that place it.
    pub levels: usize,
    /// Whether the game registers it.
    pub registered: bool,
}

/// Every class the loaded levels place, by name.
pub fn class_totals(levels: &[LevelCensus]) -> BTreeMap<String, ClassTotal> {
    let mut out: BTreeMap<String, ClassTotal> = BTreeMap::new();
    for counts in levels.iter().filter_map(|l| l.counts.as_ref().ok()) {
        for (class, n) in &counts.per_class {
            let total = out.entry(class.clone()).or_insert(ClassTotal {
                registered: true,
                ..ClassTotal::default()
            });
            total.records += n;
            total.levels += 1;
            total.registered &= !counts.unknown.contains_key(class);
        }
    }
    out
}

/// Spawn one world file and count its records.
///
/// # Errors
/// The world could not be read, or reading it panicked.
pub fn count_level(wld_bytes: &[u8]) -> Result<ClassCounts, String> {
    catch_unwind(AssertUnwindSafe(|| {
        GameplayWorld::new()
            .spawn_level(wld_bytes)
            .map(|r| ClassCounts::from(&r))
            .map_err(|e| e.to_string())
    }))
    .unwrap_or_else(|_| Err("spawning the level panicked".to_string()))
}

/// Count every level of `vfs`, in [`discover_levels`] order. A level that does not load is a row
/// with its error, not a missing row.
///
/// # Errors
/// The levels could not be listed.
pub fn census(vfs: &dyn Vfs) -> ss2_core::error::Result<Vec<LevelCensus>> {
    Ok(discover_levels(vfs)?
        .into_iter()
        .map(|level| LevelCensus {
            counts: vfs
                .read(&level.wld)
                .map_err(|e| e.to_string())
                .and_then(|bytes| count_level(&bytes)),
            group: level.group,
            id: level.id,
        })
        .collect())
}

/// The retail game's parameter files (mods live in folders of their own).
const PARAMS_DIR: &str = "content/serioussam2/databases/entityparams";

/// The folders of the enemies' puppet files. The NPCs', the vehicles', the animals' and the cutscenes' are other
/// folders.
const ENEMY_DIRS: [&str; 4] = [
    "content/serioussam2/databases/puppets/enemies",
    "content/serioussam2/databases/puppets/bosses",
    "content/serioussam2/databases/puppets/turrets",
    "content/serioussam2/databases/puppets/bossturrets",
];

/// What of an install's weapons and enemies the engine can work (T11-012b).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Implemented {
    /// Weapons with a `<name>Weapon.ep` file.
    pub weapons: usize,
    /// Those the engine takes up (timing and model load) and fires (the shot's data loads).
    pub weapons_working: usize,
    /// Puppet parameter files with something to hit with.
    pub enemies: usize,
    /// Those with every attack resolved (`crate::enemy_attacks`).
    pub enemies_resolved: usize,
}

/// The stem of the weapon a parameter file is for; `None` for any other file. The circular saw's thrown blades
/// have a file named like a weapon's but are no weapon of their own.
fn weapon_stem(file: &str) -> Option<&str> {
    file.strip_suffix("weapon.ep")
        .filter(|stem| !stem.is_empty() && *stem != "circularsawblades")
}

/// Whether the weapon of files `stem` can be taken up and fired.
fn weapon_works(vfs: &dyn Vfs, stem: &str) -> bool {
    let Some(index) = weapon_named(stem) else {
        return false;
    };
    let shot = match fire_kind(index) {
        Some(FireKind::Hitscan) => {
            crate::hitscan_data::load_hitscan_for_weapon(vfs, index, false).is_ok()
        }
        Some(FireKind::Projectile) => {
            crate::projectile_data::load_projectile_for_weapon(vfs, index, false).is_ok()
        }
        Some(FireKind::Beam) => crate::beam_gun::load_beam_params(vfs, false).is_ok(),
        Some(FireKind::CircularSaw) => crate::circular_saw::load_saw_params(vfs, false).is_ok(),
        // The bomb launches nothing: paying for it is the whole shot.
        Some(FireKind::SeriousBomb) => true,
        None => false,
    };
    shot && load_weapon(vfs, index, false).is_ok()
}

/// Count the weapons and the enemies of `vfs` ([`Implemented`]).
///
/// # Errors
/// The folder of parameter files could not be listed.
pub fn implemented(vfs: &dyn Vfs) -> ss2_core::error::Result<Implemented> {
    let mut out = Implemented::default();
    for entry in vfs.list(&VfsPath::new(PARAMS_DIR)?)? {
        if let Some(stem) = weapon_stem(&entry.name) {
            out.weapons += 1;
            out.weapons_working += usize::from(weapon_works(vfs, stem));
        }
    }
    let mut dirs = Vec::new();
    for dir in ENEMY_DIRS {
        let dir = VfsPath::new(dir)?;
        if vfs.exists(&dir) {
            dirs.push(dir);
        }
    }
    while let Some(dir) = dirs.pop() {
        for entry in vfs.list(&dir)? {
            let path = VfsPath::new(&format!("{}/{}", dir.as_str(), entry.name))?;
            if entry.kind == EntryKind::Dir {
                dirs.push(path);
            } else if let Some(resolved) = enemy_resolved(vfs, &path) {
                out.enemies += 1;
                out.enemies_resolved += usize::from(resolved);
            }
        }
    }
    Ok(out)
}

/// `None`: not a puppet file with something to hit with. A file or record that cannot be read is an enemy that is
/// not resolved, so that a reader that breaks does not shrink the total.
fn enemy_resolved(vfs: &dyn Vfs, path: &VfsPath) -> Option<bool> {
    if !path.as_str().ends_with(".ep") {
        return None;
    }
    let Some(params) = vfs
        .read(path)
        .ok()
        .and_then(|bytes| EntityParams::from_bytes(&bytes).ok())
    else {
        return Some(false);
    };
    let record = params.root.find("pp_paPuppetAttack")?;
    let (Some(attack), Ok(tables)) = (record.as_object(), resolve_tables(vfs, path.as_str()))
    else {
        return Some(false);
    };
    attacks_resolved(attack, &tables)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(id: &str, per_class: &[(&str, usize)], unknown: &[&str]) -> LevelCensus {
        let per_class: BTreeMap<String, usize> = per_class
            .iter()
            .map(|(c, n)| ((*c).to_string(), *n))
            .collect();
        let report = SpawnReport {
            unknown: per_class
                .iter()
                .filter(|(c, _)| unknown.contains(&c.as_str()))
                .map(|(c, n)| (c.clone(), *n))
                .collect(),
            per_class,
            ..SpawnReport::default()
        };
        LevelCensus {
            group: "g".into(),
            id: id.into(),
            counts: Ok(ClassCounts::from(&report)),
        }
    }

    #[test]
    fn classes_are_summed_over_loaded_levels_and_keep_whether_they_are_registered() {
        let mut levels = vec![
            level("a", &[("CKnown", 2), ("CNew", 1)], &["CNew"]),
            level("b", &[("CKnown", 3)], &[]),
        ];
        levels.push(LevelCensus {
            group: "g".into(),
            id: "c".into(),
            counts: Err("broken".into()),
        });
        let totals = class_totals(&levels);
        assert_eq!(
            totals["CKnown"],
            ClassTotal {
                records: 5,
                levels: 2,
                registered: true
            }
        );
        assert_eq!(
            totals["CNew"],
            ClassTotal {
                records: 1,
                levels: 1,
                registered: false
            }
        );
        assert_eq!(totals.len(), 2);
    }

    #[test]
    fn a_weapon_is_counted_by_its_file_and_works_only_with_its_data() {
        assert_eq!(weapon_stem("coltweapon.ep"), Some("colt"));
        for other in [
            "coltweapon_dm.ep",
            "coltweaponrendering.ep",
            "beamgunweapon - copy.ep",
            "circularsawbladesweapon.ep",
            "comboweaponsitem.ep",
        ] {
            assert_eq!(weapon_stem(other), None, "{other}");
        }
        let vfs = ss2_vfs::MemoryVfs::from_files([
            (
                "content/serioussam2/databases/entityparams/coltweapon.ep",
                b"nonsense".as_slice(),
            ),
            (
                "content/serioussam2/databases/puppets/enemies/x.ep",
                b"nonsense",
            ),
        ])
        .unwrap();
        let counted = implemented(&vfs).unwrap();
        assert_eq!((counted.weapons, counted.weapons_working), (1, 0));
        // An enemy's file that cannot be read stays in the total.
        assert_eq!((counted.enemies, counted.enemies_resolved), (1, 0));
    }

    #[test]
    fn a_world_that_cannot_be_read_is_an_error_and_a_row() {
        assert!(count_level(b"nonsense").is_err());
        let vfs = ss2_vfs::MemoryVfs::from_files([
            (
                "content/serioussam2/levels/g/x/x.nfo",
                b"LEVEL\nNAME = \"x\"\n".as_slice(),
            ),
            ("content/serioussam2/levels/g/x/x.wld", b"nonsense"),
        ])
        .unwrap();
        let levels = census(&vfs).unwrap();
        assert_eq!(levels.len(), 1);
        assert!(levels[0].counts.is_err());
    }
}
