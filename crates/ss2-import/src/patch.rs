//! Which patch of the game a folder has (T03-150), read from the names of its archives alone, so that it costs a listing and no file is opened.
//!
//! The recognising is the project's own, [`ss2_vfs::PatchLevel::from_file_name`] (`Patch_02_068.gro` is 2.068, `Patch_02_100_800000.gro` is 2.100 build
//! 800000); this is the "which is the newest" and "which is older" on top of it, and the look at the folder the app copies into.

use std::fs;
use std::path::Path;

use crate::plan::{BASE_ARCHIVE, Plan};

pub use ss2_vfs::PatchLevel;

/// The order of patch levels: the first two numbers, then the build (a name without one counts as build 0).
fn order(level: &PatchLevel) -> (u32, u32, u32) {
    (level.major, level.minor, level.build.unwrap_or(0))
}

/// The newest patch level among the archive file names `names`; `None` when none of them is a patch.
pub fn newest<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<PatchLevel> {
    names
        .into_iter()
        .filter_map(PatchLevel::from_file_name)
        .max_by_key(order)
}

/// Whether `source` is an older patch level than `copy`. No patch at all is older than any patch; two equal levels are not older.
pub fn is_older(source: Option<&PatchLevel>, copy: Option<&PatchLevel>) -> bool {
    source.map(order) < copy.map(order)
}

/// The patch level of the archives a plan copies (the ones directly in the install folder).
pub fn of_plan(plan: &Plan) -> Option<PatchLevel> {
    newest(
        plan.files
            .iter()
            .map(|f| f.name.as_str())
            .filter(|n| !n.contains('/')),
    )
}

/// The copy of the game that lies in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentCopy {
    /// Its newest patch level, `None` for a copy with no patch.
    pub patch: Option<PatchLevel>,
}

/// The copy in the folder `dir`: `Some` when the folder holds the base archive (a plain file, not a link), with the newest patch of the
/// `.gro` files lying beside it. `None` when there is no copy, or the folder cannot be read. Lists one folder and opens nothing.
pub fn present_copy(dir: &Path) -> Option<PresentCopy> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_file())
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_owned());
        }
    }
    names
        .iter()
        .any(|n| n.eq_ignore_ascii_case(BASE_ARCHIVE))
        .then(|| PresentCopy {
            patch: newest(names.iter().map(String::as_str)),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_patch_is_found_by_the_projects_own_reading_of_the_names() {
        let level = newest([
            "All_PC_01.gro",
            "Patch_02_068.gro",
            "Patch_02_100_800000.gro",
        ])
        .unwrap();
        assert_eq!(level.to_string(), "2.100 (build 800000)");
        assert_eq!(newest(["All_PC_01.gro", "Movies_PC_01.gro"]), None);
        assert_eq!(newest(["PATCH_02_068.GRO"]).unwrap().to_string(), "2.068");
    }

    #[test]
    fn older_means_a_lower_level_and_no_patch_is_the_lowest() {
        let (a, b) = (
            newest(["Patch_02_068.gro"]),
            newest(["Patch_02_100_800000.gro"]),
        );
        assert!(is_older(a.as_ref(), b.as_ref()));
        assert!(!is_older(b.as_ref(), a.as_ref()));
        assert!(!is_older(a.as_ref(), a.as_ref()));
        assert!(is_older(None, a.as_ref()));
        assert!(!is_older(a.as_ref(), None));
        assert!(!is_older(None, None));
        // The same level, spelled with and without a build, is not told apart by the build alone being missing.
        let plain = newest(["Patch_02_100.gro"]);
        assert!(is_older(plain.as_ref(), b.as_ref()));
    }

    #[test]
    fn a_folder_with_the_base_archive_is_a_copy_and_says_its_patch() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(present_copy(dir.path()), None);
        assert_eq!(present_copy(&dir.path().join("nothing here")), None);
        fs::write(dir.path().join("Patch_02_068.gro"), b"x").unwrap();
        assert_eq!(present_copy(dir.path()), None, "a patch alone is no copy");
        fs::write(dir.path().join("All_PC_01.gro"), b"x").unwrap();
        let copy = present_copy(dir.path()).unwrap();
        assert_eq!(copy.patch.unwrap().to_string(), "2.068");
        fs::write(dir.path().join("Patch_02_100_800000.gro"), b"x").unwrap();
        assert_eq!(
            present_copy(dir.path()).unwrap().patch.unwrap().to_string(),
            "2.100 (build 800000)"
        );
    }
}
