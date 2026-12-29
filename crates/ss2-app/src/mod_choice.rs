//! Which mods the game starts with (roadmap T13-001b): the choice the window makes at start-up and the player's own saved one.
//!
//! The order of precedence is the command line (`--mod`), then the choice saved in `mods.toml` of the configuration folder, then
//! what the install says (`Content/CurrentMod.txt`, else `DefaultMod.txt`), see [`ss2_vfs::start_mods`]. The player's choice is
//! kept **here, never in the install**: the original launcher's `CurrentMod.txt` is only read, so the original game and its
//! launcher keep working on the same folder.

use std::path::{Path, PathBuf};

use ss2_vfs::{ActiveMod, ModChoice, ModStart};

/// The file with the saved choice, in the configuration folder (beside `settings.toml`).
const FILE: &str = "mods.toml";

/// Where the saved choice lives.
pub(crate) fn store_path(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE)
}

/// What the start-up knows about the choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModChoiceInput {
    /// `--mod`: `Some(vec![])` is the plain game.
    pub(crate) command_line: Option<Vec<String>>,
    /// The saved choice, first loaded first.
    pub(crate) saved: Vec<String>,
    /// What the player has to be told about the choice itself: its file is there and cannot be read (T13-041). Then `saved` is
    /// empty and the install's own selection decides, so without this the player would not know why the mods are not the ones
    /// they chose. Joined to [`ModStart::notices`] by [`ModsInUse::of`]'s caller.
    pub(crate) notices: Vec<String>,
}

impl ModChoiceInput {
    /// The command line's `--mod` and the choice saved in `store` (none when there is no configuration folder).
    pub(crate) fn new(command_line: Option<Vec<String>>, store: Option<&Path>) -> Self {
        let (mut saved, problem) = store.map(read_saved).unwrap_or_default();
        // "Every mod off" is a choice too: without it the install's own selection would come back.
        if saved.is_empty() && store.is_some_and(is_a_choice) {
            saved = vec![ss2_vfs::BASE_MOD_ID.to_owned()];
        }
        Self {
            command_line,
            saved,
            notices: problem.into_iter().collect(),
        }
    }
}

/// Which file holds the choice of a profile: its own `mods.toml`, or the first profile's (`shared`) while it has none
/// of its own.
pub(crate) fn read_path<'a>(own: Option<&'a Path>, shared: Option<&'a Path>) -> Option<&'a Path> {
    own.filter(|p| p.exists()).or(shared)
}

/// Whether `path` is a readable choice (also one of no mods).
pub(crate) fn is_a_choice(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|t| t.get("enabled").is_some_and(toml::Value::is_array))
}

/// The mods of this run and what was said about them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModsInUse {
    /// The install folder the mods are in.
    pub(crate) dir: PathBuf,
    /// The mounted mods, in load order.
    pub(crate) active: Vec<ActiveMod>,
    /// What the player has to be told (a mod that could not be started), see [`ModStart::notices`].
    pub(crate) notices: Vec<String>,
    /// Who chose them; `None` for a run that did not look at mods at all.
    pub(crate) choice: Option<ModChoice>,
}

impl ModsInUse {
    /// A run of the plain game that did not look at mods.
    pub(crate) fn none(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            ..Self::default()
        }
    }

    /// What [`ss2_vfs::start_mods`] made.
    pub(crate) fn of(dir: &Path, start: &ModStart) -> Self {
        for notice in &start.notices {
            tracing::warn!("{notice}");
        }
        if !start.active.is_empty() {
            tracing::info!(mods = ?start.ids(), choice = ?start.choice, "playing with mods");
        }
        Self {
            dir: dir.to_path_buf(),
            active: start.active.clone(),
            notices: start.notices.clone(),
            choice: Some(start.choice),
        }
    }

    /// The ids of the mounted mods, in load order.
    pub(crate) fn ids(&self) -> Vec<String> {
        self.active.iter().map(|m| m.id.clone()).collect()
    }
}

