//! Which loose files make an installed mod, for a copy of the install (roadmap T03-061).
//!
//! The phone's import (the crate `ss2-import`) copies the `.gro` archives and the loose language files
//! ([`is_language_path`](crate::is_language_path)), and since T03-061 the **data-only mods** of the install. What it takes of a mod is
//! decided here and nowhere else, next to the finder ([`scan_installed_mods`](crate::scan_installed_mods)) and the mounter
//! ([`start_mods`](crate::start_mods)), so that the two cannot drift apart. These are the files they read:
//!
//! * `Content/<id>.mod` and `Content/<id>.nfo`, the descriptors (also read from inside the mod's archives, so a mod without them
//!   loose is still a mod);
//! * `Content/<id>/<name>.gro`, the overlay archives, **directly** in the mod's folder (the finder does not look deeper);
//! * `Content/<id>/ReplaceHistory.txt`, the pairs of paths the mod redirects (read by `start_mods`);
//! * the loose picture the `.nfo` names as its `THUMBNAIL`, when it lies in the mod's own folder ([`mod_thumbnail_path`]).
//!
//! **Never** taken: programs and libraries (`Bin`, `.dll .exe .so ...`), levels or models lying loose, the player's profiles and saves, and
//! `Content/CurrentMod.txt` or `DefaultMod.txt`. The last two matter: `start_mods` starts the mod that `CurrentMod.txt` names, so a copy that
//! had it would start a mod nobody asked for on the phone. Without it the copy starts the plain game, and the player chooses on the MODS page.
//!
//! The base game's own id ([`BASE_MOD_ID`]) is not a mod here: its files are the archives beside `All_PC_01.gro` and the language files.
//!
//! A mod with **program code of its own** (a game module other than `Sam2Game`) is refused by the engine when it starts, so copying its
//! hundreds of megabytes would be for nothing: [`native_modules_of`] reads the descriptor and says which modules it names, and
//! [`is_native_module_file`] is the hint that is left when the descriptor lies only inside an archive.

use crate::{BASE_MOD_ID, ModManifest, Nfo, VfsPath};

/// The folder the mods are in, spelled as the finder looks for it (`Content`): the copy must create it with exactly this spelling.
pub const MODS_FOLDER: &str = "Content";

/// A descriptor larger than this is not read by the finder (`scan_installed_mods`), so it is not read here either.
pub const MAX_MOD_DESCRIPTOR: u64 = 1 << 20;

/// A thumbnail larger than this is not read by the mod page.
pub const MAX_MOD_THUMBNAIL: u64 = 8 << 20;

/// Whether `relative` (a path below the install folder, any case, either separator) is a file of an installed data-only mod that is
/// always taken: a descriptor, an overlay archive or the replace history. See the module for the list and the reason; with
/// [`mod_thumbnail_path`] this is the only place that decides it.
#[must_use]
pub fn is_mod_path(relative: &str) -> bool {
    let Ok(path) = VfsPath::new(relative) else {
        return false;
    };
    let parts: Vec<&str> = path.as_str().split('/').collect();
    let is_base = |id: &str| id == BASE_MOD_ID;
    match parts[..] {
        // `Content/<id>.mod` and `Content/<id>.nfo`.
        ["content", name] => name
            .strip_suffix(".mod")
            .or_else(|| name.strip_suffix(".nfo"))
            .is_some_and(|id| !id.is_empty() && !is_base(id)),
        // `Content/<id>/<archive>.gro` and `Content/<id>/ReplaceHistory.txt`.
        ["content", id, name] => {
            !is_base(id)
                && (name == "replacehistory.txt"
                    || name
                        .strip_suffix(".gro")
                        .is_some_and(|stem| !stem.is_empty()))
        }
        _ => false,
    }
}

/// The loose picture the descriptor `nfo` of the mod `id` names as its `THUMBNAIL`, as a normalised (lower case, `/`) path below the
/// install folder: `content/<id>/<name>.tex`, so only a picture in the mod's own folder. `None` for any other (it is then inside an
/// archive, or not there).
#[must_use]
pub fn mod_thumbnail_path(nfo: &[u8], id: &str) -> Option<String> {
    let nfo = Nfo::parse(nfo).ok()?;
    let path = VfsPath::new(nfo.get("THUMBNAIL")?).ok()?;
    let rest = path
        .as_str()
        .strip_prefix("content/")?
        .strip_prefix(&id.to_lowercase())?
        .strip_prefix('/')?;
    (!rest.is_empty() && !rest.contains('/') && path.extension() == Some("tex"))
        .then(|| path.as_str().to_owned())
}

