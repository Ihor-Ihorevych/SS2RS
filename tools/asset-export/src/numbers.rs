//! `asset-export numbers`: the counts of `coverage` and `levels` as one row of
//! `docs/progress-game.tsv` (roadmap T11-012b). Counts only: no name, path or message of the
//! game is in it.

use serde_json::Value;

/// The header of `docs/progress-game.tsv`.
pub const HEADER: &str = "date\tfile_types\tfile_types_loading\tfiles\tfiles_loaded\tlevels\tlevels_loaded\tclasses\tclasses_registered\trecords\trecords_registered";

/// One row from the JSON of [`crate::coverage::Coverage::to_json`] and of
/// [`crate::levels::to_json`]. A file type is one with a reader; it "loads" when no file of it
/// failed.
pub fn row(date: &str, coverage: &Value, levels: &Value) -> String {
    let count = |v: &Value| v.as_u64().unwrap_or(0);
    let types: Vec<&Value> = coverage["types"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| !t["loader"].is_null())
        .collect();
    let totals = &levels["totals"];
    let numbers = [
        types.len() as u64,
        types.iter().filter(|t| count(&t["failed"]) == 0).count() as u64,
        count(&coverage["totals"]["with_loader"]),
        count(&coverage["totals"]["loaded"]),
        count(&totals["levels"]),
        count(&totals["loaded"]),
        count(&totals["classes"]),
        count(&totals["classes_registered"]),
        count(&totals["records"]),
        count(&totals["records_registered"]),
    ];
    let mut out = date.to_string();
    for n in numbers {
        out.push('\t');
        out.push_str(&n.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_row_has_one_count_for_each_column() {
        let coverage = json!({
            "types": [
                { "type": "a", "loader": "x", "failed": 0 },
                { "type": "b", "loader": "y", "failed": 2 },
                { "type": "c", "loader": null, "failed": 0 },
            ],
            "totals": { "with_loader": 7, "loaded": 5 },
        });
        let levels = json!({ "totals": {
            "levels": 3, "loaded": 2, "classes": 9, "classes_registered": 8,
            "records": 100, "records_registered": 60,
        } });
        let row = row("2026-01-02", &coverage, &levels);
        assert_eq!(row, "2026-01-02\t2\t1\t7\t5\t3\t2\t9\t8\t100\t60");
        assert_eq!(row.split('\t').count(), HEADER.split('\t').count());
    }
}
