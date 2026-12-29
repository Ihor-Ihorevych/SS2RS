//! Starting the game with mods (roadmap T13-001b).
//!
//! [`start_mods`] is what the game window calls once at start-up: it decides which mods to run, from the command line, then the
//! player's own saved choice, then what the install says (`Content/CurrentMod.txt`, else `DefaultMod.txt`), and gives the file
//! system stack to play with. The choice is **never written into the install**: the original launcher's `CurrentMod.txt` stays as
//! it is, and the player's choice lives in SS2RS's own settings (the caller keeps it).
//!
//! With no mod chosen the stack is exactly [`crate::mount_install`]'s, and nothing but the two start-up files is read. A mod that
//! is missing or cannot be loaded never stops the game: the plain game is started and the reason is in
//! [`ModStart::notices`].

use std::collections::BTreeMap;
use std::path::Path;

use ss2_core::Result;

use crate::digest::Digest;
use crate::modinstall::{InstalledMods, open_mod_archives, scan_installed_mods};
use crate::mods::parse_current_mod;
use crate::{BASE_MOD_ID, DirectoryVfs, LayeredVfs, Vfs, VfsPath, mount_install, normalize_mod_id};

/// Who chose the mods of a start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModChoice {
    /// `--mod` on the command line.
    CommandLine,
    /// The player's saved choice (SS2RS's own settings).
    Saved,
    /// The install: `Content/CurrentMod.txt`, else `Content/DefaultMod.txt`.
    Install,
}

/// A mod that is mounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveMod {
    /// The id (lower case, the file stem of the `.mod` file).
    pub id: String,
    /// The display name from the `.nfo` (the id when there is none).
    pub name: String,
    /// A digest of the files of the mod that change the game (T13-006): its mounted archives, in mount order (each name and
    /// [`crate::ArchiveVfs::fingerprint`], so another version or another file of the same id differs) and what its
    /// `ReplaceHistory.txt` redirects. Read from the archives' directories, never from their contents; made once when the mod is mounted.
    pub content: u64,
}

/// What [`start_mods`] made.
pub struct ModStart {
    /// The file system to play with: the install, with the mods' archives on top in load order.
    pub vfs: LayeredVfs,
    /// Where the choice came from; for a plain game started because nothing was chosen, [`ModChoice::Install`].
    pub choice: ModChoice,
    /// The mods on top of the base game, in load order (a later one wins). Empty: the plain game.
    pub active: Vec<ActiveMod>,
    /// How many files the mods redirect (`ReplaceHistory.txt`); 0 for the plain game.
    pub redirects: usize,
    /// What the player has to be told: a mod that was asked for and is not there, is damaged or needs its own program code. When
    /// this is not empty and `active` is, the plain game was started instead of what was asked.
    pub notices: Vec<String>,
}

impl ModStart {
    /// The ids of the mounted mods, in load order.
    pub fn ids(&self) -> Vec<String> {
        self.active.iter().map(|m| m.id.clone()).collect()
    }
}

/// Mount the install in `dir` for a run.
///
/// `command_line` is `--mod` (`Some(&[])` is "the plain game", which beats everything below), `saved` is the player's saved
/// choice (ids or `.mod` names, first loaded first; empty: none). Without either, the mod the install selects is started (the base
/// game when it selects it, or when it selects nothing).
///
/// # Errors
/// As [`crate::mount_install`]: the install itself cannot be read. A mod that cannot be started is not an error; see
/// [`ModStart::notices`].
pub fn start_mods(
    dir: impl AsRef<Path>,
    command_line: Option<&[String]>,
    saved: &[String],
) -> Result<ModStart> {
    let dir = dir.as_ref();
    let mut vfs = mount_install(dir)?;
    let (request, choice) = match command_line {
        Some(names) => (names.to_vec(), ModChoice::CommandLine),
        None if !saved.is_empty() => (saved.to_vec(), ModChoice::Saved),
        None => (
            install_selection(dir, &vfs)
                .filter(|id| id != BASE_MOD_ID)
                .into_iter()
                .collect(),
            ModChoice::Install,
        ),
    };
    let request: Vec<String> = request
        .iter()
        .map(|n| normalize_mod_id(n))
        .filter(|n| !n.is_empty() && n != BASE_MOD_ID)
        .collect();
    let mut notices = Vec::new();
    let mut active = Vec::new();
    if !request.is_empty() {
        match mount_requested(dir, &mut vfs, &request) {
            Ok(mounted) => active = mounted,
            Err(why) => notices.push(format!(
                "The mod {} was not started: {why} The game runs without it.",
                request.join(", ")
            )),
        }
    }
    let redirects = vfs.redirect_count();
    Ok(ModStart {
        vfs,
        choice,
        active,
        redirects,
        notices,
    })
}

