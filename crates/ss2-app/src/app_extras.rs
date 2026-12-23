//! The movies of the Extras page (T10-091): the opening, those every level names in the campaign's order, the ending
//! with the credits, and whatever else the install has.
//!
//! The original's Extras page has "Credits" and "Special Thanks" buttons that both start its trailer, and a movie
//! browser of two pages (episode, then movie). Here one list has them all, by level; the credits are in the ending.

use ss2_ui::slot_screen::SlotEntry;
use ss2_vfs::{EntryKind, VfsPath};

use super::LevelMovies;
use crate::play::Levels;

/// The folder of the movies.
const FOLDER: &str = "Content/SeriousSam2/Movies/NTSC";

/// The movies that belong to no level: the file, what it is, and whether it comes before the levels'.
const OTHERS: [(&str, &str, bool); 4] = [
    ("boot", "OPENING", true),
    ("end", "ENDING AND CREDITS", false),
    ("demo_01", "TRAILER", false),
    ("demo_02", "TRAILER 2", false),
];

/// The file of `path` without its folder and extension, in lower case.
fn stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let name = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    name.to_ascii_lowercase()
}

/// Every movie there is to see in `levels`' install.
pub(crate) fn movie_list(levels: &Levels) -> Vec<SlotEntry> {
    let files: Vec<String> = levels
        .vfs()
        .and_then(|vfs| vfs.list(&VfsPath::new(FOLDER).ok()?).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind == EntryKind::File && e.name.ends_with(".ogv"))
        .map(|e| e.name)
        .collect();
    let named = levels
        .entries()
        .into_iter()
        .map(|l| (levels.movies_of(&l.id), l.id, l.label))
        .collect();
    listed(&files, named)
}

/// The list for the movie files `files` and the levels `(movies, id, name)`.
fn listed(files: &[String], levels: Vec<(LevelMovies, String, String)>) -> Vec<SlotEntry> {
    let mut left: Vec<String> = files.iter().map(|f| stem(f)).collect();
    left.sort();
    let all = left.clone();
    let mut out = Vec::new();
    // Adds a movie that is there and not listed yet.
    let mut add = |movie: &str, name: &str, what: &str, level: &str| {
        let Some(at) = left.iter().position(|f| *f == stem(movie)) else {
            return;
        };
        let file = format!("{FOLDER}/{}.ogv", left.remove(at));
        let mut entry = SlotEntry::new(&file, name, level, &what.to_uppercase());
        entry.age = what.to_string();
        out.push(entry);
    };
    for (file, name, _) in OTHERS.iter().filter(|o| o.2) {
        add(file, name, "", "");
    }
    for (movies, id, name) in &levels {
        for (movie, what) in [
            (&movies.episode, "episode"),
            (&movies.intro, "intro"),
            (&movies.outro, "outro"),
        ] {
            if let Some(movie) = movie {
                add(movie, name, what, id);
            }
        }
    }
    for (file, name, _) in OTHERS.iter().filter(|o| !o.2) {
        add(file, name, "", "");
    }
    // The rest (the medallions between the episodes), by file name.
    for file in &all {
        add(file, &file.replace('_', " ").to_uppercase(), "", "");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_movies_are_listed_in_the_order_of_the_story() {
        let files = [
            "1_1_intro.ogv",
            "1_1_outro.ogv",
            "boot.ogv",
            "demo_01.ogv",
            "end.ogv",
            "episode_1.ogv",
            "medallion_1.ogv",
        ];
        let movie = |name: &str| Some(format!("Content/SeriousSam2/Movies/NTSC/{name}.ogv"));
        let jungle = LevelMovies {
            episode: movie("Episode_1"),
            intro: movie("1_1_INTRO"),
            outro: movie("1_1_OUTRO"),
        };
        // Its movie is not in the install.
        let lost = LevelMovies {
            intro: movie("9_9_INTRO"),
            ..LevelMovies::default()
        };
        let list = listed(
            &files.map(String::from),
            vec![
                (jungle, "1_1_jungle".into(), "Jungle".into()),
                (lost, "9_9".into(), "Lost".into()),
            ],
        );
        let shown: Vec<(&str, &str)> = list
            .iter()
            .map(|e| (e.name.as_str(), e.age.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("OPENING", ""),
                ("Jungle", "episode"),
                ("Jungle", "intro"),
                ("Jungle", "outro"),
                ("ENDING AND CREDITS", ""),
                ("TRAILER", ""),
                ("MEDALLION 1", ""),
            ]
        );
        assert_eq!(list[1].level_id, "1_1_jungle", "its picture is the level's");
        assert_eq!(
            list[1].file,
            "Content/SeriousSam2/Movies/NTSC/episode_1.ogv"
        );
    }
}
