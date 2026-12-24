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
}

impl ModChoiceInput {
    /// The command line's `--mod` and the choice saved in `store` (none when there is no configuration folder).
    pub(crate) fn new(command_line: Option<Vec<String>>, store: Option<&Path>) -> Self {
        let mut saved = store.map(load_saved).unwrap_or_default();
        // "Every mod off" is a choice too: without it the install's own selection would come back.
        if saved.is_empty() && store.is_some_and(is_a_choice) {
            saved = vec![ss2_vfs::BASE_MOD_ID.to_owned()];
        }
        Self {
            command_line,
            saved,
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
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(e) => {
            tracing::warn!("{} is not readable ({e}): no mod is chosen", path.display());
            return Vec::new();
        }
    };
    table
        .get("enabled")
        .and_then(toml::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(toml::Value::as_str)
                .map(ss2_vfs::normalize_mod_id)
                .filter(|id| !id.is_empty() && id != ss2_vfs::BASE_MOD_ID)
                .collect()
        })
        .unwrap_or_default()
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
