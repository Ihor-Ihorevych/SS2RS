//! What to copy: find the install in the chosen folder and list the files the engine reads.
//!
//! The engine reads the `.gro` archives that lie directly in the install folder (`ss2_vfs::mount_install`: the base archives,
//! the patches and the movie archives, which the story movies need) and, since T10-197, the **loose language files** of an
//! edition below `Content/SeriousSam2/` (`ss2_vfs::is_language_path`: `Locales/`, texts, fonts, voices and films). So the plan
//! is **those files and nothing else**, the archives first, each loose file under its path below the install folder. Everything
//! else in a retail install is left behind and the screen says so:
//!
//! - `Bin`: the original's Windows programs and libraries (the engine is ours);
//! - `Content`: the PC installer's mods, the editor files and the player profiles (hundreds of megabytes; mods are not
//!   loaded by this engine yet, and a profile is not read from there), except the language files named above;
//! - `Help`, `Temp` and the `*.log` files: the manual, scratch files and logs.
//!
//! The names of a document tree are not trusted: every part of a loose file's path must be a plain name ([`safe_name`]), the
//! tree is walked to a bounded depth and number of folders and files, and a name that is not safe is left out.

use std::collections::BTreeSet;

use crate::error::ImportError;
use crate::tree::{SourceEntry, SourceTree};

/// The archive every install of the game has; the folder that lists it is the install.
pub const BASE_ARCHIVE: &str = "All_PC_01.gro";

/// How many folders below the chosen one are searched for the install (the player may pick the folder that holds the
/// game's folder).
const SEARCH_DEPTH: usize = 2;

/// Why something is left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// The name.
    pub name: String,
    /// Whether it is a folder.
    pub is_dir: bool,
    /// A short reason for the player.
    pub reason: &'static str,
}

/// How deep below `Content/SeriousSam2` the language files are looked for.
const LANGUAGE_DEPTH: usize = 12;
/// How many folders are listed, and how many language files are planned, at most: a guard against a tree that is huge or loops.
const LANGUAGE_FOLDERS: usize = 2_000;
const LANGUAGE_FILES: usize = 20_000;
/// The most parts a path of the destination has.
const MAX_PATH_PARTS: usize = 16;

/// One file to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanFile {
    /// The source's id of the file.
    pub id: String,
    /// The name it gets in the destination: a plain file name for an archive, a path below the install folder with `/` for a loose
    /// language file (`Content/SeriousSam2/Locales/rus/Game.tbl`).
    pub name: String,
    /// Its size, when known.
    pub size: Option<u64>,
}

/// The files to copy and what is left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The install folder found (a name for the screen).
    pub root_name: String,
    /// The archives in name order, then the loose language files in path order.
    pub files: Vec<PlanFile>,
    /// What lies next to them and is not copied.
    pub skipped: Vec<Skipped>,
}

impl Plan {
    /// The bytes of all files whose size is known.
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().filter_map(|f| f.size).sum()
    }
}

fn is_gro(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("gro"))
}

/// A packed copy of the game: the picker cannot take a file, so a zip (or rar, or 7z) in the folder is all the player may have.
fn is_packed(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && ["zip", "rar", "7z"]
                .iter()
                .any(|packed| ext.eq_ignore_ascii_case(packed))
    })
}

/// A name that is safe to create below the destination: not empty, no separator, not `.` or `..`, no control character.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

/// A path that is safe to create below the destination: [`safe_name`] for every part (so no `..`, no absolute path, no drive, no
/// separator but `/`), not empty, and not more than a handful of parts deep.
pub fn safe_path(path: &str) -> bool {
    !path.is_empty() && path.split('/').count() <= MAX_PATH_PARTS && path.split('/').all(safe_name)
}

fn skip_reason(entry: &SourceEntry) -> &'static str {
    let name = entry.name.to_ascii_lowercase();
    match (entry.is_dir, name.as_str()) {
        (true, "bin") => "the original's Windows programs",
        (true, "content") => "mods, the PC installer and profiles",
        (true, "help") => "the manual",
        (true, "temp") => "scratch files",
        (true, _) => "not read by the engine",
        (false, n) if n.ends_with(".log") => "a log of the PC game",
        (false, _) => "not a game archive",
    }
}

fn sorted(mut entries: Vec<SourceEntry>) -> Vec<SourceEntry> {
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.name.cmp(&b.name))
    });
    entries
}

