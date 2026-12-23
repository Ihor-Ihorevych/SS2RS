//! How many enemies a level lets its spawners have alive at once under an **enemy multiplier**
//! (`ChapterMaxes.txt`, T09-788; `docs/re/mechanism-classes-world-info.md` sections 3 and 4).
//!
//! The file has a section per level, named like its `.wld`, with a line per chapter in the order the level goes
//! through them:
//!
//! ```text
//! "1_4_ApproachingCity"
//! {
//!   Chapter001 = "20";
//!   Chapter002 = "25";
//! }
//! ```
//!
//! What the original does with it, as read from its code:
//!
//! * the lines are matched with the chapters **by position**: a line whose name is not that chapter's gives
//!   `MISMATCH_LIMIT`, one whose number does not read gives `UNREADABLE_LIMIT`;
//! * a number is scaled by the session's "enemy max multiplier" option, a percentage (`percent`), and kept
//!   within 10 and 1,000;
//! * a section of a single line is not used, nor is the last line of any other;
//! * the index of the current chapter is never moved on, so the **first** line holds for the whole level. That
//!   looks like an oversight, but it is how the game plays: `1_4` never has more than 20.
//!
//! Without a usable line the limit is the current chapter's own, or 30
//! ([`crate::entities::GameplayWorld::set_level_spawn_limit`]).

use ss2_vfs::{Vfs, VfsPath};

/// Where the file is.
pub const CHAPTER_MAXES_PATH: &str = "Content/SeriousSam2/ChapterMaxes.txt";

/// What a line gives that names another chapter than the one at its position.
const MISMATCH_LIMIT: i32 = 40;
/// What a line gives whose number does not read.
const UNREADABLE_LIMIT: i32 = 30;
/// The least and the most a scaled number may be.
const SCALED: (i32, i32) = (10, 1000);
/// The least and the most the option may be, per cent; anything lower counts as not set.
const PERCENT: (i32, i32) = (50, 1000);

/// One line of a section: the chapter it names and its number, if that reads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    chapter: String,
    limit: Option<i32>,
}

/// The parsed file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChapterMaxes {
    levels: Vec<(String, Vec<Line>)>,
    /// The levels' `MIN_ENEMY_HEIGHT` and `MAX_ENEMY_HEIGHT` lines.
    heights: Vec<(String, Heights)>,
}

/// The least and the most height a level's section gives its spawned enemies, where it does.
type Heights = (Option<i32>, Option<i32>);

/// The limit a level's section gives, before the session's option scales it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LevelLimit {
    /// The first line's number.
    Scaled(i32),
    /// The first line names another chapter: the number is not scaled.
    Fixed(i32),
}

impl LevelLimit {
    /// How many enemies may be alive with the "enemy max multiplier" option at `option` per cent.
    #[must_use]
    pub fn at(self, option: i32) -> i32 {
        match self {
            Self::Scaled(limit) => {
                let scaled = i64::from(limit) * i64::from(percent(option)) / 100;
                scaled.clamp(i64::from(SCALED.0), i64::from(SCALED.1)) as i32
            }
            Self::Fixed(limit) => limit,
        }
    }
}

/// `sgp_iEnemyMaxMultiplier` as the limits use it: per cent, 100 when it is not set (below 50).
fn percent(option: i32) -> i32 {
    if option < PERCENT.0 {
        100
    } else {
        option.min(PERCENT.1)
    }
}

/// What is between the first two double quotes of `text`.
fn quoted(text: &str) -> Option<&str> {
    text.split('"').nth(1)
}

impl ChapterMaxes {
    /// Read the file `vfs` serves (a mod's, when one ships it); `None` when there is none.
    ///
    /// # Errors
    /// The file is there but cannot be read.
    pub fn read(vfs: &dyn Vfs) -> Result<Option<Self>, String> {
        let path = VfsPath::new(CHAPTER_MAXES_PATH).map_err(|e| e.to_string())?;
        if !vfs.exists(&path) {
            return Ok(None);
        }
        let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
        Ok(Some(Self::parse(&String::from_utf8_lossy(&bytes))))
    }

    /// Parse the text. Blank lines and `//` comments are passed over.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut levels: Vec<(String, Vec<Line>)> = Vec::new();
        let mut heights: Vec<(String, Heights)> = Vec::new();
        let mut name = None;
        let mut inside = false;
        for line in text.lines().map(str::trim) {
            match line {
                "" => {}
                _ if line.starts_with("//") => {}
                "{" => {
                    inside = name.is_some();
                    if let Some(name) = name.take() {
                        levels.push((name, Vec::new()));
                    }
                }
                "}" => inside = false,
                _ if inside => {
                    let Some((chapter, value)) = line.split_once('=') else {
                        continue;
                    };
                    let chapter = chapter.trim();
                    if chapter.ends_with("_ENEMY_HEIGHT") {
                        let height = quoted(value).and_then(|v| v.trim().parse().ok());
                        if let Some((level, _)) = levels.last() {
                            if heights.last().is_none_or(|(name, _)| name != level) {
                                heights.push((level.clone(), (None, None)));
                            }
                            if let Some((_, (min, max))) = heights.last_mut() {
                                match chapter {
                                    "MIN_ENEMY_HEIGHT" => *min = height,
                                    "MAX_ENEMY_HEIGHT" => *max = height,
                                    _ => {}
                                }
                            }
                        }
                        continue;
                    }
                    if let Some((_, lines)) = levels.last_mut() {
                        lines.push(Line {
                            chapter: chapter.to_owned(),
                            limit: quoted(value).and_then(|v| v.trim().parse().ok()),
                        });
                    }
                }
                _ => name = quoted(line).map(str::to_owned),
            }
        }
        Self { levels, heights }
    }

    /// The `MIN_ENEMY_HEIGHT` and `MAX_ENEMY_HEIGHT` of the level whose world is named `world`.
    #[must_use]
    pub fn enemy_heights(&self, world: &str) -> (Option<i32>, Option<i32>) {
        self.heights
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(world))
            .map_or((None, None), |&(_, heights)| heights)
    }

    /// The limit of the level whose world is named `world` and whose first chapter is `first_chapter`; `None`
    /// when the file has nothing usable for it.
    #[must_use]
    pub fn level_limit(&self, world: &str, first_chapter: &str) -> Option<LevelLimit> {
        let (_, lines) = self
            .levels
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(world))?;
        let [first, _, ..] = lines.as_slice() else {
            return None;
        };
        Some(if first.chapter == first_chapter {
            LevelLimit::Scaled(first.limit.unwrap_or(UNREADABLE_LIMIT))
        } else {
            LevelLimit::Fixed(MISMATCH_LIMIT)
        })
    }
}

