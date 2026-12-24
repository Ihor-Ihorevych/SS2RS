//! The movies of the Extras page (T10-091): the opening, those every level names in the campaign's order, the ending
//! with the credits, and whatever else the install has.
//!
//! The original's Extras page has "Credits" and "Special Thanks" buttons that both start its trailer, and a movie
//! browser of two pages, which this is (T10-157): the episodes, then an episode's movies by level. The movies of no
//! level are beside the episodes; the credits are in the ending, which the last episode (`SIRIUS`) holds.
//! Stand-in: every movie is there to see, the original locks those of levels not yet played.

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

/// What the entry of an episode carries instead of a movie's file.
const EPISODE: &str = "episode:";

/// A level as the list needs it.
struct Level {
    movies: LevelMovies,
    id: String,
    name: String,
    /// The episode's folder and name.
    episode: Option<(String, String)>,
}

/// The two pages of the movie browser.
struct Pages {
    /// The episodes, and the movies of none.
    top: Vec<SlotEntry>,
    /// Each episode's folder and movies.
    episodes: Vec<(String, Vec<SlotEntry>)>,
}

/// The folder of the episode an entry of the list stands for.
pub(crate) fn episode_of_entry(entry: &str) -> Option<&str> {
    entry.strip_prefix(EPISODE)
}

/// The first page of the movies of `levels`' install.
pub(crate) fn movie_list(levels: &Levels) -> Vec<SlotEntry> {
    pages_of(levels).top
}

/// The movies of the episode in `folder`.
pub(crate) fn episode_movies(levels: &Levels, folder: &str) -> Vec<SlotEntry> {
    let mut episodes = pages_of(levels).episodes.into_iter();
    episodes
        .find(|(f, _)| f == folder)
        .map_or_else(Vec::new, |(_, movies)| movies)
}

fn pages_of(levels: &Levels) -> Pages {
    let files: Vec<String> = levels
        .vfs()
        .and_then(|vfs| vfs.list(&VfsPath::new(FOLDER).ok()?).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind == EntryKind::File && e.name.ends_with(".ogv"))
        .map(|e| e.name)
        .collect();
    let named = levels
        .shown_entries()
        .into_iter()
        .map(|l| Level {
            movies: levels.movies_of(&l.id),
            episode: levels.episode_of(&l.id),
            id: l.id,
            name: l.label,
        })
        .collect();
    listed(&files, named)
}

/// The pages for the movie files `files` and the levels of the install.
fn listed(files: &[String], levels: Vec<Level>) -> Pages {
    let mut left: Vec<String> = files.iter().map(|f| stem(f)).collect();
    left.sort();
    let all = left.clone();
    // A movie that is there and not listed yet, once.
    let mut take = |movie: &str, name: &str, what: &str, level: &str| {
        let at = left.iter().position(|f| *f == stem(movie))?;
        let file = format!("{FOLDER}/{}.ogv", left.remove(at));
        let mut entry = SlotEntry::new(&file, name, level, &what.to_uppercase());
        entry.age = what.to_string();
        Some(entry)
    };
    let mut top = Vec::new();
    for (file, name, _) in OTHERS.iter().filter(|o| o.2) {
        top.extend(take(file, name, "", ""));
    }
    let mut episodes: Vec<(String, String, String, Vec<SlotEntry>)> = Vec::new();
    for level in &levels {
        let page = level.episode.as_ref().map(|(folder, name)| {
            let known = episodes.iter().position(|e| e.0 == *folder);
            known.unwrap_or_else(|| {
                episodes.push((folder.clone(), name.clone(), level.id.clone(), Vec::new()));
                episodes.len() - 1
            })
        });
        for (movie, what) in [
            (&level.movies.episode, "episode"),
            (&level.movies.intro, "intro"),
            (&level.movies.outro, "outro"),
        ] {
            let Some(movie) = movie else { continue };
            let entry = take(movie, &level.name, what, &level.id);
            match page {
                Some(at) => episodes[at].3.extend(entry),
                None => top.extend(entry),
            }
        }
    }
    let last = episodes
        .iter_mut()
        .find(|e| e.1.eq_ignore_ascii_case("SIRIUS"));
    let mut last = last.map(|e| &mut e.3);
    for (file, name, _) in OTHERS.iter().filter(|o| !o.2) {
        let entry = take(file, name, "", "");
        match &mut last {
            Some(page) if *file == "end" => page.extend(entry),
            _ => top.extend(entry),
        }
    }
    // The rest (the medallions between the episodes), by file name.
    for file in &all {
        top.extend(take(file, &file.replace('_', " ").to_uppercase(), "", ""));
    }
    // The episodes go after what comes before the game, those with a movie.
    let before = top
        .iter()
        .take_while(|e| OTHERS.iter().any(|o| o.2 && o.1 == e.name))
        .count();
    let entries: Vec<SlotEntry> = episodes
        .iter()
        .filter(|e| !e.3.is_empty())
        .map(|(folder, name, first, _)| {
            SlotEntry::new(&format!("{EPISODE}{folder}"), name, first, "EPISODE")
        })
        .collect();
    top.splice(before..before, entries);
    Pages {
        top,
        episodes: episodes.into_iter().map(|e| (e.0, e.3)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_movies_are_listed_by_episode_in_the_order_of_the_story() {
        let files = [
            "1_1_intro.ogv",
            "1_1_outro.ogv",
            "7_1_intro.ogv",
            "boot.ogv",
            "demo_01.ogv",
            "end.ogv",
            "episode_1.ogv",
            "medallion_1.ogv",
        ];
        let movie = |name: &str| Some(format!("Content/SeriousSam2/Movies/NTSC/{name}.ogv"));
        let level = |movies, id: &str, name: &str, episode: &str| Level {
            movies,
            id: id.into(),
            name: name.into(),
            episode: Some((format!("Levels/{episode}"), episode.into())),
        };
        let jungle = LevelMovies {
            episode: movie("Episode_1"),
            intro: movie("1_1_INTRO"),
            outro: movie("1_1_OUTRO"),
        };
        let uptown = LevelMovies {
            intro: movie("7_1_INTRO"),
            ..LevelMovies::default()
        };
        // Its movie is not in the install: its episode is not offered.
        let lost = LevelMovies {
            intro: movie("9_9_INTRO"),
            ..LevelMovies::default()
        };
        let pages = listed(
            &files.map(String::from),
            vec![
                level(jungle, "1_1_jungle", "Jungle", "M'DIGBO"),
                level(uptown, "7_1", "Uptown", "SIRIUS"),
                level(lost, "9_9", "Lost", "NOWHERE"),
            ],
        );
        let shown = |list: &[SlotEntry]| -> Vec<(String, String)> {
            list.iter()
                .map(|e| (e.name.clone(), e.age.clone()))
                .collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            shown(&pages.top),
            [
                pair("OPENING", ""),
                pair("M'DIGBO", ""),
                pair("SIRIUS", ""),
                pair("TRAILER", ""),
                pair("MEDALLION 1", ""),
            ]
        );
        assert_eq!(pages.top[1].level_id, "1_1_jungle", "its picture");
        assert_eq!(episode_of_entry(&pages.top[1].file), Some("Levels/M'DIGBO"));
        assert_eq!(
            shown(&pages.episodes[0].1),
            [
                pair("Jungle", "episode"),
                pair("Jungle", "intro"),
                pair("Jungle", "outro"),
            ]
        );
        assert_eq!(
            shown(&pages.episodes[1].1),
            [pair("Uptown", "intro"), pair("ENDING AND CREDITS", "")]
        );
    }
}