/// Look for the install: the chosen folder if it lists `All_PC_01.gro`, else the first folder below it (up to two levels)
/// that does. Returns the folder's id, its name and its entries.
fn find_install(
    source: &dyn SourceTree,
) -> Result<(String, String, Vec<SourceEntry>), ImportError> {
    let mut archives_seen = 0usize;
    let mut packed: Option<String> = None;
    let mut level = vec![(source.root(), source.label())];
    for depth in 0..=SEARCH_DEPTH {
        let mut next = Vec::new();
        for (id, name) in level {
            let entries = sorted(source.list(&id)?);
            let gros = entries
                .iter()
                .filter(|e| !e.is_dir && is_gro(&e.name))
                .count();
            archives_seen += gros;
            if packed.is_none() {
                packed = entries
                    .iter()
                    .find(|e| !e.is_dir && is_packed(&e.name))
                    .map(|e| e.name.clone());
            }
            if entries
                .iter()
                .any(|e| !e.is_dir && e.name.eq_ignore_ascii_case(BASE_ARCHIVE))
            {
                return Ok((id, name, entries));
            }
            if depth < SEARCH_DEPTH {
                next.extend(
                    entries
                        .into_iter()
                        .filter(|e| e.is_dir)
                        .map(|e| (e.id, e.name)),
                );
            }
        }
        level = next;
    }
    Err(if archives_seen == 0 {
        match packed {
            Some(name) => ImportError::PackedCopy { name },
            None => ImportError::NoArchives,
        }
    } else {
        ImportError::NotThisGame {
            archives: archives_seen,
        }
    })
}

/// The entries of `id` that are folders called `name`, ignoring case, in name order.
fn folders_called(source: &dyn SourceTree, id: &str, name: &str) -> Vec<SourceEntry> {
    let mut found: Vec<SourceEntry> = source
        .list(id)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.is_dir && safe_name(&e.name) && e.name.eq_ignore_ascii_case(name))
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// What the walk below `Content/SeriousSam2` has seen so far.
struct LanguageWalk<'a> {
    source: &'a dyn SourceTree,
    folders: usize,
    seen: BTreeSet<String>,
    files: Vec<PlanFile>,
}

impl LanguageWalk<'_> {
    fn folder(&mut self, id: &str, path: &str, depth: usize) {
        if depth > LANGUAGE_DEPTH || self.folders >= LANGUAGE_FOLDERS {
            return;
        }
        self.folders += 1;
        // A folder that cannot be listed is left out: the archives are what the game needs, and this is only the edition's extras.
        let Ok(entries) = self.source.list(id) else {
            return;
        };
        for entry in sorted(entries) {
            if !safe_name(&entry.name) {
                continue;
            }
            let child = format!("{path}/{}", entry.name);
            if entry.is_dir {
                self.folder(&entry.id, &child, depth + 1);
            } else if self.files.len() < LANGUAGE_FILES
                && safe_path(&child)
                && ss2_vfs::is_language_path(&child)
                // Two names that differ only in case are one file to the game: the first is kept.
                && self.seen.insert(child.to_lowercase())
            {
                self.files.push(PlanFile {
                    id: entry.id,
                    name: child,
                    size: entry.size,
                });
            }
        }
    }
}

/// The loose language files of the install folder `install` (T10-197), found below `Content/SeriousSam2`.
fn language_files(source: &dyn SourceTree, install: &str) -> Vec<PlanFile> {
    let [first, second] = ss2_vfs::LANGUAGE_ROOT;
    let mut walk = LanguageWalk {
        source,
        folders: 0,
        seen: BTreeSet::new(),
        files: Vec::new(),
    };
    for content in folders_called(source, install, first) {
        for game in folders_called(source, &content.id, second) {
            let path = format!("{}/{}", content.name, game.name);
            walk.folder(&game.id, &path, 0);
        }
    }
    walk.files.sort_by(|a, b| a.name.cmp(&b.name));
    walk.files
}