/// The name of the world of the level `id`: its `.wld` without the extension. The game's own tables use it, and
/// in one level (`1_5_City_Suburbs`) it is not the folder's name, which the id is.
#[must_use]
pub fn world_name(vfs: &dyn Vfs, id: &str) -> String {
    ss2_vfs::levels::discover_levels(vfs)
        .ok()
        .and_then(|levels| {
            let level = levels.iter().find(|l| l.id.eq_ignore_ascii_case(id))?;
            let file = level.wld.file_name()?;
            Some(file.strip_suffix(".wld").unwrap_or(file).to_owned())
        })
        .unwrap_or_else(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "// limits\r\n\"One\"\r\n{\r\n  Chapter001 = \"20\";\r\n  Chapter002 = \"25\";\r\n  \
                        MIN_ENEMY_HEIGHT = \"-50\";\r\n}\r\n\r\n\"Alone\"\r\n{\r\n  Chapter001 = \"30\";\r\n}\r\n\
                        \"Odd\"\r\n{\r\n  Chapter01 = \"15\";\r\n  Chapter002 = \"15\";\r\n}\r\n\
                        \"Empty\"\r\n{\r\n  Chapter001 = \"\";\r\n  Chapter002 = \"15\";\r\n}\r\n";

    #[test]
    fn the_first_line_of_a_section_is_the_limit_of_the_whole_level() {
        let file = ChapterMaxes::parse(TEXT);
        let limit = |world, chapter| file.level_limit(world, chapter);
        assert_eq!(limit("one", "Chapter001"), Some(LevelLimit::Scaled(20)));
        assert_eq!(limit("Alone", "Chapter001"), None, "one line is not used");
        assert_eq!(limit("Odd", "Chapter001"), Some(LevelLimit::Fixed(40)));
        assert_eq!(limit("Empty", "Chapter001"), Some(LevelLimit::Scaled(30)));
        assert_eq!(limit("Two", "Chapter001"), None);
    }

    #[test]
    fn the_option_scales_a_limit_and_not_the_one_of_a_mismatch() {
        let scaled = LevelLimit::Scaled(25);
        for (option, limit) in [
            (-1, 25),
            (49, 25),
            (50, 12),
            (100, 25),
            (300, 75),
            (9000, 250),
        ] {
            assert_eq!(scaled.at(option), limit, "{option} %");
        }
        assert_eq!(LevelLimit::Scaled(15).at(50), 10, "never below ten");
        assert_eq!(LevelLimit::Scaled(500).at(1000), 1000, "never above");
        assert_eq!(LevelLimit::Fixed(40).at(300), 40);
    }

    #[test]
    fn a_level_is_looked_up_by_the_name_of_its_world() {
        let vfs = ss2_vfs::MemoryVfs::from_files([
            (
                "content/serioussam2/levels/a/1_5_suburbs/1_5_mdigbo.wld",
                &b""[..],
            ),
            (
                "content/serioussam2/levels/a/1_5_suburbs/x.nfo",
                &b"LEVEL\nNAME = \"S\"\n"[..],
            ),
        ])
        .unwrap();
        assert_eq!(world_name(&vfs, "1_5_Suburbs"), "1_5_mdigbo");
        assert_eq!(world_name(&vfs, "test_room"), "test_room");
    }

    #[test]
    fn every_first_line_of_the_install_names_the_first_chapter_of_its_level() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let file = ChapterMaxes::read(&vfs).unwrap().expect("the file");
        for (id, chapter, limit) in [
            ("1_4_ApproachingCity", "Chapter001", 20),
            ("1_5_City_Suburbs", "Chapter001", 35),
            ("7_2_City_Part_II", "Chapter008", 10),
            ("3_4_Chans_Palace", "ChapterInfo004a", 35),
        ] {
            let found = file.level_limit(&world_name(&vfs, id), chapter);
            assert_eq!(found, Some(LevelLimit::Scaled(limit)), "{id}");
        }
        assert_eq!(file.level_limit("1_3_Village", "Chapter001"), None);
    }

    #[test]
    fn a_levels_enemy_heights_are_read_and_are_no_chapter_lines() {
        let maxes = ChapterMaxes::parse(
            "\"Tower\"\n{\n  MIN_ENEMY_HEIGHT = \"-50\";\n  Chapter001 = \"20\";\n  MAX_ENEMY_HEIGHT = \"300\";\n}\n\"Plain\"\n{\n  Chapter001 = \"30\";\n}\n",
        );
        assert_eq!(maxes.enemy_heights("tower"), (Some(-50), Some(300)));
        assert_eq!(maxes.enemy_heights("Plain"), (None, None));
        assert_eq!(
            maxes.level_limit("Tower", "Chapter001"),
            None,
            "one chapter line"
        );
    }
}
