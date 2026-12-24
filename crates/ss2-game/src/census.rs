//! What each level of an install places and which of its classes the game does not register
//! (roadmap T11-016). Each level goes through [`GameplayWorld::spawn_level`], so the class list
//! is the game's own registry and not a second one.
//!
//! "Not registered" means the record is spawned as a placeholder. Some classes are left out on
//! purpose, and a registered class is not thereby complete.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use ss2_sim::SpawnReport;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

use crate::entities::GameplayWorld;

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