/// Find the install in `source` and say what to copy.
///
/// # Errors
/// [`ImportError::NoArchives`], [`ImportError::PackedCopy`], [`ImportError::NotThisGame`], [`ImportError::Unreadable`] or
/// [`ImportError::UnsafeName`].
pub fn plan(source: &dyn SourceTree) -> Result<Plan, ImportError> {
    let (root_id, root_name, entries) = find_install(source)?;
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for entry in entries {
        if !entry.is_dir && is_gro(&entry.name) {
            if !safe_name(&entry.name) {
                return Err(ImportError::UnsafeName(entry.name));
            }
            files.push(PlanFile {
                id: entry.id,
                name: entry.name,
                size: entry.size,
            });
        } else {
            skipped.push(Skipped {
                reason: skip_reason(&entry),
                is_dir: entry.is_dir,
                name: entry.name,
            });
        }
    }
    files.extend(language_files(source, &root_id));
    Ok(Plan {
        root_name,
        files,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeSource;

    fn retail() -> FakeSource {
        let mut s = FakeSource::new("Serious Sam 2");
        s.file("All_PC_01.gro", 59);
        s.file("all_pc_02.GRO", 649);
        s.file("Movies_PC_01.gro", 645);
        s.file("Patch_02_100_800000.gro", 202);
        s.file("Sam2.log", 12);
        s.file("README.txt", 1);
        s.file("Bin/Engine.dll", 40);
        s.file("Bin/Sam2.exe", 5);
        s.file("Content/Sam2Renovation/Sam2Renovation.gro", 451);
        s.file("Help/index.html", 1);
        s
    }

    #[test]
    fn only_the_archives_beside_the_base_archive_are_copied() {
        let p = plan(&retail()).unwrap();
        let names: Vec<&str> = p.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "All_PC_01.gro",
                "all_pc_02.GRO",
                "Movies_PC_01.gro",
                "Patch_02_100_800000.gro"
            ]
        );
        assert_eq!(p.total_bytes(), 59 + 649 + 645 + 202);
        let left: Vec<(&str, &str)> = p
            .skipped
            .iter()
            .map(|s| (s.name.as_str(), s.reason))
            .collect();
        assert!(left.contains(&("Bin", "the original's Windows programs")));
        assert!(left.contains(&("Content", "mods, the PC installer and profiles")));
        assert!(left.contains(&("Sam2.log", "a log of the PC game")));
        assert!(left.contains(&("README.txt", "not a game archive")));
        assert_eq!(p.root_name, "Serious Sam 2");
    }

    /// What a Russian edition has beside the archives, made up: the names inside its folders were not seen, so these are guesses of
    /// kinds, not copies of its names.
    fn edition() -> FakeSource {
        let mut s = retail();
        for (name, size) in [
            ("Content/SeriousSam2/Locales/rus/Game.tbl", 40),
            (
                "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/Voice/a.wav",
                700,
            ),
            ("content/seriousSAM2/Movies/Ntsc/1_1_intro.OGV", 5000),
            ("content/seriousSAM2/Movies/1_1_intro.srt", 30),
            ("Content/SeriousSam2/Fonts/seriouszurich_hd.fnt", 90),
            ("Content/SeriousSam2/Sounds/hi.wav", 60),
            // Not language files: what a level, a model or a menu is, the player's settings, other mods, other folders.
            ("Content/SeriousSam2/Levels/a/a.wld", 11),
            ("Content/SeriousSam2/Levels/a/a.nfo", 12),
            ("Content/SeriousSam2/Models/a.mdl", 13),
            ("Content/SeriousSam2/Menu/Main.rsc", 14),
            ("Content/SeriousSam2/Sam2.ini", 15),
            ("Content/SeriousSam2/Locales/rus/Bin/x.dll", 16),
            ("Content/Sam2Renovation/readme.dsc", 17),
            ("DMMapList.txt", 18),
            ("ReadMe_RUS.html", 19),
        ] {
            s.file(name, size);
        }
        s
    }

    #[test]
    fn the_loose_language_files_are_planned_after_the_archives_under_their_paths() {
        let p = plan(&edition()).unwrap();
        let names: Vec<&str> = p.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "All_PC_01.gro",
                "all_pc_02.GRO",
                "Movies_PC_01.gro",
                "Patch_02_100_800000.gro",
                "Content/SeriousSam2/Fonts/seriouszurich_hd.fnt",
                "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/Voice/a.wav",
                "Content/SeriousSam2/Locales/rus/Game.tbl",
                "Content/SeriousSam2/Sounds/hi.wav",
                "content/seriousSAM2/Movies/1_1_intro.srt",
                "content/seriousSAM2/Movies/Ntsc/1_1_intro.OGV",
            ]
        );
        // The size counts them (the free-space check and the progress bar use it).
        assert_eq!(
            p.total_bytes(),
            59 + 649 + 645 + 202 + 90 + 700 + 40 + 60 + 30 + 5000
        );
        // Everything that was left behind before still is, `Content` and the loose files of the install's folder included.
        let left: Vec<&str> = p.skipped.iter().map(|s| s.name.as_str()).collect();
        for name in [
            "Bin",
            "Content",
            "Help",
            "Sam2.log",
            "README.txt",
            "DMMapList.txt",
            "ReadMe_RUS.html",
        ] {
            assert!(left.contains(&name), "{name}: {left:?}");
        }
        // The same rule as the engine's, for every file planned.
        assert!(
            p.files
                .iter()
                .skip(4)
                .all(|f| ss2_vfs::is_language_path(&f.name))
        );
    }

    #[test]
    fn an_install_without_language_files_plans_what_it_always_did() {
        let p = plan(&retail()).unwrap();
        assert_eq!(p.files.len(), 4);
        assert!(p.files.iter().all(|f| !f.name.contains('/')));
        // `Content/SeriousSam2` that holds only the player's own files gives nothing either.
        let mut s = retail();
        s.file("Content/SeriousSam2/Sam2.ini", 5);
        s.file("Content/SeriousSam2/PlayerProfiles/a/Profile.txt", 5);
        assert_eq!(plan(&s).unwrap().files.len(), 4);
    }

    #[test]
    fn a_name_that_climbs_out_or_names_a_drive_is_left_out_of_the_plan() {
        let mut s = edition();
        for (parent, name) in [
            ("Content/SeriousSam2/Locales/rus", "..\\..\\x.tbl"),
            ("Content/SeriousSam2/Locales/rus", "a/b.tbl"),
            ("Content/SeriousSam2/Locales/rus", "c:evil.tbl"),
            ("Content/SeriousSam2/Locales/rus", ".."),
            ("Content/SeriousSam2/Locales/rus", "line\nbreak.tbl"),
            ("Content/SeriousSam2/Locales", ""),
        ] {
            s.raw_entry(parent, name, 3);
        }
        let p = plan(&s).unwrap();
        assert_eq!(p.files.len(), 10, "{:?}", p.files);
        assert!(p.files.iter().all(|f| safe_path(&f.name)));
    }

    #[test]
    fn paths_are_safe_only_when_every_part_is() {
        for bad in [
            "",
            "..",
            "../x.tbl",
            "a/../x.tbl",
            "/etc/x.tbl",
            "a//b.tbl",
            "a/./b",
            "C:/x.tbl",
            "a\\b.tbl",
            "a/b\n.tbl",
            &["a"; 17].join("/"),
        ] {
            assert!(!safe_path(bad), "{bad:?}");
        }
        assert!(safe_path("All_PC_01.gro"));
        assert!(safe_path("Content/SeriousSam2/Locales/rus/Game.tbl"));
        assert!(safe_path(&["a"; 16].join("/")));
    }

    #[test]
    fn the_walk_is_bounded_in_depth_and_in_folders() {
        let mut deep = retail();
        let mut path = String::from("Content/SeriousSam2");
        for i in 0..14 {
            path.push_str(&format!("/d{i}"));
        }
        deep.file(&format!("{path}/too_deep.wav"), 1);
        deep.file("Content/SeriousSam2/Locales/rus/near.tbl", 1);
        let p = plan(&deep).unwrap();
        let names: Vec<&str> = p.files.iter().skip(4).map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Content/SeriousSam2/Locales/rus/near.tbl"]);
        // More folders than the walk lists: it stops, the files of the folders it did reach stay.
        let mut wide = retail();
        for i in 0..(LANGUAGE_FOLDERS + 50) {
            wide.file(&format!("Content/SeriousSam2/Sounds/f{i:05}/a.wav"), 1);
        }
        let p = plan(&wide).unwrap();
        assert!(
            p.files.len() > 100 && p.files.len() < LANGUAGE_FOLDERS + 50,
            "{}",
            p.files.len()
        );
    }

    #[test]
    fn a_folder_that_cannot_be_listed_does_not_stop_the_import_of_the_archives() {
        let mut s = edition();
        s.fail_listing("Content/SeriousSam2/Locales");
        let p = plan(&s).unwrap();
        assert!(p.files.len() >= 4);
        assert!(p.files.iter().all(|f| !f.name.contains("/Locales/")));
    }

    #[test]
    fn two_names_that_differ_in_case_are_one_file() {
        let mut s = retail();
        s.file("Content/SeriousSam2/Locales/rus/A.tbl", 1);
        s.file("Content/SeriousSam2/locales/RUS/a.TBL", 2);
        let p = plan(&s).unwrap();
        assert_eq!(p.files.len(), 5);
    }

    #[test]
    fn the_game_folder_is_found_one_or_two_levels_down() {
        let mut one = FakeSource::new("Download");
        one.file("Serious Sam 2/All_PC_01.gro", 5);
        one.file("Serious Sam 2/Patch_02_068.gro", 1);
        one.file("Other/readme.txt", 1);
        let p = plan(&one).unwrap();
        assert_eq!(p.root_name, "Serious Sam 2");
        assert_eq!(p.files.len(), 2);

        let mut two = FakeSource::new("SD card");
        two.file("Games/Serious Sam 2/All_PC_01.gro", 5);
        assert_eq!(plan(&two).unwrap().root_name, "Serious Sam 2");

        let mut three = FakeSource::new("SD card");
        three.file("a/b/c/All_PC_01.gro", 5);
        assert_eq!(plan(&three), Err(ImportError::NoArchives));
    }

    #[test]
    fn a_folder_without_the_base_archive_is_refused_and_says_what_it_saw() {
        let mut s = FakeSource::new("Mods");
        s.file("Patch_02_068.gro", 1);
        s.file("Sub/Other.gro", 1);
        assert_eq!(plan(&s), Err(ImportError::NotThisGame { archives: 2 }));
        let mut empty = FakeSource::new("Empty");
        empty.file("notes.txt", 1);
        assert_eq!(plan(&empty), Err(ImportError::NoArchives));
    }

    #[test]
    fn a_folder_with_only_a_packed_copy_says_to_unpack_it() {
        for name in ["Serious Sam 2.zip", "SS2.RAR", "game.7z", "x.Zip"] {
            let mut s = FakeSource::new("Download");
            s.file(name, 1000);
            s.file("notes.txt", 1);
            assert_eq!(
                plan(&s),
                Err(ImportError::PackedCopy { name: name.into() }),
                "{name}"
            );
        }
        let mut s = FakeSource::new("Download");
        s.file("Serious Sam 2.zip", 1000);
        let message = plan(&s).unwrap_err().message();
        assert_eq!(
            message,
            "This folder holds a packed copy (Serious Sam 2.zip). Unpack it first with a file manager, then choose the unpacked folder."
        );
        // A very long name is cut in the middle so that the message stays short.
        let mut long = FakeSource::new("Download");
        long.file(&format!("{}.zip", "x".repeat(300)), 1);
        let message = plan(&long).unwrap_err().message();
        assert!(
            message.chars().count() < 200 && message.contains("..."),
            "{message}"
        );
        // One level down counts, the shallowest one is named.
        let mut deep = FakeSource::new("Download");
        deep.file("More/b.zip", 1);
        deep.file("a.rar", 1);
        assert_eq!(
            plan(&deep),
            Err(ImportError::PackedCopy {
                name: "a.rar".into()
            })
        );
        // A real install wins over a zip beside it; a bare extension or a .gro elsewhere does not count.
        let mut with_zip = retail();
        with_zip.file("backup.zip", 5);
        assert!(plan(&with_zip).is_ok());
        let mut other = FakeSource::new("Mods");
        other.file("Patch_02_068.gro", 1);
        other.file("old.zip", 1);
        assert_eq!(plan(&other), Err(ImportError::NotThisGame { archives: 1 }));
        let mut bare = FakeSource::new("Empty");
        bare.file(".zip", 1);
        bare.file("zip", 1);
        assert_eq!(plan(&bare), Err(ImportError::NoArchives));
    }

    #[test]
    fn the_install_nearest_the_chosen_folder_wins() {
        let mut s = FakeSource::new("Root");
        s.file("All_PC_01.gro", 1);
        s.file("Old/All_PC_01.gro", 9);
        assert_eq!(plan(&s).unwrap().root_name, "Root");
    }

    #[test]
    fn names_that_could_leave_the_destination_are_refused() {
        for bad in ["", ".", "..", "a/b.gro", "a\\b.gro", "c:x.gro", "x\n.gro"] {
            assert!(!safe_name(bad), "{bad:?}");
        }
        assert!(safe_name("Patch_02_100_800000.gro"));
        let mut s = FakeSource::new("Root");
        s.file("All_PC_01.gro", 1);
        s.raw_entry("", "evil\\..\\x.gro", 1);
        assert!(matches!(plan(&s), Err(ImportError::UnsafeName(_))));
    }

    #[test]
    fn a_dot_gro_name_needs_a_stem_and_any_case_counts() {
        assert!(is_gro("a.gro") && is_gro("A.GRO") && is_gro("a.b.Gro"));
        assert!(!is_gro(".gro") && !is_gro("gro") && !is_gro("a.gro.bak"));
    }
}
