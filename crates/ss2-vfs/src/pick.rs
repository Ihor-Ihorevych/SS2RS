//! Correcting what a player picked (T10-037): a player who drops or types a place near the install should not be told "no" when the
//! install is right next to it.
//!
//! The wizard is handed a path: the folder that holds `All_PC_01.gro`, or a file in it (`Sam2.exe`, a `.gro`), or the folder
//! above it (a Steam library's `common` folder, a store's own folder), or a folder inside it (`Bin`, `Content`). [`correct_pick`]
//! looks at the disk and says which folder is meant, and what it changed in a sentence for the player. Nothing is changed on disk.

use std::fs;
use std::path::{Path, PathBuf};

use crate::locate::ANCHOR_ARCHIVE;

/// How many folders above a chosen folder are looked at.
const LEVELS_UP: usize = 2;

/// The folder a pick stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    /// The folder to check: the pick itself when nothing needed correcting.
    pub dir: PathBuf,
    /// What was changed or cannot be done, for the player; `None` when the pick was used as it is.
    pub note: Option<String>,
}

fn holds_anchor(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(ANCHOR_ARCHIVE)
        })
    })
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The subfolders of `dir` that hold the anchor archive, sorted by name.
fn inner_installs(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && holds_anchor(p))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// Whether `file` is by its name a packed copy of something.
pub(crate) fn is_packed(file: &Path) -> bool {
    file.extension().is_some_and(|x| {
        ["zip", "rar", "7z"]
            .iter()
            .any(|packed| x.eq_ignore_ascii_case(packed))
    })
}

/// What to do with the packed copy `name` (T10-199).
pub(crate) fn unpack_first(name: &str) -> String {
    format!(
        "The file {name} is a packed copy: unpack it, then choose the folder it was unpacked to."
    )
}

/// Which folder does `pick` mean? See the module documentation.
///
/// - a file (`Sam2.exe`, an archive): the folder it is in, when that holds the game; a shortcut (`.lnk`) cannot be followed and is
///   explained;
/// - a packed copy (`.zip`) beside no game: itself, with what to do about it;
/// - a folder without the game that holds exactly one folder with it (a Steam library's `common`, a store's `Games` folder): that one;
/// - a folder inside the game (up to two levels): the folder of the game;
/// - anything else is returned as it is, for the check to explain.
pub fn correct_pick(pick: &Path) -> Picked {
    let as_is = || Picked {
        dir: pick.to_path_buf(),
        note: None,
    };
    if pick.is_file() {
        if pick
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
        {
            return Picked {
                dir: pick.to_path_buf(),
                note: Some(
                    "A shortcut cannot be followed. Right-click it, choose Open file location, and use that folder"
                        .to_owned(),
                ),
            };
        }
        let Some(parent) = pick.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return as_is();
        };
        let inner = correct_folder(parent);
        if is_packed(pick) && !holds_anchor(&inner.dir) {
            return Picked {
                dir: pick.to_path_buf(),
                note: Some(unpack_first(&name_of(pick))),
            };
        }
        let note = format!("You chose the file {}; its folder is used", name_of(pick));
        return Picked {
            note: Some(
                inner
                    .note
                    .map_or_else(|| note.clone(), |more| format!("{note}. {more}")),
            ),
            dir: inner.dir,
        };
    }
    if pick.is_dir() {
        return correct_folder(pick);
    }
    as_is()
}

fn correct_folder(dir: &Path) -> Picked {
    let as_is = || Picked {
        dir: dir.to_path_buf(),
        note: None,
    };
    if holds_anchor(dir) {
        return as_is();
    }
    // The game one level down.
    let inner = inner_installs(dir);
    if let [only] = inner.as_slice() {
        return Picked {
            note: Some(format!(
                "The game is in the folder {} inside the one you chose; that is used",
                name_of(only)
            )),
            dir: only.clone(),
        };
    }
    // The game one or two levels up (a chosen subfolder of the install).
    let mut up = dir.parent();
    for _ in 0..LEVELS_UP {
        let Some(parent) = up.filter(|p| !p.as_os_str().is_empty()) else {
            break;
        };
        if holds_anchor(parent) {
            return Picked {
                note: Some(format!(
                    "The game's archives are in the folder above, {}; that is used",
                    name_of(parent)
                )),
                dir: parent.to_path_buf(),
            };
        }
        up = parent.parent();
    }
    as_is()
}

#[cfg(test)]
#[path = "pick_tests.rs"]
mod tests;