/// The mod the install's own files select, read the way a stack of the archives and the loose files would be: `CurrentMod.txt`
/// before `DefaultMod.txt`, a loose file before an archive's. `None`: no file, or one that cannot be read.
fn install_selection(dir: &Path, base: &LayeredVfs) -> Option<String> {
    let loose = DirectoryVfs::new(dir).ok();
    for name in ["CurrentMod.txt", "DefaultMod.txt"] {
        let path = VfsPath::new(&format!("content/{name}")).ok()?;
        let sources: [Option<&dyn Vfs>; 2] = [loose.as_ref().map(|l| l as &dyn Vfs), Some(base)];
        for vfs in sources.into_iter().flatten() {
            if vfs.exists(&path) {
                let bytes = vfs.read(&path).ok()?;
                let file = parse_current_mod(&String::from_utf8_lossy(&bytes)).ok()?;
                return Some(normalize_mod_id(&file));
            }
        }
    }
    None
}

/// Put the archives of `request` and what it needs on `vfs`. All or nothing: on an error nothing is mounted.
fn mount_requested(
    dir: &Path,
    vfs: &mut LayeredVfs,
    request: &[String],
) -> std::result::Result<Vec<ActiveMod>, String> {
    let installed = scan_installed_mods(dir).map_err(|e| format!("{e}."))?;
    check_request(&installed, request)?;
    let plan = installed.plan(request).map_err(|e| format!("{e}."))?;
    // A mod that needs program code of its own cannot run here, and its files without that code are not the mod: refuse it whole.
    for planned in &plan.mods {
        let Some(m) = installed.get(&planned.id) else {
            continue;
        };
        let native = m.native_modules();
        if !native.is_empty() {
            return Err(format!(
                "`{}` ({}) needs program code of its own ({}), which this game cannot run.",
                m.info.name,
                m.id(),
                native.join(", ")
            ));
        }
    }
    // Open every archive first: a mod is mounted whole or not at all.
    let mut layers = Vec::new();
    let mut digests: BTreeMap<String, Digest> = BTreeMap::new();
    for planned in &plan.mods {
        let digest = digests
            .entry(planned.id.clone())
            .or_insert_with(Digest::new);
        for (name, archive) in
            open_mod_archives(dir, &installed, &planned.id).map_err(|e| format!("{e}."))?
        {
            digest.bytes(name.to_ascii_lowercase().as_bytes());
            digest.u64(archive.fingerprint());
            layers.push((format!("{}/{name}", planned.id), archive));
        }
    }
    for (layer, archive) in layers {
        vfs.mount(layer, archive);
    }
    // What each mod says it replaces (`ReplaceHistory.txt`): a later mod's lines win.
    let mut redirects = BTreeMap::new();
    for planned in &plan.mods {
        let digest = digests
            .entry(planned.id.clone())
            .or_insert_with(Digest::new);
        for (old, new) in replace_history_of(dir, vfs, &planned.id) {
            digest.bytes(old.as_str().as_bytes());
            digest.bytes(new.as_str().as_bytes());
            redirects.insert(old, new);
        }
    }
    vfs.set_redirects(redirects);
    Ok(plan
        .mods
        .iter()
        .filter_map(|p| installed.get(&p.id))
        .map(|m| ActiveMod {
            id: m.id().to_owned(),
            name: m.info.name.clone(),
            content: digests.get(m.id()).map_or(0, Digest::finish),
        })
        .collect())
}

