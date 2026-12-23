//! T10-155: what each finished level took, kept with the profile's saves, and the two numbers of a
//! save's list worked out from it (`docs/re/chapter-restore-players.md` section 5a): the whole
//! playing time and the high score over all levels.
//!
//! Stand-in: the original keeps the records in its signed profile file; ours is a small text file in
//! the profile's save folder.

use std::collections::BTreeMap;
use std::path::Path;

use ss2_game::save_game::SaveTotals;

/// The file in a profile's save folder.
const FILE: &str = "level_records.toml";

/// One record per level id: the last finished result, not the best.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LevelRecords(BTreeMap<String, SaveTotals>);

impl LevelRecords {
    /// The records of `dir`. A missing or damaged file has none.
    pub(crate) fn load(dir: &Path) -> Self {
        let Some(table) = std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
        else {
            return Self::default();
        };
        let record = |value: &toml::Value| {
            let number = |key: &str| value.get(key).and_then(toml::Value::as_integer);
            Some(SaveTotals {
                seconds: u32::try_from(number("seconds")?).ok()?,
                score: number("score")?,
            })
        };
        Self(
            table
                .iter()
                .filter_map(|(id, value)| Some((id.clone(), record(value)?)))
                .collect(),
        )
    }

    /// Replace the record of the level `id` by `finished` (its playing time, and its score with the
    /// bonuses) and write the file.
    pub(crate) fn finish(dir: &Path, id: &str, finished: SaveTotals) -> std::io::Result<()> {
        let mut records = Self::load(dir);
        records.0.insert(id.to_string(), finished);
        let table: toml::Table = records
            .0
            .iter()
            .map(|(id, r)| {
                let mut record = toml::Table::new();
                record.insert("seconds".into(), i64::from(r.seconds).into());
                record.insert("score".into(), r.score.into());
                (id.clone(), record.into())
            })
            .collect();
        std::fs::create_dir_all(dir)?;
        let partial = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&partial, table.to_string())?;
        std::fs::rename(partial, dir.join(FILE))
    }

    /// The numbers of a save made in the level `id`: `running` is that level as its current chapter
    /// began (it counts while the level has no record), `current` the game now. Each number is the
    /// larger of the sum over the levels and the current one.
    pub(crate) fn totals(&self, id: &str, running: SaveTotals, current: SaveTotals) -> SaveTotals {
        let running = (!self.0.contains_key(id)).then_some(running);
        let all = self.0.values().copied().chain(running);
        let sum = all.fold(SaveTotals::default(), |sum, r| SaveTotals {
            seconds: sum.seconds.saturating_add(r.seconds),
            score: sum.score.saturating_add(r.score),
        });
        SaveTotals {
            seconds: sum.seconds.max(current.seconds),
            score: sum.score.max(current.score),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn of(seconds: u32, score: i64) -> SaveTotals {
        SaveTotals { seconds, score }
    }

    #[test]
    fn the_totals_add_the_finished_levels_to_the_running_one() {
        let dir = std::env::temp_dir().join(format!("ss2-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(LevelRecords::load(&dir), LevelRecords::default());
        LevelRecords::finish(&dir, "one", of(900, 100)).unwrap();
        // A level finished again replaces its record, also with a worse one.
        LevelRecords::finish(&dir, "one", of(600, 50)).unwrap();
        LevelRecords::finish(&dir, "two", of(400, 70)).unwrap();
        let records = LevelRecords::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        // In a level with no record, what it had at the chapter's start counts.
        assert_eq!(
            records.totals("three", of(200, 30), of(300, 40)),
            of(1200, 150)
        );
        // In one that has a record, only the records do.
        assert_eq!(
            records.totals("two", of(200, 30), of(300, 40)),
            of(1000, 120)
        );
        // The current game, when it is larger.
        assert_eq!(
            records.totals("two", of(0, 0), of(5000, 900)),
            of(5000, 900)
        );
    }
}
