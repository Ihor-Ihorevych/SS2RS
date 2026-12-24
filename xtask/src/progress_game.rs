//! The game part of `cargo xtask progress` (roadmap T11-012b): counts measured on an install by
//! `asset-export numbers` and committed by hand to `docs/progress-game.tsv`, one row per
//! measurement. CI has no game data, so nothing here reads any.

use std::fmt::Write as _;

/// The committed file, from the repository root.
pub const FILE: &str = "docs/progress-game.tsv";

/// The columns after `date`, in file order.
pub const COLUMNS: [&str; 14] = [
    "file_types",
    "file_types_loading",
    "files",
    "files_loaded",
    "levels",
    "levels_loaded",
    "classes",
    "classes_registered",
    "records",
    "records_registered",
    "weapons",
    "weapons_working",
    "enemies",
    "enemies_resolved",
];

/// What each pair of [`COLUMNS`] (the whole, then the part) says.
const LINES: [&str; 7] = [
    "File types with a reader where every file loads",
    "Files of a type with a reader that load",
    "Levels that load",
    "Entity classes of the levels that the game registers",
    "Entity records of a registered class",
    "Weapons that can be taken up and fired",
    "Enemy parameter files with every attack resolved",
];

/// One measurement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measurement {
    /// When it was taken (`YYYY-MM-DD`).
    pub date: String,
    /// The counts, in [`COLUMNS`] order.
    pub counts: [usize; 14],
}

/// Read the file: `#` comments, the header line, then tab-separated rows, oldest first.
///
/// # Errors
/// A header that is not the expected one, a row with the wrong number of fields or a count that
/// is not a number, a part larger than its whole, or no row at all.
pub fn parse(text: &str) -> Result<Vec<Measurement>, String> {
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.starts_with('#') && !l.trim().is_empty());
    let header = lines.next().map(|(_, l)| l.split('\t').collect::<Vec<_>>());
    let expected: Vec<&str> = std::iter::once("date").chain(COLUMNS).collect();
    if header.as_ref() != Some(&expected) {
        return Err(format!("{FILE}: the header must be {}", expected.join(" ")));
    }
    let mut rows = Vec::new();
    for (at, line) in lines {
        let bad = |why: &str| format!("{FILE}:{}: {why}", at + 1);
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != expected.len() {
            return Err(bad("wrong number of fields"));
        }
        let mut counts = [0; 14];
        for (n, field) in counts.iter_mut().zip(&fields[1..]) {
            *n = field.parse().map_err(|_| bad("a count is not a number"))?;
        }
        if counts
            .as_chunks::<2>()
            .0
            .iter()
            .any(|[all, part]| part > all)
        {
            return Err(bad("a part is larger than its whole"));
        }
        rows.push(Measurement {
            date: fields[0].to_string(),
            counts,
        });
    }
    if rows.is_empty() {
        return Err(format!("{FILE}: no measurement"));
    }
    Ok(rows)
}

fn percent(part: usize, all: usize) -> usize {
    (part * 100).checked_div(all).unwrap_or(0)
}

/// The Markdown section: the latest measurement and, with two or more, the change since the one
/// before it. `None`: not measured.
pub fn render_markdown(rows: Option<&[Measurement]>) -> String {
    let mut s = String::from("\n## The game\n\n");
    let Some((last, earlier)) = rows.and_then(<[Measurement]>::split_last) else {
        s.push_str("Not measured.\n");
        return s;
    };
    let before = earlier.last();
    let _ = writeln!(
        s,
        "Measured on an install on {} (`asset-export numbers`); committed by hand, not measured in CI.\n",
        last.date
    );
    for (i, label) in LINES.iter().enumerate() {
        let (all, part) = (last.counts[2 * i], last.counts[2 * i + 1]);
        let change = before.map_or_else(String::new, |b| {
            format!(
                " (on {}: {} of {})",
                b.date,
                b.counts[2 * i + 1],
                b.counts[2 * i]
            )
        });
        let _ = writeln!(
            s,
            "- {label}: **{part} of {all}** ({} %){change}",
            percent(part, all)
        );
    }
    s
}

/// `report` (the JSON of the roadmap part) with a `"game"` member: the latest measurement, or
/// `null`.
pub fn add_to_json(report: &str, rows: Option<&[Measurement]>) -> String {
    let game = rows.and_then(<[Measurement]>::last).map_or_else(
        || "null".to_string(),
        |m| {
            let counts: Vec<String> = COLUMNS
                .iter()
                .zip(m.counts)
                .map(|(name, n)| format!("\"{name}\":{n}"))
                .collect();
            let date: String = m
                .date
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '-')
                .collect();
            format!("{{\"date\":\"{date}\",{}}}", counts.join(","))
        },
    );
    let body = report.trim_end().strip_suffix('}').unwrap_or(report);
    format!("{body},\"game\":{game}}}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rows: &[&str]) -> String {
        let mut s = format!("# counts\ndate\t{}\n", COLUMNS.join("\t"));
        for r in rows {
            s.push_str(&r.replace(' ', "\t"));
            s.push('\n');
        }
        s
    }

    #[test]
    fn the_latest_measurement_is_shown_with_the_one_before() {
        let rows = parse(&file(&[
            "2026-01-01 4 2 10 8 3 1 8 4 100 50 4 1 9 5",
            "2026-02-01 4 3 10 9 3 2 8 6 100 75 4 3 9 9",
        ]))
        .unwrap();
        let md = render_markdown(Some(&rows));
        assert!(
            md.contains("- Levels that load: **2 of 3** (66 %) (on 2026-01-01: 1 of 3)"),
            "{md}"
        );
        assert!(
            md.contains("Entity records of a registered class: **75 of 100** (75 %)"),
            "{md}"
        );
        let json = add_to_json("{\"a\":1}\n", Some(&rows));
        assert!(
            json.starts_with("{\"a\":1,\"game\":{\"date\":\"2026-02-01\",\"file_types\":4,"),
            "{json}"
        );
        assert!(json.ends_with("\"enemies_resolved\":9}}\n"), "{json}");
    }

    #[test]
    fn without_a_file_the_report_says_not_measured() {
        assert!(render_markdown(None).contains("Not measured."));
        assert_eq!(
            add_to_json("{\"a\":1}\n", None),
            "{\"a\":1,\"game\":null}\n"
        );
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        assert!(parse("date\tlevels\n").is_err());
        assert!(parse(&file(&[])).is_err());
        assert!(parse(&file(&["2026-01-01 4 2"])).is_err());
        assert!(parse(&file(&["2026-01-01 4 x 10 8 3 1 8 4 100 50 4 1 9 5"])).is_err());
        assert!(
            parse(&file(&["2026-01-01 4 5 10 8 3 1 8 4 100 50 4 1 9 5"])).is_err(),
            "more types load than there are"
        );
    }

    #[test]
    fn the_committed_numbers_parse() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(FILE);
        parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    }
}