/// The file of a mod that lists what it replaces: `Content/<id>/ReplaceHistory.txt`, in its archives or loose in its folder.
const REPLACE_HISTORY: &str = "ReplaceHistory.txt";
/// A `ReplaceHistory.txt` over this size is not read.
const MAX_REPLACE_HISTORY: u64 = 4 << 20;

/// The redirects of the mod `id`, read from the mounted stack first and then from its folder on disk.
fn replace_history_of(dir: &Path, vfs: &LayeredVfs, id: &str) -> Vec<(VfsPath, VfsPath)> {
    let in_stack = VfsPath::new(&format!("content/{id}/{REPLACE_HISTORY}"))
        .ok()
        .and_then(|path| vfs.read(&path).ok());
    let bytes = in_stack.or_else(|| {
        // Through `DirectoryVfs`, which finds the name in any case: `replacehistory.txt` is the same file on Windows (T13-001c).
        let folder = DirectoryVfs::new(crate::mods::mod_folder(dir, id).ok()?).ok()?;
        let path = VfsPath::new(REPLACE_HISTORY).ok()?;
        let small = folder
            .stat(&path)
            .is_ok_and(|stat| stat.size <= MAX_REPLACE_HISTORY);
        small.then(|| folder.read(&path).ok()).flatten()
    });
    bytes
        .map(|b| parse_replace_history(&String::from_utf8_lossy(&b)))
        .unwrap_or_default()
}

/// The pairs `old new` of a `ReplaceHistory.txt`: one pair a line, each path in quotes (it may hold spaces) or, without quotes,
/// two words; `/` or a backslash between folders. A line that is not a pair, a path that is not valid and a pair that names the same
/// file twice are left out. The original game reads the file the same way and serves the file `new` where `old` is asked for
/// (`docs/re/mods.md`).
pub fn parse_replace_history(text: &str) -> Vec<(VfsPath, VfsPath)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut pairs = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let words: Vec<&str> = if line.starts_with('"') {
            line.split('"')
                .enumerate()
                .filter(|(i, part)| i % 2 == 1 && !part.trim().is_empty())
                .map(|(_, part)| part.trim())
                .collect()
        } else {
            line.split_whitespace().collect()
        };
        let [old, new] = words[..] else { continue };
        if let (Ok(old), Ok(new)) = (VfsPath::new(old), VfsPath::new(new))
            && old != new
        {
            pairs.push((old, new));
        }
    }
    pairs
}