/// The game modules (native code) the descriptor `bytes` of a `.mod` file names besides the stock `Sam2Game`: the ones this engine cannot
/// run, so that the mod is refused at start (`InstalledMod::native_modules`). Empty for a data-only mod.
///
/// # Errors
/// Why the finder would not take the descriptor either: it is larger than [`MAX_MOD_DESCRIPTOR`] or is not a `.mod` file.
pub fn native_modules_of(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.len() as u64 > MAX_MOD_DESCRIPTOR {
        return Err(format!("it is {} bytes long", bytes.len()));
    }
    let manifest =
        ModManifest::parse(&String::from_utf8_lossy(bytes)).map_err(|e| e.to_string())?;
    Ok(manifest
        .game_modules()
        .filter(|m| !m.eq_ignore_ascii_case("Sam2Game"))
        .map(str::to_owned)
        .collect())
}

/// Whether `file_name`, a file of the install's `Bin` folder, is the game module of the mod `id` by the original's naming
/// (`Bin/<id>Game.dll`: `InSamnity2Game.dll` for InSamnity! 2). A hint for a mod whose descriptor is only inside its archives, which cannot
/// be read cheaply from a document tree; a mod that is not named like this is simply copied, and the engine refuses it at start.
#[must_use]
pub fn is_native_module_file(id: &str, file_name: &str) -> bool {
    let Some((stem, extension)) = file_name.rsplit_once('.') else {
        return false;
    };
    !id.is_empty()
        && !extension.is_empty()
        && stem.to_lowercase() == format!("{id}Game").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_the_finder_and_the_mounter_read_are_the_ones_taken() {
        for allowed in [
            "Content/Sam2Renovation.mod",
            "Content/Sam2Renovation.NFO",
            "content\\insamnity2.mod",
            "Content/Sam2Renovation/Sam2Renovation.gro",
            "Content/InSamnity2/z_InSamnity2Update_08.GRO",
            "Content/Sam2Renovation/ReplaceHistory.txt",
            "Content/Sam2Renovation/replacehistory.TXT",
        ] {
            assert!(is_mod_path(allowed), "{allowed}");
        }
    }

    #[test]
    fn programs_levels_profiles_and_the_selection_are_never_taken() {
        for refused in [
            // The selection files: a copy that had them would start a mod nobody asked for.
            "Content/CurrentMod.txt",
            "Content/DefaultMod.txt",
            // Programs and libraries, however they are named.
            "Bin/InSamnity2Game.dll",
            "Content/InSamnity2/InSamnity2Game.dll",
            "Content/InSamnity2/Game.exe",
            "Content/InSamnity2/lib.so",
            "Content/InSamnity2.dll",
            // The base game's own files are not a mod.
            "Content/SeriousSam2.mod",
            "Content/SeriousSam2.nfo",
            "Content/SeriousSam2/Patch.gro",
            "Content/SeriousSam2/ReplaceHistory.txt",
            // Anything else in a mod's folder: loose levels, data, the updater's state, deeper folders.
            "Content/InSamnity2/ChapterMaxes.txt",
            "Content/InSamnity2/Updater/CurrentVersion.DAT",
            "Content/InSamnity2/Levels/a.wld",
            "Content/InSamnity2/Sub/x.gro",
            "Content/InSamnity2/Sub/ReplaceHistory.txt",
            "Content/Sam2Renovation/Sam2Renovation_thumbnail.tex",
            // Profiles, saves, settings.
            "Content/SeriousSam2/PlayerProfiles/a/Profile.txt",
            "Content/Sam2.ini",
            "Content/Sam2Renovation.ini",
            "Sam2.ini",
            // Bare extensions and shapes that are no file of a mod.
            "Content/.mod",
            "Content/.nfo",
            "Content/a/.gro",
            "Content",
            "Content/a",
            "a.gro",
            "All_PC_01.gro",
            // A path that is no path.
            "Content/../Bin/x.mod",
            "../Content/a.mod",
            "C:/Content/a.mod",
            "",
        ] {
            assert!(!is_mod_path(refused), "{refused}");
        }
    }

    #[test]
    fn a_thumbnail_is_a_picture_in_the_mods_own_folder() {
        let nfo = |value: &str| format!("NAME = \"A\" ;\nTHUMBNAIL = \"{value}\" ;\n");
        let of = |value: &str, id: &str| mod_thumbnail_path(nfo(value).as_bytes(), id);
        assert_eq!(
            of(
                "Content/Sam2Renovation/Sam2Renovation_thumbnail.tex",
                "sam2renovation"
            )
            .as_deref(),
            Some("content/sam2renovation/sam2renovation_thumbnail.tex")
        );
        assert_eq!(
            of("Content\\Sam2Renovation\\T.TEX", "Sam2Renovation").as_deref(),
            Some("content/sam2renovation/t.tex")
        );
        for (value, id) in [
            // Another folder, a deeper one, another mod's, another kind, no name, nothing.
            ("Content/SeriousSam2/T.tex", "a"),
            ("Content/a/b/T.tex", "a"),
            ("Content/b/T.tex", "a"),
            ("Content/a/T.dll", "a"),
            ("Content/a/T", "a"),
            ("Content/a/", "a"),
            ("Content/a/../b/T.tex", "a"),
            ("T.tex", "a"),
            ("", "a"),
        ] {
            assert_eq!(of(value, id), None, "{value} for {id}");
        }
        assert_eq!(mod_thumbnail_path(b"NAME = \"A\" ;", "a"), None);
    }

    #[test]
    fn a_descriptor_says_which_program_code_the_mod_has() {
        let data = b"MODULES = \r\n  Sam2Game\r\n  <TOOLS>Sam2GameGui\r\n;\r\n";
        assert_eq!(native_modules_of(data), Ok(vec![]));
        let native = b"MODULES = InSamnity2Game <TOOLS>Sam2GameGui ;";
        assert_eq!(
            native_modules_of(native),
            Ok(vec!["InSamnity2Game".to_owned()])
        );
        assert_eq!(
            native_modules_of(b"MODULES = SAM2GAME ;"),
            Ok(vec![]),
            "the stock module in any case"
        );
        assert!(native_modules_of(b"garbage").is_err());
        assert!(native_modules_of(&vec![b' '; (MAX_MOD_DESCRIPTOR + 1) as usize]).is_err());
    }

    #[test]
    fn a_game_module_in_bin_is_found_by_the_originals_naming() {
        assert!(is_native_module_file("insamnity2", "InSamnity2Game.dll"));
        assert!(is_native_module_file("InSamnity2", "insamnity2game.module"));
        // T03-173: the import asks with the mod's name in small letters, of every alphabet.
        assert!(is_native_module_file("зима", "ЗимаGame.dll"));
        assert!(is_native_module_file("über", "ÜberGame.dll"));
        for no in [
            ("insamnity2", "InSamnity2.dll"),
            ("insamnity2", "Sam2Game.dll"),
            ("insamnity2", "InSamnity2Game"),
            ("insamnity2", "InSamnity2Game."),
            ("", "Game.dll"),
            ("a", "bGame.dll"),
        ] {
            assert!(!is_native_module_file(no.0, no.1), "{no:?}");
        }
    }

    /// Every file below `dir`, as paths below it with `/`.
    fn files_below(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                files_below(&entry.path(), &format!("{name}/"), out);
            } else {
                out.push(name);
            }
        }
    }

    /// The test that keeps the list honest: an install that holds only what [`is_mod_path`] allows (and the base archives) is found and
    /// mounted by the finder exactly as the whole install is, and what the list leaves out does not start a mod by itself.
    #[test]
    fn a_copy_of_only_the_allowed_files_is_the_same_set_of_mods_and_starts_plain() {
        use crate::modinstall::fixture::fake_install;
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fake_install(from.path());
        let content = from.path().join("Content");
        // What a retail install has besides, and a copy must not take.
        std::fs::write(content.join("CurrentMod.txt"), "CURRENTMOD = Alpha.mod ;").unwrap();
        std::fs::create_dir_all(from.path().join("Bin")).unwrap();
        std::fs::write(from.path().join("Bin/BetaGame.dll"), "MZ").unwrap();
        std::fs::create_dir_all(content.join("Alpha/Updater")).unwrap();
        std::fs::write(content.join("Alpha/Updater/CurrentVersion.DAT"), "110").unwrap();
        std::fs::write(content.join("Alpha/Alpha.ini"), "x").unwrap();

        let mut all = Vec::new();
        files_below(from.path(), "", &mut all);
        let mut taken = 0;
        for name in &all {
            // The base archives lie beside `All_PC_01.gro`, as the import takes them.
            let base_archive = !name.contains('/') && name.ends_with(".gro");
            if base_archive || is_mod_path(name) {
                let target = to.path().join(name);
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::copy(from.path().join(name), target).unwrap();
                taken += 1;
            }
        }
        // Two base archives, two descriptors of Alpha, its three archives; Beta's archive.
        assert_eq!(taken, 2 + 2 + 3 + 1, "{all:?}");
        let (whole, copy) = (
            crate::scan_installed_mods(from.path()).unwrap(),
            crate::scan_installed_mods(to.path()).unwrap(),
        );
        // Everything but where the folder is.
        let place = |mods: &[crate::InstalledMod]| {
            mods.iter()
                .cloned()
                .map(|m| crate::InstalledMod { folder: None, ..m })
                .collect::<Vec<_>>()
        };
        assert_eq!(place(&whole.mods), place(&copy.mods));
        assert_eq!(whole.problems, copy.problems);
        // The selection file stays behind: the copy starts the plain game, the whole install the mod it names.
        assert_eq!(whole.selected.as_deref(), Some("alpha"));
        assert_eq!(copy.selected.as_deref(), Some("serioussam2"));
        let start = crate::start_mods(to.path(), None, &[]).unwrap();
        assert!(start.active.is_empty() && start.notices.is_empty());
    }
}