/// The line a dedicated server writes at its start (T13-041): which mods it plays and who chose them. A server can play a mod nobody
/// typed (the account's `mods.toml`, the install's `CurrentMod.txt`), and its guests are refused unless they play the same, so the
/// operator has to be able to read it. `None` for a run that did not look at mods.
pub(crate) fn server_line(mods: &ModsInUse) -> Option<String> {
    let choice = mods.choice?;
    let line = if mods.active.is_empty() {
        let why = match choice {
            ModChoice::CommandLine => "--mod none on the command line",
            ModChoice::Saved => "mods.toml of the account that runs it says every mod is off",
            ModChoice::Install => {
                "no mod is chosen: not on the command line, not in mods.toml, not by the install's Content/CurrentMod.txt"
            }
        };
        format!("dedicated server: plays the plain game, no mod ({why})")
    } else {
        let from = match choice {
            ModChoice::CommandLine => "--mod on the command line",
            ModChoice::Saved => "mods.toml of the account that runs it",
            ModChoice::Install => "the install's Content/CurrentMod.txt or DefaultMod.txt",
        };
        format!(
            "dedicated server: plays with the mods {} (chosen by {from}); guests need the same mods, others are refused",
            mods.ids().join(", ")
        )
    };
    Some(line)
}

/// Whether the start-up notices were said on the HUD already (they are said once, when the first level is played).
static NOTICES_TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The notices of `mods` that the player has not been told yet; once only per run.
pub(crate) fn untold_notices(mods: Option<&ModsInUse>) -> Vec<String> {
    let Some(mods) = mods.filter(|m| !m.notices.is_empty()) else {
        return Vec::new();
    };
    if NOTICES_TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return Vec::new();
    }
    mods.notices.clone()
}

/// The saved choice in `path`: the ids of the mods, first loaded first. A missing or damaged file is no choice.
pub(crate) fn load_saved(path: &Path) -> Vec<String> {
    read_saved(path).0
}

/// [`load_saved`], and for a file that is there and cannot be read (not a table, an `enabled` that is not a list, or a file the
/// system will not give) a sentence for the player. The file is only read, never changed or removed. A missing file is no problem.
pub(crate) fn read_saved(path: &Path) -> (Vec<String>, Option<String>) {
    let name = path
        .file_name()
        .map_or_else(|| FILE.to_owned(), |n| n.to_string_lossy().into_owned());
    let unreadable = |why: String| {
        tracing::warn!(
            "{} cannot be read ({why}): the saved mods are not used",
            path.display()
        );
        let said = format!(
            "{name} cannot be read ({why}), so the mods you chose are not used. The file is left as it is."
        );
        (Vec::new(), Some(said))
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), None),
        Err(e) => return unreadable(e.kind().to_string()),
    };
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(e) => return unreadable(e.message().to_owned()),
    };
    let Some(enabled) = table.get("enabled") else {
        return (Vec::new(), None);
    };
    let Some(list) = enabled.as_array() else {
        return unreadable("`enabled` is not a list".to_owned());
    };
    let ids = list
        .iter()
        .filter_map(toml::Value::as_str)
        .map(ss2_vfs::normalize_mod_id)
        .filter(|id| !id.is_empty() && id != ss2_vfs::BASE_MOD_ID)
        .collect();
    (ids, None)
}