/// A requested mod that is installed but damaged is named with what is wrong, not as "not installed".
fn check_request(installed: &InstalledMods, request: &[String]) -> std::result::Result<(), String> {
    for id in request {
        if installed.get(id).is_none()
            && let Some(problem) = installed.problems.iter().find(|p| &p.id == id)
        {
            return Err(format!("`{id}` is damaged ({}).", problem.message));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modinstall::fixture::fake_install;

    fn install() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fake_install(dir.path());
        dir
    }

    fn text(vfs: &LayeredVfs, path: &str) -> String {
        String::from_utf8(vfs.read(&VfsPath::new(path).unwrap()).unwrap()).unwrap()
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_replace_history_is_read_as_pairs_of_paths() {
        let text = "\u{feff}\"Content\\SeriousSam2\\Databases\\A.ep\"   \"Content\\Mod\\Databases\\A.ep\"\r\n\
                    \"Content/x y/B.ep\"\t\"Content/m/B.ep\"\n\
                    Content/C.ep Content/m/C.ep\n\
                    \"Content/same.ep\" \"CONTENT/Same.ep\"\n\
                    just-one\n\
                    \"a\" \"b\" \"c\"\n\
                    \"../up\" \"b\"\n";
        let pairs: Vec<(String, String)> = parse_replace_history(text)
            .into_iter()
            .map(|(a, b)| (a.as_str().to_owned(), b.as_str().to_owned()))
            .collect();
        assert_eq!(
            pairs,
            [
                (
                    "content/serioussam2/databases/a.ep".to_owned(),
                    "content/mod/databases/a.ep".to_owned()
                ),
                ("content/x y/b.ep".to_owned(), "content/m/b.ep".to_owned()),
                ("content/c.ep".to_owned(), "content/m/c.ep".to_owned()),
            ]
        );
    }

    #[test]
    fn a_mods_replace_history_points_the_games_files_at_its_own() {
        let dir = install();
        // The mod's own copy of a database and the list that points the game's path at it, loose in its folder.
        crate::modinstall::fixture::write_gro(
            &dir.path().join("Content/Alpha"),
            "z_AlphaDb.gro",
            &[("Content/Alpha/Databases/p.ep", "alpha-db")],
        );
        std::fs::write(
            dir.path().join("Content/Alpha/ReplaceHistory.txt"),
            "\"Content/SeriousSam2/Databases/p.ep\" \"Content/Alpha/Databases/p.ep\"\n\
             \"Content/x.txt\" \"Content/Alpha/missing.txt\"\n",
        )
        .unwrap();
        let start = start_mods(dir.path(), Some(&names(&["alpha"])), &[]).unwrap();
        assert_eq!(start.redirects, 2);
        // No base file there: the new path is only read where it is asked for.
        assert_eq!(text(&start.vfs, "Content/Alpha/Databases/p.ep"), "alpha-db");
        assert_eq!(
            text(&start.vfs, "Content/SeriousSam2/Databases/p.ep"),
            "alpha-db"
        );
        // A redirect to a file that is not there leaves the old path alone.
        assert_eq!(text(&start.vfs, "Content/x.txt"), "alpha");
        // Without the mod nothing is redirected.
        let plain = start_mods(dir.path(), Some(&[]), &[]).unwrap();
        assert_eq!(plain.redirects, 0);
        assert!(
            !plain
                .vfs
                .exists(&VfsPath::new("Content/SeriousSam2/Databases/p.ep").unwrap())
        );
    }

    #[test]
    fn nothing_chosen_is_the_plain_install() {
        let dir = install();
        let start = start_mods(dir.path(), None, &[]).unwrap();
        assert!(start.active.is_empty() && start.notices.is_empty());
        assert_eq!(start.choice, ModChoice::Install);
        let plain = mount_install(dir.path()).unwrap();
        for file in ["Content/x.txt", "Content/b.txt"] {
            assert_eq!(text(&start.vfs, file), text(&plain, file));
        }
        assert_eq!(text(&start.vfs, "Content/x.txt"), "patch");
    }

    #[test]
    fn a_mod_on_the_command_line_is_mounted_over_the_game() {
        let dir = install();
        let start = start_mods(dir.path(), Some(&names(&["Alpha.mod"])), &[]).unwrap();
        assert_eq!(start.choice, ModChoice::CommandLine);
        assert_eq!(start.ids(), ["alpha"]);
        assert_eq!(start.active[0].name, "Alpha Mod");
        assert!(start.notices.is_empty());
        assert_eq!(text(&start.vfs, "Content/x.txt"), "alpha");
        assert_eq!(text(&start.vfs, "Content/a.txt"), "alpha-a2");
        assert_eq!(text(&start.vfs, "Content/b.txt"), "base-b");
    }

    #[test]
    fn the_command_line_beats_the_saved_choice_and_none_is_the_plain_game() {
        let dir = install();
        let saved = names(&["alpha"]);
        let plain = start_mods(dir.path(), Some(&[]), &saved).unwrap();
        assert!(plain.active.is_empty() && plain.notices.is_empty());
        assert_eq!(plain.choice, ModChoice::CommandLine);
        assert_eq!(text(&plain.vfs, "Content/x.txt"), "patch");
        let from_saved = start_mods(dir.path(), None, &saved).unwrap();
        assert_eq!(from_saved.choice, ModChoice::Saved);
        assert_eq!(from_saved.ids(), ["alpha"]);
    }

    #[test]
    fn the_install_selection_is_the_last_resort_and_a_loose_file_beats_the_archive() {
        let dir = install();
        let content = dir.path().join("Content");
        std::fs::write(content.join("CurrentMod.txt"), "CURRENTMOD = Alpha.mod ;").unwrap();
        let start = start_mods(dir.path(), None, &[]).unwrap();
        assert_eq!(
            (start.choice, start.ids()),
            (ModChoice::Install, vec!["alpha".to_owned()])
        );
        assert_eq!(text(&start.vfs, "Content/x.txt"), "alpha");
        // The command line and the saved choice still win over it.
        let other = start_mods(dir.path(), Some(&[]), &[]).unwrap();
        assert!(other.active.is_empty());
        // A selection of the base game, or a file nobody can read, is the plain game.
        std::fs::write(
            content.join("CurrentMod.txt"),
            "CURRENTMOD = SeriousSam2.mod ;",
        )
        .unwrap();
        assert!(start_mods(dir.path(), None, &[]).unwrap().active.is_empty());
        std::fs::write(content.join("CurrentMod.txt"), "garbage").unwrap();
        let broken = start_mods(dir.path(), None, &[]).unwrap();
        assert!(broken.active.is_empty() && broken.notices.is_empty());
    }

    #[test]
    fn a_mod_that_is_not_installed_gives_a_message_and_the_plain_game() {
        let dir = install();
        let start = start_mods(dir.path(), Some(&names(&["Ghost"])), &[]).unwrap();
        assert!(start.active.is_empty());
        assert_eq!(start.notices.len(), 1);
        assert!(
            start.notices[0].contains("ghost") && start.notices[0].contains("not installed"),
            "{:?}",
            start.notices
        );
        assert_eq!(text(&start.vfs, "Content/x.txt"), "patch");
    }

    #[test]
    fn a_mod_with_program_code_of_its_own_is_refused_whole() {
        let dir = install();
        // Beta names `BetaGame`; it needs Alpha, which must not be left half mounted either.
        let start = start_mods(dir.path(), Some(&names(&["beta"])), &[]).unwrap();
        assert!(start.active.is_empty());
        assert!(
            start.notices[0].contains("program code") && start.notices[0].contains("BetaGame"),
            "{:?}",
            start.notices
        );
        assert_eq!(text(&start.vfs, "Content/x.txt"), "patch");
        assert!(
            start
                .vfs
                .source_of(&VfsPath::new("Content/only-beta.txt").unwrap())
                .is_none()
        );
    }

    #[test]
    fn a_data_only_mod_pulls_in_what_it_needs() {
        let dir = install();
        std::fs::write(dir.path().join("Content/Beta.mod"), "MODULES = Sam2Game ;").unwrap();
        let start = start_mods(dir.path(), Some(&names(&["beta"])), &[]).unwrap();
        assert_eq!(start.ids(), ["alpha", "beta"]);
        assert_eq!(text(&start.vfs, "Content/x.txt"), "beta");
        assert_eq!(text(&start.vfs, "Content/a.txt"), "alpha-a2");
    }

    #[test]
    fn a_damaged_mod_is_named_as_damaged() {
        let dir = install();
        std::fs::write(dir.path().join("Content/Broken.mod"), "MODULES = A").unwrap();
        std::fs::create_dir_all(dir.path().join("Content/Broken")).unwrap();
        crate::modinstall::fixture::write_gro(
            &dir.path().join("Content/Broken"),
            "Broken.gro",
            &[("Content/x.txt", "broken")],
        );
        let start = start_mods(dir.path(), Some(&names(&["broken"])), &[]).unwrap();
        assert!(start.active.is_empty());
        assert!(start.notices[0].contains("broken"), "{:?}", start.notices);
        assert_eq!(text(&start.vfs, "Content/x.txt"), "patch");
    }

    #[test]
    fn an_archive_that_cannot_be_opened_leaves_nothing_mounted() {
        let dir = install();
        std::fs::write(
            dir.path().join("Content/Alpha/z_AlphaUpdate_01.gro"),
            b"junk",
        )
        .unwrap();
        let start = start_mods(dir.path(), Some(&names(&["alpha"])), &[]).unwrap();
        assert!(start.active.is_empty());
        assert!(!start.notices.is_empty());
        assert_eq!(text(&start.vfs, "Content/x.txt"), "patch");
        assert!(!start.vfs.exists(&VfsPath::new("Content/a.txt").unwrap()));
    }

    #[test]
    fn the_base_game_named_as_a_mod_changes_nothing() {
        let dir = install();
        let start = start_mods(dir.path(), Some(&names(&["SeriousSam2.mod"])), &[]).unwrap();
        assert!(start.active.is_empty() && start.notices.is_empty());
    }

    /// T13-006: the content digest of a mod follows its files, not its folder or the machine.
    #[test]
    fn a_mods_content_digest_follows_its_files() {
        let content = |dir: &Path| {
            let start = start_mods(dir, Some(&names(&["alpha"])), &[]).unwrap();
            assert_eq!(start.active.len(), 1);
            start.active[0].content
        };
        let one = install();
        let two = install();
        let first = content(one.path());
        assert_ne!(first, 0);
        // The same files in another folder: the same digest (it is what two players compare).
        assert_eq!(first, content(two.path()));
        // The same mod id with a file that differs (another version of the mod): another digest.
        crate::modinstall::fixture::write_gro(
            &two.path().join("Content/Alpha"),
            "z_AlphaUpdate_01.gro",
            &[("Content/a.txt", "alpha-a3")],
        );
        assert_ne!(first, content(two.path()));
        // The same bytes under another archive name load in another order: another digest.
        let three = install();
        std::fs::rename(
            three.path().join("Content/Alpha/z_AlphaUpdate_01.gro"),
            three.path().join("Content/Alpha/y_AlphaUpdate_01.gro"),
        )
        .unwrap();
        assert_ne!(first, content(three.path()));
        // What the mod's `ReplaceHistory.txt` redirects is part of the game too.
        let four = install();
        std::fs::write(
            four.path().join("Content/Alpha/ReplaceHistory.txt"),
            "\"Content/x.txt\" \"Content/a.txt\"\n",
        )
        .unwrap();
        assert_ne!(first, content(four.path()));
    }

    /// T10-197: what co-op compares (the mods' content digest, from which the handshake's mods hash is made) is made of the mods'
    /// archives only. A loose language file beside the archives is not part of it, so a player with a Russian edition and a player
    /// with the English game count as playing the same game; and a mod's files still win over a loose language file.
    #[test]
    fn loose_language_files_do_not_change_what_co_op_compares() {
        let digest = |dir: &Path| {
            let start = start_mods(dir, Some(&names(&["alpha"])), &[]).unwrap();
            (start.active[0].content, start)
        };
        let plain = install();
        let (first, _) = digest(plain.path());
        let russian = install();
        let loose = |name: &str, bytes: &[u8]| {
            let file = russian.path().join("Content/SeriousSam2").join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        };
        loose("Locales/rus/Game.tbl", b"1\nA.B=\xC4\xE0\n");
        loose("Locales/rus/Content/SeriousSam2/Sounds/a.wav", b"RIFF0000");
        loose("Movies/a.srt", b"1");
        let (second, start) = digest(russian.path());
        assert_eq!(first, second, "the same mods give the same digest");
        assert_eq!(
            crate::LooseLanguageFiles::scan(russian.path())
                .unwrap()
                .file_count(),
            3
        );
        // The loose files are read, under the mod's archives.
        let layers = start.vfs.layer_names();
        let loose_at = layers
            .iter()
            .position(|n| *n == crate::LOOSE_LANGUAGE_LAYER)
            .unwrap();
        let first_mod = layers.iter().position(|n| n.starts_with("alpha/")).unwrap();
        assert!(loose_at < first_mod, "{layers:?}");
        assert_eq!(text(&start.vfs, "Content/SeriousSam2/Movies/a.srt"), "1");
        // The plain game's mods hash is the same constant whatever lies beside the archives.
        let none = start_mods(russian.path(), Some(&[]), &[]).unwrap();
        assert!(none.active.is_empty());
    }

    /// T13-001c: a loose `ReplaceHistory.txt` is found whatever its case (a Linux or macOS disk may tell the two apart; Windows does
    /// not, so this fails without the fix only on those two, where CI runs it).
    #[test]
    fn a_loose_replace_history_is_found_in_any_case() {
        let dir = install();
        crate::modinstall::fixture::write_gro(
            &dir.path().join("Content/Alpha"),
            "z_AlphaDb.gro",
            &[("Content/Alpha/Databases/p.ep", "alpha-db")],
        );
        std::fs::write(
            dir.path().join("Content/Alpha/replacehistory.TXT"),
            "\"Content/SeriousSam2/Databases/p.ep\" \"Content/Alpha/Databases/p.ep\"\n",
        )
        .unwrap();
        let start = start_mods(dir.path(), Some(&names(&["alpha"])), &[]).unwrap();
        assert_eq!(start.redirects, 1);
    }

    /// Data-gated (T13-003): the install's own mods. Renovation starts and wins files; InSamnity! 2 has program code of its own
    /// and is refused whole; the plain game is the plain stack. Skips without `SS2_DATA_DIR`.
    #[test]
    fn the_real_mods_start_or_are_refused() {
        let dir = ss2_testkit::require_game_data!();
        let plain = start_mods(&dir, Some(&[]), &[]).unwrap();
        assert!(plain.active.is_empty() && plain.notices.is_empty());
        let installed = scan_installed_mods(&dir).unwrap();
        if installed.get("sam2renovation").is_some() {
            let start = start_mods(&dir, Some(&names(&["Sam2Renovation.mod"])), &[]).unwrap();
            assert!(start.notices.is_empty(), "{:?}", start.notices);
            assert_eq!(start.ids(), ["sam2renovation"]);
            assert_eq!(start.active[0].name, "Renovation");
            // One file the mod replaces: the layer that serves it is the mod's.
            let layer = start.vfs.source_of(
                &VfsPath::new("Content/SeriousSam2/Models/Weapons/Colt/Colt_FP.mdl").unwrap(),
            );
            assert_eq!(layer, Some("sam2renovation/Sam2Renovation.gro"));
            // Its `ReplaceHistory.txt` points the game's databases at the mod's own copies (T13-003).
            assert!(start.redirects > 500, "{}", start.redirects);
            let db =
                VfsPath::new("Content/SeriousSam2/Databases/EntityParams/ColtWeapon.ep").unwrap();
            assert_eq!(
                start.vfs.source_of(&db),
                Some("sam2renovation/Sam2Renovation.gro")
            );
            let own = start
                .vfs
                .read(
                    &VfsPath::new("Content/Sam2Renovation/Databases/EntityParams/ColtWeapon.ep")
                        .unwrap(),
                )
                .unwrap();
            assert_eq!(start.vfs.read(&db).unwrap(), own);
            assert_ne!(plain.vfs.read(&db).unwrap(), own);
        }
        if installed.get("insamnity2").is_some() {
            let start = start_mods(&dir, Some(&names(&["insamnity2"])), &[]).unwrap();
            assert!(start.active.is_empty());
            assert!(
                start.notices[0].contains("InSamnity2Game")
                    && start.notices[0].contains("program code"),
                "{:?}",
                start.notices
            );
            // Nothing of it is mounted: the stack is the plain one.
            assert_eq!(start.vfs.layer_names(), plain.vfs.layer_names());
        }
    }
}
