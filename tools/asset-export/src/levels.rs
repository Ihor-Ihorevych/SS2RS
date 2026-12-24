//! `asset-export levels`: what every level places, by class, and which of those classes the game
//! does not register (roadmap T11-016). The counting is [`ss2_game::census`]; this file only
//! writes it out.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{Value, json};
use ss2_game::census::{LevelCensus, census, class_totals};
use ss2_vfs::mount_install;

use crate::error::{ExportError, Result};

/// Spawn every level of the install in `dir`.
///
/// # Errors
/// [`ExportError::Read`] if the install cannot be opened or its levels cannot be listed.
pub fn census_of_install(dir: &Path) -> Result<Vec<LevelCensus>> {
    let fail = |e: &dyn std::fmt::Display| ExportError::read(dir.display(), e);
    let vfs = mount_install(dir).map_err(|e| fail(&e))?;
    census(&vfs).map_err(|e| fail(&e))
}

fn name(level: &LevelCensus) -> String {
    if level.group.is_empty() {
        level.id.clone()
    } else {
        format!("{}/{}", level.group, level.id)
    }
}

/// `{"levels": [..], "classes": [..], "totals": {..}}`.
pub fn to_json(levels: &[LevelCensus]) -> Value {
    let rows: Vec<Value> = levels
        .iter()
        .map(|l| match &l.counts {
            Ok(c) => json!({
                "level": name(l),
                "records": c.records,
                "refused": c.refused,
                "classes": c.per_class,
                "unregistered": c.unknown,
            }),
            Err(e) => json!({ "level": name(l), "error": e }),
        })
        .collect();
    let totals = class_totals(levels);
    let classes: Vec<Value> = totals
        .iter()
        .map(|(class, t)| {
            json!({
                "class": class,
                "records": t.records,
                "levels": t.levels,
                "registered": t.registered,
            })
        })
        .collect();
    let loaded = levels.iter().filter(|l| l.counts.is_ok()).count();
    let registered = totals.values().filter(|t| t.registered);
    json!({
        "levels": rows,
        "classes": classes,
        "totals": {
            "levels": levels.len(),
            "loaded": loaded,
            "classes": totals.len(),
            "classes_registered": registered.clone().count(),
            "records": totals.values().map(|t| t.records).sum::<usize>(),
            "records_registered": registered.map(|t| t.records).sum::<usize>(),
        },
    })
}

/// Each level with its counts by class (`*` marks an unregistered class), then the unregistered
/// classes over all levels, most records first, then the totals.
pub fn to_text(levels: &[LevelCensus]) -> String {
    let mut out = String::new();
    for level in levels {
        match &level.counts {
            Ok(c) => {
                let _ = writeln!(
                    out,
                    "{}: {} records, {} classes, {} unregistered, {} refused",
                    name(level),
                    c.records,
                    c.per_class.len(),
                    c.unknown.len(),
                    c.refused
                );
                for (class, n) in &c.per_class {
                    let mark = if c.unknown.contains_key(class) {
                        '*'
                    } else {
                        ' '
                    };
                    let _ = writeln!(out, "  {n:>6} {mark} {class}");
                }
            }
            Err(e) => {
                let _ = writeln!(out, "{}: does not load: {e}", name(level));
            }
        }
    }
    let totals = class_totals(levels);
    let mut unregistered: Vec<_> = totals.iter().filter(|(_, t)| !t.registered).collect();
    unregistered.sort_by(|a, b| b.1.records.cmp(&a.1.records).then(a.0.cmp(b.0)));
    let _ = writeln!(out, "\nunregistered classes (records, levels, class):");
    for (class, t) in unregistered {
        let _ = writeln!(out, "  {:>6} {:>4}  {class}", t.records, t.levels);
    }
    let t = &to_json(levels)["totals"];
    let _ = writeln!(
        out,
        "total: {} of {} levels load; {} of {} classes registered; {} of {} records of a registered class",
        t["loaded"],
        t["levels"],
        t["classes_registered"],
        t["classes"],
        t["records_registered"],
        t["records"]
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_game::census::ClassCounts;

    fn levels() -> Vec<LevelCensus> {
        let counts = ClassCounts {
            records: 3,
            per_class: [("CKnown".to_string(), 2), ("CNew".to_string(), 1)].into(),
            unknown: [("CNew".to_string(), 1)].into(),
            refused: 0,
        };
        vec![
            LevelCensus {
                group: "g".into(),
                id: "a".into(),
                counts: Ok(counts),
            },
            LevelCensus {
                group: String::new(),
                id: "b".into(),
                counts: Err("broken".into()),
            },
        ]
    }

    #[test]
    fn the_table_and_the_json_name_the_unregistered_classes_and_the_failed_levels() {
        let j = to_json(&levels());
        assert_eq!(
            j["totals"],
            json!({
                "levels": 2,
                "loaded": 1,
                "classes": 2,
                "classes_registered": 1,
                "records": 3,
                "records_registered": 2,
            })
        );
        assert_eq!(j["levels"][0]["unregistered"]["CNew"], 1);
        assert_eq!(j["levels"][1]["error"], "broken");

        let text = to_text(&levels());
        assert!(text.contains("g/a: 3 records"), "{text}");
        assert!(text.contains("     1 * CNew"), "{text}");
        assert!(text.contains("     2   CKnown"), "{text}");
        assert!(text.contains("b: does not load: broken"), "{text}");
        assert!(
            text.contains("1 of 2 levels load; 1 of 2 classes"),
            "{text}"
        );
    }
}
