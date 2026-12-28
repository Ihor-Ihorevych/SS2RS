//! What to copy: find the install in the chosen folder and list the files the engine reads.
//!
//! The engine reads only the `.gro` archives that lie directly in the install folder (`ss2_vfs::mount_install`:
//! the base archives, the patches and the movie archives, which the story movies need). So the plan is **those files and
//! nothing else**. Everything else in a retail install is left behind and the screen says so:
//!
//! - `Bin`: the original's Windows programs and libraries (the engine is ours);
//! - `Content`: the PC installer's mods, the editor files and the player profiles (hundreds of megabytes; mods are not
//!   loaded by this engine yet, and a profile is not read from there);
//! - `Help`, `Temp` and the `*.log` files: the manual, scratch files and logs.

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

/// One file to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanFile {
    /// The source's id of the file.
    pub id: String,
    /// The name it gets in the destination.
    pub name: String,
    /// Its size, when known.
    pub size: Option<u64>,
}

/// The files to copy and what is left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The install folder found (a name for the screen).
    pub root_name: String,
    /// The archives, in name order.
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

/// Find the install in `source` and say what to copy.
///
/// # Errors
/// [`ImportError::NoArchives`], [`ImportError::PackedCopy`], [`ImportError::NotThisGame`], [`ImportError::Unreadable`] or
/// [`ImportError::UnsafeName`].
pub fn plan(source: &dyn SourceTree) -> Result<Plan, ImportError> {
    let (_, root_name, entries) = find_install(source)?;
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