/// Save the choice: the ids of the mods, first loaded first (none: the plain game). The file is written to a sibling and
/// renamed, so a crash leaves the old one.
///
/// # Errors
/// The folder or the file cannot be written.
pub(crate) fn save_choice(path: &Path, ids: &[String]) -> std::io::Result<()> {
    let list = ids
        .iter()
        .map(|id| toml::Value::String(id.clone()))
        .collect();
    let mut table = toml::Table::new();
    table.insert("enabled".to_owned(), toml::Value::Array(list));
    let text = format!(
        "# The mods SS2RS starts with, first loaded first. The game's own CurrentMod.txt is not touched.\n{}",
        toml::to_string_pretty(&table).map_err(std::io::Error::other)?
    );
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_choice_round_trips_and_a_missing_or_damaged_file_is_no_choice() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir.path().join("config"));
        assert!(load_saved(&path).is_empty());
        let ids = vec!["sam2renovation".to_owned(), "other".to_owned()];
        save_choice(&path, &ids).unwrap();
        assert_eq!(load_saved(&path), ids);
        // Names are normalized and the base game is never a choice.
        std::fs::write(
            &path,
            "enabled = [\"Sam2Renovation.mod\", \"SeriousSam2\", \"\", 3]",
        )
        .unwrap();
        assert_eq!(load_saved(&path), ["sam2renovation"]);
        std::fs::write(&path, "enabled = [").unwrap();
        assert!(load_saved(&path).is_empty());
        save_choice(&path, &[]).unwrap();
        assert!(load_saved(&path).is_empty());
        assert!(!path.with_extension("toml.tmp").exists());
    }

    #[test]
    fn every_mod_off_is_a_choice_and_a_profile_without_its_own_uses_the_first_ones() {
        let dir = tempfile::tempdir().unwrap();
        let shared = store_path(dir.path());
        let own = store_path(&dir.path().join("profiles").join("kid"));
        assert!(ModChoiceInput::new(None, Some(&shared)).saved.is_empty());
        save_choice(&shared, &[]).unwrap();
        let none = ModChoiceInput::new(None, Some(&shared)).saved;
        assert_eq!(none, [ss2_vfs::BASE_MOD_ID]);
        assert_eq!(read_path(Some(&own), Some(&shared)), Some(shared.as_path()));
        save_choice(&own, &["a".to_owned()]).unwrap();
        assert_eq!(read_path(Some(&own), Some(&shared)), Some(own.as_path()));
    }

    /// T13-041: a choice file that is there and cannot be read is no choice, as before, but the player is told (and the file is not
    /// touched), since the install's own selection may then decide what runs.
    #[test]
    fn a_damaged_choice_file_is_told_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(dir.path());
        // Nothing there, a good choice, and every mod off: nothing to tell.
        assert!(ModChoiceInput::new(None, Some(&path)).notices.is_empty());
        assert!(ModChoiceInput::new(None, None).notices.is_empty());
        save_choice(&path, &["a".to_owned()]).unwrap();
        assert!(ModChoiceInput::new(None, Some(&path)).notices.is_empty());
        save_choice(&path, &[]).unwrap();
        assert!(ModChoiceInput::new(None, Some(&path)).notices.is_empty());
        // A file without a list of mods is no choice and nothing is wrong with it.
        std::fs::write(&path, "").unwrap();
        assert!(ModChoiceInput::new(None, Some(&path)).notices.is_empty());
        for damaged in [
            "enabled = [",
            "enabled = 3",
            "enabled = \"alpha\"",
            "\u{0}\u{1}garbage",
        ] {
            std::fs::write(&path, damaged).unwrap();
            let input = ModChoiceInput::new(None, Some(&path));
            assert!(input.saved.is_empty(), "{damaged}");
            assert_eq!(input.notices.len(), 1, "{damaged}: {:?}", input.notices);
            assert!(
                input.notices[0].contains("mods.toml") && input.notices[0].contains("not used"),
                "{:?}",
                input.notices
            );
            // The player's file stays as it is.
            assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
        }
        // A file that cannot be read at all (here: a folder in its place).
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(ModChoiceInput::new(None, Some(&path)).notices.len(), 1);
        // The notice does not carry the folder the file is in.
        let said = ModChoiceInput::new(None, Some(&path)).notices.join(" ");
        assert!(!said.contains(dir.path().to_str().unwrap()), "{said}");
    }

    /// T13-041: a server's start log says which mods it plays and who chose them.
    #[test]
    fn a_servers_log_line_names_its_mods_and_where_the_choice_came_from() {
        let mods = |ids: &[&str], choice| ModsInUse {
            active: ids
                .iter()
                .map(|id| ActiveMod {
                    id: (*id).to_owned(),
                    name: id.to_uppercase(),
                    content: 1,
                })
                .collect(),
            choice: Some(choice),
            ..ModsInUse::default()
        };
        let line = |m: &ModsInUse| server_line(m).unwrap();
        let cl = line(&mods(&["a", "b"], ModChoice::CommandLine));
        assert!(cl.contains("a, b") && cl.contains("--mod"), "{cl}");
        let saved = line(&mods(&["a"], ModChoice::Saved));
        assert!(
            saved.contains('a') && saved.contains("mods.toml"),
            "{saved}"
        );
        let install = line(&mods(&["a"], ModChoice::Install));
        assert!(install.contains("CurrentMod.txt"), "{install}");
        // The plain game says so, and why.
        assert!(line(&mods(&[], ModChoice::CommandLine)).contains("--mod none"));
        assert!(line(&mods(&[], ModChoice::Saved)).contains("mods.toml"));
        let plain = line(&mods(&[], ModChoice::Install));
        assert!(plain.contains("no mod"), "{plain}");
        // Guests need the same mods: said where mods are played, not for the plain game.
        assert!(cl.contains("same mods"), "{cl}");
        assert!(!plain.contains("same mods"), "{plain}");
        // A run that did not look at mods says nothing.
        assert_eq!(server_line(&ModsInUse::default()), None);
    }

    #[test]
    fn the_input_reads_the_store_only_when_there_is_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(dir.path());
        save_choice(&path, &["a".to_owned()]).unwrap();
        assert_eq!(ModChoiceInput::new(None, Some(&path)).saved, ["a"]);
        assert!(ModChoiceInput::new(None, None).saved.is_empty());
        let none = ModChoiceInput::new(Some(Vec::new()), Some(&path));
        assert_eq!(none.command_line, Some(Vec::new()));
    }
}
